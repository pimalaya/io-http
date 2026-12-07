//! The HTTP side of the coroutine core: the exchange request API crates
//! bind, the streaming requests, and the vocabulary holding them.
//!
//! The core itself (requests, vocabularies, driver, pump, buffers,
//! layers) lives in [io-free](io_free). A coroutine of an API crate (JMAP,
//! WebDAV, Graph and the others) asks [`HttpSend`], and
//! [`HttpRedirectDecide`] where a redirect belongs to its protocol: the
//! request and the [`NetProfile`] it connects with go up, an owned
//! response comes back. Who answers it is the application's choice:
//!
//! - an application whose vocabulary holds only io-free's network group
//!   runs the API coroutine over [`Http`] inside
//!   [`http_layer`](crate::layer::http_layer), which answers each
//!   [`HttpSend`] over the network requests, one connection per origin;
//! - a host with an HTTP stack of its own (a mobile platform's, say)
//!   answers [`HttpSend`] itself, in its own match.
//!
//! A coroutine asks its exchanges with the default [`NetProfile`]: the
//! host stamps the profile of the backend whose coroutine it runs, with
//! [`HttpYield::set_profile`], before answering. A host serving one
//! backend on profile 0 has nothing to stamp.
//!
//! A redirect comes back as its 3xx response: neither the layer nor the
//! exchange follows it, and a host never does. Where a redirect belongs
//! to the protocol (a well-known URI, a session discovery), the coroutine
//! asks [`HttpRedirectDecide`] through [`http_redirect_follow`]: it
//! proposes a [`HttpRedirectDecision`], the host decides, and the
//! coroutine alone builds the next request. The layer replies the
//! proposal, so a host leaving the request to it sees no change.
//!
//! A body too large to hold, or one that never ends (server-sent events),
//! streams instead: [`HttpStreamOpen`] sends the request and gives the
//! head, each [`HttpStreamRead`] the next piece of the body as it came,
//! and [`HttpStreamClose`] ends the stream early. A stream is read to its
//! end or closed: until then its connection stays busy.
//!
//! Every request here replies an owned value, so a layer passes it one
//! level down as it is ([`Forward`], through [`forward::owned`]), and a
//! host fails an exchange or a stream request with a network error
//! ([`NetFallible`]). A redirect to decide cannot fail: the host answers
//! it with a decision.
//!
//! A host answering [`HttpSend`] itself matches it in its own loop:
//!
//! ```rust
//! use std::pin::pin;
//!
//! use io_free::{
//!     buffer::ReadBufferNone,
//!     io::Io,
//!     pump::{Pump, PumpState},
//! };
//! use io_http::{
//!     coroutine::{
//!         Http, HttpOutput, HttpSendError, HttpSendParams, HttpYield,
//!         http_send,
//!     },
//!     rfc9110::{
//!         request::HttpRequest, response::HttpResponse,
//!         status::HttpStatusCode,
//!     },
//! };
//! use url::Url;
//!
//! /// The platform's own HTTP stack.
//! fn platform_send(
//!     params: HttpSendParams,
//! ) -> Result<HttpResponse, HttpSendError> {
//!     Ok(HttpResponse {
//!         status: HttpStatusCode(200),
//!         version: "HTTP/1.1".into(),
//!         headers: Vec::new(),
//!         body: format!("sent to {}", params.request.url).into_bytes(),
//!     })
//! }
//!
//! let url = Url::parse("https://example.com/").unwrap();
//! let params = HttpSendParams::new(HttpRequest::get(url));
//! let coroutine = pin!(http_send(Io::<Http>::new(), params));
//! let mut pump =
//!     Pump::<Http, _, _>::new(coroutine, ReadBufferNone::default());
//!
//! let response = loop {
//!     match pump.resume() {
//!         PumpState::Yielded {
//!             request: HttpYield::Send(params),
//!             answer,
//!         } => answer.reply(HttpOutput::Send(platform_send(params))),
//!         PumpState::Yielded { .. } => unreachable!("no stream asked"),
//!         PumpState::Complete(response) => break response.unwrap(),
//!     }
//! };
//!
//! assert_eq!(response.body, b"sent to https://example.com/");
//! ```

use core::{error::Error, fmt, future::Future};

use alloc::{string::String, vec::Vec};

use io_free::{
    buffer::HostBuffers,
    driver::Yielding,
    forward::{self, Forward},
    io::{AsIs, Io},
    net::{NetError, NetFallible, NetProfile},
    pump::Answer,
    vocab,
    vocab::{Request, Yields},
};
use log::{debug, trace};
use url::Url;

use crate::{
    client::HttpClientError,
    rfc3986::redact::{HttpUrlLog, UrlDebug},
    rfc9110::{
        headers::{HTTP_AUTHORIZATION, HTTP_COOKIE, HTTP_HOST},
        request::HttpRequest,
        response::HttpResponse,
        send::{HTTP_DEFAULT_MAX_BODY_LEN, HttpRedirect},
        status::HttpStatusCode,
    },
    rfc9112::send::Http11SendError,
};

/// The safe methods, essentially read-only: the only ones sent twice,
/// whether [`http_redirect_follow`] asks about their redirect or the
/// layer sends again a request lost with a reused connection, so that a
/// change of the server's state is never sent again.
///
/// - `GET`, `HEAD`, `OPTIONS`, `TRACE`: RFC 9110 §9.2.1, "Of the request
///   methods defined by this specification, the GET, HEAD, OPTIONS, and
///   TRACE methods are defined to be safe."
/// - `PROPFIND`: RFC 4918 §9.1, "This method is both safe and idempotent".
/// - `REPORT`: RFC 3253 §3.6, whose postcondition `DAV:no-modification`
///   reads "The REPORT method MUST NOT have changed the content or dead
///   properties of any resource"; the method registry of RFC 7237 §3
///   lists it safe.
///
/// Methods are case-sensitive (RFC 9110 §9.1): `propfind` is none of
/// these.
pub(crate) const HTTP_SAFE_METHODS: [&str; 6] =
    ["GET", "HEAD", "OPTIONS", "TRACE", "PROPFIND", "REPORT"];

/// What an exchange sends: the request, the network settings its
/// connection opens with, and the bound on the response body.
#[derive(Clone, Debug)]
pub struct HttpSendParams {
    /// The request; the scheme, host and port of its URL name the
    /// origin it goes to.
    pub request: HttpRequest,
    /// The network settings (TLS, proxy) the connection opens with, as
    /// the application numbers them.
    pub profile: NetProfile,
    /// Maximum size in bytes of the response body, of a streamed one
    /// too. Defaults to [`HTTP_DEFAULT_MAX_BODY_LEN`].
    pub max_body_len: usize,
}

impl HttpSendParams {
    /// Sends `request` with the default profile and body bound.
    pub fn new(request: HttpRequest) -> Self {
        Self {
            request,
            profile: NetProfile::default(),
            max_body_len: HTTP_DEFAULT_MAX_BODY_LEN,
        }
    }
}

/// Why an exchange failed.
///
/// [`Self::Send`] is transparent: it shows its inner error's message and
/// hands on its inner error's source.
#[derive(Debug)]
pub enum HttpSendError {
    /// The request URL carries a scheme other than `http` and `https`.
    UrlUnsupportedScheme(String),
    /// The request URL carries no host.
    UrlMissingHost,
    /// The connection could not be opened (the connect, or the TLS
    /// handshake it runs): no byte of the request was written.
    Connect(NetError),
    /// The exchange failed, its connection closed.
    Send(Http11SendError),
    /// The connection or the host failed once the exchange started, or
    /// the host interrupted it.
    Net(NetError),
    /// A streaming request named a stream the host does not hold, never
    /// opened or already ended.
    UnknownStream(HttpStream),
}

impl fmt::Display for HttpSendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UrlUnsupportedScheme(scheme) => {
                write!(f, "HTTP send failed: unsupported URL scheme `{scheme}`")
            }
            Self::UrlMissingHost => f.write_str("HTTP send failed: URL has no host"),
            Self::Connect(_) => f.write_str("HTTP send failed: cannot connect"),
            Self::Send(err) => fmt::Display::fmt(err, f),
            Self::Net(_) => f.write_str("HTTP send failed"),
            Self::UnknownStream(stream) => write!(f, "HTTP stream {stream:?} unknown"),
        }
    }
}

impl Error for HttpSendError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Connect(err) => Some(err),
            Self::Send(err) => err.source(),
            Self::Net(err) => Some(err),
            _ => None,
        }
    }
}

impl HttpSendError {
    /// Whether the request was refused before it was sent: its URL names
    /// an unsupported scheme or no host ([`UrlUnsupportedScheme`],
    /// [`UrlMissingHost`]), its head cannot be serialised
    /// ([`Http11SendError::InvalidRequest`]), or it names a stream the
    /// host does not hold ([`UnknownStream`]). No connection was opened
    /// for it and no byte of it was written: sent again as it is, it is
    /// refused again.
    ///
    /// `false` for a failure of the exchange itself: the connection could
    /// not be opened ([`Connect`]), failed once the exchange started
    /// ([`Net`]), or the response could not be read (any other
    /// [`Send`]).
    ///
    /// [`UrlUnsupportedScheme`]: Self::UrlUnsupportedScheme
    /// [`UrlMissingHost`]: Self::UrlMissingHost
    /// [`UnknownStream`]: Self::UnknownStream
    /// [`Connect`]: Self::Connect
    /// [`Net`]: Self::Net
    /// [`Send`]: Self::Send
    pub fn is_refused(&self) -> bool {
        matches!(
            self,
            Self::UrlUnsupportedScheme(_)
                | Self::UrlMissingHost
                | Self::UnknownStream(_)
                | Self::Send(Http11SendError::InvalidRequest(_))
        )
    }
}

impl From<Http11SendError> for HttpSendError {
    fn from(err: Http11SendError) -> Self {
        match err {
            Http11SendError::Net(err) => Self::Net(err),
            err => Self::Send(err),
        }
    }
}

/// The [`HttpSendError`] of an exchange that failed, found in `err` or
/// its source chain: the connection could not be opened
/// ([`HttpSendError::Connect`], no byte of the request written), was lost
/// or interrupted once the exchange started ([`HttpSendError::Net`]), or
/// the response could not be read ([`HttpSendError::Send`]). A caller
/// tells a network failure, worth sending again later, from any other.
///
/// `None` when the chain holds no exchange error, and for a request
/// refused before any byte of it was sent ([`HttpSendError::is_refused`]),
/// which fails the same way when sent again. An [`HttpClientError`] met
/// on the way answers with [`HttpClientError::http_send_error`].
///
/// The errors of the API crates call it from their own
/// `http_send_error`. A transparent variant forwards `source` to the
/// source of its inner error, skipping the inner error itself, so such a
/// variant hands its inner error to the walk:
///
/// ```rust
/// use core::{error::Error, fmt};
///
/// use io_http::coroutine::{HttpSendError, http_send_error};
///
/// #[derive(Debug)]
/// enum ApiError {
///     Status(u16),
///     Transport(Box<dyn Error + Send + Sync>),
/// }
///
/// impl fmt::Display for ApiError {
///     fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
///         match self {
///             Self::Status(status) => write!(f, "API status {status}"),
///             Self::Transport(err) => fmt::Display::fmt(err, f),
///         }
///     }
/// }
///
/// impl Error for ApiError {
///     fn source(&self) -> Option<&(dyn Error + 'static)> {
///         match self {
///             Self::Status(_) => None,
///             Self::Transport(err) => err.source(),
///         }
///     }
/// }
///
/// impl ApiError {
///     fn http_send_error(&self) -> Option<&HttpSendError> {
///         match self {
///             Self::Transport(err) => http_send_error(err.as_ref()),
///             err => http_send_error(err),
///         }
///     }
/// }
///
/// let lost = HttpSendError::Net(io_free::net::NetError::Eof);
/// let err = ApiError::Transport(Box::new(lost));
/// assert!(err.http_send_error().is_some());
/// assert!(ApiError::Status(500).http_send_error().is_none());
/// ```
pub fn http_send_error<'a>(err: &'a (dyn Error + 'static)) -> Option<&'a HttpSendError> {
    let mut cur = Some(err);

    while let Some(err) = cur {
        if let Some(err) = err.downcast_ref::<HttpSendError>() {
            return (!err.is_refused()).then_some(err);
        }

        if let Some(err) = err.downcast_ref::<HttpClientError>() {
            return err.http_send_error();
        }

        cur = err.source();
    }

    None
}

/// Sends a request and receives its response, the body whole.
pub enum HttpSend {}

impl Request for HttpSend {
    type Params = HttpSendParams;
    type Output<'a> = Result<HttpResponse, HttpSendError>;
}

/// A stream, minted by the host when it opens one.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct HttpStream(
    /// The host's own number for the stream.
    pub u32,
);

/// The head of a streamed response, and the stream its body comes on.
#[derive(Clone, Debug)]
pub struct HttpStreamHead {
    /// The stream to read the body from.
    pub stream: HttpStream,
    /// The response, its body empty.
    pub response: HttpResponse,
}

/// Sends a request and receives the head of its response, the body left
/// to [`HttpStreamRead`].
///
/// [`HttpSendParams::max_body_len`] bounds the whole body: an event
/// stream meant to last asks [`usize::MAX`].
pub enum HttpStreamOpen {}

impl Request for HttpStreamOpen {
    type Params = HttpSendParams;
    type Output<'a> = Result<HttpStreamHead, HttpSendError>;
}

/// Reads the next piece of a streamed body, as it came; `None` once the
/// body ended, the stream then closed.
pub enum HttpStreamRead {}

impl Request for HttpStreamRead {
    type Params = HttpStream;
    type Output<'a> = Result<Option<Vec<u8>>, HttpSendError>;
}

/// Ends a stream before its body did, dropping what is left of it.
pub enum HttpStreamClose {}

impl Request for HttpStreamClose {
    type Params = HttpStream;
    type Output<'a> = Result<(), HttpSendError>;
}

/// What a host decides about a redirect a coroutine may follow.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HttpRedirectDecision {
    /// The coroutine does not follow: the 3xx response is its answer.
    Stop,
    /// The coroutine follows, the next request carrying neither
    /// `Authorization` nor `Cookie`.
    FollowWithoutAuth,
    /// The coroutine follows, the next request carrying the credentials
    /// of the redirected one.
    FollowWithAuth,
}

/// A redirect a coroutine may follow, and what the coroutine proposes.
///
/// Its [`Debug`](fmt::Debug) shows both URLs as [`HttpUrlLog`] does, their
/// userinfo and query values redacted.
#[derive(Clone)]
pub struct HttpRedirectDecideParams {
    /// The status of the redirect: 301, 302, 303, 307 or 308.
    pub status: HttpStatusCode,
    /// The method of the redirected request, a safe one: `GET`, `HEAD`,
    /// `OPTIONS`, `TRACE`, `PROPFIND` or `REPORT`.
    pub method: String,
    /// The URL of the redirected request.
    pub from: Url,
    /// The redirect target, resolved against [`Self::from`].
    pub to: Url,
    /// Whether the target keeps the scheme, host and port of
    /// [`Self::from`].
    pub same_origin: bool,
    /// The coroutine's own policy for this redirect.
    pub proposed: HttpRedirectDecision,
}

impl fmt::Debug for HttpRedirectDecideParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRedirectDecideParams")
            .field("status", &self.status)
            .field("method", &self.method)
            .field("from", &UrlDebug(&self.from))
            .field("to", &UrlDebug(&self.to))
            .field("same_origin", &self.same_origin)
            .field("proposed", &self.proposed)
            .finish()
    }
}

/// Asks the host whether to follow a redirect, and how.
///
/// Only a coroutine for which a redirect belongs to the protocol asks it
/// (a well-known URI, a session or metadata discovery), through
/// [`http_redirect_follow`], and only for a safe method (`GET`, `HEAD`,
/// `OPTIONS`, `TRACE`, the WebDAV `PROPFIND` and `REPORT`). The host
/// answers it to decide (a user asked, a list of trusted origins read), or
/// leaves it to the layer, which replies
/// [`HttpRedirectDecideParams::proposed`]. Whatever the host answers, the
/// coroutine keeps its own bound on the number of redirects it follows.
pub enum HttpRedirectDecide {}

impl Request for HttpRedirectDecide {
    type Params = HttpRedirectDecideParams;
    type Output<'a> = HttpRedirectDecision;
}

impl Forward for HttpRedirectDecide {
    fn forward<V, W, B>(
        io: Io<V>,
        ask: Self::Params,
        answer: Answer<'_, W, B>,
    ) -> impl Future<Output = ()>
    where
        V: Yields<Self>,
        W: Yields<Self>,
        B: HostBuffers,
    {
        forward::owned::<Self, _, _, _, _>(io, ask, answer)
    }
}

/// The HTTP requests reply owned values: a layer passes them down as
/// they are, and a host fails them with a network error.
macro_rules! http_request_owned {
    ($($q:ty),* $(,)?) => {
        $(
            impl Forward for $q {
                fn forward<V, W, B>(
                    io: Io<V>,
                    ask: Self::Params,
                    answer: Answer<'_, W, B>,
                ) -> impl Future<Output = ()>
                where
                    V: Yields<Self>,
                    W: Yields<Self>,
                    B: HostBuffers,
                {
                    forward::owned::<Self, _, _, _, _>(io, ask, answer)
                }
            }

            impl NetFallible for $q {
                fn fail<'a>(err: NetError) -> Self::Output<'a> {
                    Err(HttpSendError::Net(err))
                }
            }
        )*
    };
}

http_request_owned!(HttpSend, HttpStreamOpen, HttpStreamRead, HttpStreamClose);

/// What a streaming coroutine asks.
pub trait HttpStreamIo:
    Yields<HttpStreamOpen> + Yields<HttpStreamRead> + Yields<HttpStreamClose>
{
}

impl<V> HttpStreamIo for V where
    V: Yields<HttpStreamOpen> + Yields<HttpStreamRead> + Yields<HttpStreamClose>
{
}

vocab! {
    Http, HttpYield, HttpOutput {
        Send(HttpSend),
        StreamOpen(HttpStreamOpen),
        StreamRead(HttpStreamRead),
        StreamClose(HttpStreamClose),
        RedirectDecide(HttpRedirectDecide),
    }
}

impl HttpYield {
    /// Sets the profile an exchange connects with
    /// ([`HttpYield::Send`], [`HttpYield::StreamOpen`]) to `profile`,
    /// leaving any other request as it is.
    ///
    /// A host serving several backends calls it on each request before
    /// answering, with the profile of the backend whose coroutine it
    /// runs: the coroutines of the API crates ask the default one.
    pub fn set_profile(&mut self, profile: NetProfile) {
        if let Self::Send(params) | Self::StreamOpen(params) = self {
            params.profile = profile;
        }
    }
}

/// The future asking one HTTP request, its reply handed over as is.
pub type HttpYielding<V, Q> = Yielding<V, Q, AsIs<<Q as Request>::Output<'static>>>;

/// Sends `params.request` and receives its response, the body whole.
pub fn http_send<V: Yields<HttpSend>>(
    io: Io<V>,
    params: HttpSendParams,
) -> HttpYielding<V, HttpSend> {
    let _ = io;
    Yielding::new(params, |reply| reply)
}

/// Sends `params.request` and receives the head of its response.
pub fn http_stream_open<V: Yields<HttpStreamOpen>>(
    io: Io<V>,
    params: HttpSendParams,
) -> HttpYielding<V, HttpStreamOpen> {
    let _ = io;
    Yielding::new(params, |reply| reply)
}

/// Reads the next piece of the body of `stream`, `None` once it ended.
pub fn http_stream_read<V: Yields<HttpStreamRead>>(
    io: Io<V>,
    stream: HttpStream,
) -> HttpYielding<V, HttpStreamRead> {
    let _ = io;
    Yielding::new(stream, |reply| reply)
}

/// Ends `stream` before its body did.
pub fn http_stream_close<V: Yields<HttpStreamClose>>(
    io: Io<V>,
    stream: HttpStream,
) -> HttpYielding<V, HttpStreamClose> {
    let _ = io;
    Yielding::new(stream, |reply| reply)
}

/// Asks the host to decide the redirect `params` describes.
pub fn http_redirect_decide<V: Yields<HttpRedirectDecide>>(
    io: Io<V>,
    params: HttpRedirectDecideParams,
) -> HttpYielding<V, HttpRedirectDecide> {
    let _ = io;
    Yielding::new(params, |reply| reply)
}

/// The exchange to send after `response`, the response to `sent`: the
/// next one when `response` is a redirect its host decides to follow,
/// `None` when `response` is the answer.
///
/// A request of a safe method (`GET`, `HEAD`, `OPTIONS`, `TRACE`,
/// `PROPFIND`, `REPORT`) answered with a redirect (a 301, 302, 303, 307
/// or 308 whose location resolves, [`HttpRedirect::from_response`]) asks
/// [`HttpRedirectDecide`], proposing what `proposed` gives for it. Any
/// other method never asks and never follows, idempotent or not, so that
/// a request changing the server's state is never sent again elsewhere.
/// A redirect from `https` to any other scheme never asks and never
/// follows either, whatever the host would decide: the next request, its
/// credentials or its body would leave in clear.
///
/// The next exchange is `sent` to the redirect target, its method and
/// body kept, its `Host` regenerated from the target, and its
/// `Authorization` and `Cookie` kept only on
/// [`HttpRedirectDecision::FollowWithAuth`]. The caller bounds the
/// redirects it follows: past its bound, it calls this no more.
pub async fn http_redirect_follow<V: Yields<HttpRedirectDecide>>(
    io: Io<V>,
    sent: &HttpSendParams,
    response: &HttpResponse,
    proposed: impl FnOnce(&HttpRedirect) -> HttpRedirectDecision,
) -> Option<HttpSendParams> {
    let request = &sent.request;
    let redirect = HttpRedirect::from_response(&request.url, response)?;

    if !HTTP_SAFE_METHODS.contains(&request.method.as_str()) {
        debug!("never follow the redirect of a {} request", request.method);
        return None;
    }

    if request.url.scheme() == "https" && redirect.url.scheme() != "https" {
        debug!("never follow a redirect leaving https");
        return None;
    }

    let params = HttpRedirectDecideParams {
        status: response.status,
        method: request.method.clone(),
        from: request.url.clone(),
        to: redirect.url.clone(),
        same_origin: redirect.same_origin,
        proposed: proposed(&redirect),
    };

    let with_auth = match http_redirect_decide(io, params).await {
        HttpRedirectDecision::Stop => {
            debug!("redirect not followed");
            return None;
        }
        HttpRedirectDecision::FollowWithoutAuth => false,
        HttpRedirectDecision::FollowWithAuth => true,
    };

    debug!("follow redirect {}", *response.status);
    trace!("redirect to {}", HttpUrlLog(redirect.url.as_str()));

    let mut next = sent.clone();
    next.request.url = redirect.url;
    next.request.headers.retain(|(name, _)| {
        let credential =
            name.eq_ignore_ascii_case(HTTP_AUTHORIZATION) || name.eq_ignore_ascii_case(HTTP_COOKIE);
        !name.eq_ignore_ascii_case(HTTP_HOST) && (with_auth || !credential)
    });

    Some(next)
}

#[cfg(test)]
mod tests {
    use core::pin::{Pin, pin};

    use alloc::sync::Arc;

    use io_free::{
        buffer::ReadBufferNone,
        pump::{Pump, PumpState},
    };
    use url::Url;

    use crate::{client::HttpClientError, coroutine::*, rfc9110::status::HttpStatusCode};

    vocab! {
        Outer, OuterYield, OuterOutput {
            Send(HttpSend),
            StreamOpen(HttpStreamOpen),
            StreamRead(HttpStreamRead),
            StreamClose(HttpStreamClose),
            RedirectDecide(HttpRedirectDecide),
        }
    }

    fn params() -> HttpSendParams {
        HttpSendParams::new(HttpRequest::get(Url::parse("http://example.com/").unwrap()))
    }

    fn ok() -> HttpResponse {
        HttpResponse {
            status: HttpStatusCode(204),
            version: "HTTP/1.1".into(),
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// A redirect from `http://example.com/` to `to`, proposing
    /// `proposed`.
    fn decide(to: &str, proposed: HttpRedirectDecision) -> HttpRedirectDecideParams {
        HttpRedirectDecideParams {
            status: HttpStatusCode(302),
            method: "GET".into(),
            from: Url::parse("http://example.com/").unwrap(),
            to: Url::parse(to).unwrap(),
            same_origin: false,
            proposed,
        }
    }

    /// A layer passing every request of `inner` down to [`Outer`].
    async fn relay<F: Future + ?Sized>(inner: Pin<&mut F>) -> F::Output {
        let mut pump = Pump::<Http, _, _>::new(inner, ReadBufferNone::default());

        loop {
            match pump.resume() {
                PumpState::Yielded { request, answer } => {
                    request.forward(Io::<Outer>::new(), answer).await
                }
                PumpState::Complete(output) => break output,
            }
        }
    }

    #[test]
    fn a_layer_forwards_the_http_requests_as_they_are() {
        let inner = pin!(async {
            let io = Io::<Http>::new();
            let sent = http_send(io, params()).await;
            let head = http_stream_open(io, params()).await;
            let piece = http_stream_read(io, HttpStream(7)).await;
            let closed = http_stream_close(io, HttpStream(7)).await;
            let proposed = HttpRedirectDecision::Stop;
            let decided = http_redirect_decide(io, decide("http://other.example/", proposed));
            (sent, head, piece, closed, decided.await)
        });

        let coroutine = pin!(relay(inner));
        let mut pump = Pump::<Outer, _, _>::new(coroutine, ReadBufferNone::default());

        let (sent, head, piece, closed, decided) = loop {
            match pump.resume() {
                PumpState::Yielded { request, answer } => match request {
                    OuterYield::Send(params) => {
                        assert_eq!(params.request.url.as_str(), "http://example.com/");
                        answer.reply(OuterOutput::Send(Ok(ok())))
                    }
                    OuterYield::StreamOpen(_) => {
                        let stream = HttpStream(7);
                        let head = HttpStreamHead {
                            stream,
                            response: ok(),
                        };
                        answer.reply(OuterOutput::StreamOpen(Ok(head)))
                    }
                    OuterYield::StreamRead(stream) => {
                        assert_eq!(stream, HttpStream(7));
                        answer.reply(OuterOutput::StreamRead(Ok(Some(b"piece".to_vec()))))
                    }
                    OuterYield::StreamClose(_) => answer.reply(OuterOutput::StreamClose(Ok(()))),
                    OuterYield::RedirectDecide(params) => {
                        assert_eq!(params.to.as_str(), "http://other.example/");
                        let decision = HttpRedirectDecision::FollowWithAuth;
                        answer.reply(OuterOutput::RedirectDecide(decision))
                    }
                },
                PumpState::Complete(output) => break output,
            }
        };

        assert_eq!(*sent.unwrap().status, 204);
        assert_eq!(head.unwrap().stream, HttpStream(7));
        assert_eq!(piece.unwrap().as_deref(), Some(&b"piece"[..]));
        closed.unwrap();
        assert_eq!(decided, HttpRedirectDecision::FollowWithAuth);
    }

    #[derive(Debug)]
    struct PlatformError;

    impl fmt::Display for PlatformError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("platform failure")
        }
    }

    impl Error for PlatformError {}

    #[test]
    fn a_host_fails_an_exchange_with_its_own_error() {
        let coroutine = pin!(http_send(Io::<Http>::new(), params()));
        let mut pump = Pump::<Http, _, _>::new(coroutine, ReadBufferNone::default());

        let sent = loop {
            match pump.resume() {
                PumpState::Yielded { answer, .. } => {
                    answer.fail::<HttpSend>(NetError::Failed(Arc::new(PlatformError)))
                }
                PumpState::Complete(output) => break output,
            }
        };

        let Err(HttpSendError::Net(NetError::Failed(err))) = sent else {
            panic!("expected the host's failure, got {sent:?}");
        };

        assert!(err.downcast_ref::<PlatformError>().is_some());
    }

    /// Every refusal reads as refused, every failure of the exchange
    /// does not, whoever answered.
    #[test]
    fn is_refused_tells_a_refusal_from_a_failure() {
        use crate::{rfc9110::request::HttpRequestError, rfc9112::send::Http11SendError};

        let refused = [
            HttpSendError::UrlUnsupportedScheme("ftp".into()),
            HttpSendError::UrlMissingHost,
            HttpSendError::UnknownStream(HttpStream(1)),
            HttpSendError::Send(Http11SendError::InvalidRequest(
                HttpRequestError::InvalidMethod("GE T".into()),
            )),
        ];

        for err in &refused {
            assert!(err.is_refused(), "{err:?}");
        }

        let failed = [
            HttpSendError::Connect(NetError::TimedOut),
            HttpSendError::Net(NetError::Eof),
            HttpSendError::Net(NetError::Interrupted),
            HttpSendError::Send(Http11SendError::Eof),
            HttpSendError::Send(Http11SendError::BodyTooLarge(1)),
        ];

        for err in &failed {
            assert!(!err.is_refused(), "{err:?}");
        }
    }

    /// A request to `url` with `method`, carrying credentials and a `Host`
    /// of its own.
    fn sent(method: &str, url: &str) -> HttpSendParams {
        let mut request = HttpRequest::get(Url::parse(url).unwrap())
            .header("Host", "example.com")
            .header("Authorization", "Bearer s3cr3t")
            .header("cookie", "sid=abc123")
            .header("Accept", "*/*");

        request.method = method.into();

        let mut params = HttpSendParams::new(request);
        params.profile = NetProfile(2);
        params.max_body_len = 7;
        params
    }

    fn redirect(status: u16, location: &str) -> HttpResponse {
        HttpResponse {
            status: HttpStatusCode(status),
            version: "HTTP/1.1".into(),
            headers: alloc::vec![("location".into(), location.into())],
            body: Vec::new(),
        }
    }

    /// Runs [`http_redirect_follow`] for `sent` and `response`, proposing
    /// `proposed`, the host deciding with `decision`; gives the next
    /// exchange and what the host was asked.
    fn follow(
        sent: &HttpSendParams,
        response: &HttpResponse,
        proposed: HttpRedirectDecision,
        decision: HttpRedirectDecision,
    ) -> (Option<HttpSendParams>, Vec<HttpRedirectDecideParams>) {
        let io = Io::<Http>::new();
        let coroutine = pin!(http_redirect_follow(io, sent, response, |_| proposed));
        let mut pump = Pump::<Http, _, _>::new(coroutine, ReadBufferNone::default());
        let mut asked = Vec::new();

        loop {
            match pump.resume() {
                PumpState::Yielded {
                    request: HttpYield::RedirectDecide(params),
                    answer,
                } => {
                    asked.push(params);
                    answer.reply(HttpOutput::RedirectDecide(decision));
                }
                PumpState::Yielded { .. } => panic!("only a redirect to decide is asked"),
                PumpState::Complete(next) => break (next, asked),
            }
        }
    }

    fn header<'a>(params: &'a HttpSendParams, name: &str) -> Option<&'a str> {
        let headers = &params.request.headers;
        let mut found = headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name));
        found.next().map(|(_, value)| value.as_str())
    }

    #[test]
    fn redirect_follow_asks_then_keeps_the_credentials_with_auth() {
        let sent = sent("GET", "http://example.com/a?x=1");
        let response = redirect(307, "http://other.example/b");
        let proposed = HttpRedirectDecision::Stop;
        let decision = HttpRedirectDecision::FollowWithAuth;
        let (next, asked) = follow(&sent, &response, proposed, decision);

        assert_eq!(asked.len(), 1);
        assert_eq!(*asked[0].status, 307);
        assert_eq!(asked[0].method, "GET");
        assert_eq!(asked[0].from.as_str(), "http://example.com/a?x=1");
        assert_eq!(asked[0].to.as_str(), "http://other.example/b");
        assert!(!asked[0].same_origin);
        assert_eq!(asked[0].proposed, proposed);

        let next = next.expect("the host decided to follow");
        assert_eq!(next.request.method, "GET");
        assert_eq!(next.request.url.as_str(), "http://other.example/b");
        assert_eq!(next.profile, NetProfile(2));
        assert_eq!(next.max_body_len, 7);
        assert_eq!(header(&next, "authorization"), Some("Bearer s3cr3t"));
        assert_eq!(header(&next, "cookie"), Some("sid=abc123"));
        assert_eq!(header(&next, "accept"), Some("*/*"));
        assert_eq!(header(&next, "host"), None);
    }

    #[test]
    fn redirect_follow_without_auth_drops_only_the_credentials() {
        let sent = sent("HEAD", "http://example.com/a");
        let response = redirect(301, "/b");
        let proposed = HttpRedirectDecision::FollowWithAuth;
        let decision = HttpRedirectDecision::FollowWithoutAuth;
        let (next, asked) = follow(&sent, &response, proposed, decision);

        assert!(asked[0].same_origin);
        assert_eq!(asked[0].proposed, proposed);

        let next = next.expect("the host decided to follow");
        assert_eq!(next.request.method, "HEAD");
        assert_eq!(next.request.url.as_str(), "http://example.com/b");
        assert_eq!(header(&next, "authorization"), None);
        assert_eq!(header(&next, "cookie"), None);
        assert_eq!(header(&next, "accept"), Some("*/*"));
    }

    /// A host stopping overrides a coroutine proposing to follow.
    #[test]
    fn redirect_follow_stopped_by_the_host_gives_nothing() {
        let sent = sent("GET", "http://example.com/a");
        let response = redirect(302, "/b");
        let proposed = HttpRedirectDecision::FollowWithAuth;
        let (next, asked) = follow(&sent, &response, proposed, HttpRedirectDecision::Stop);

        assert_eq!(asked.len(), 1);
        assert!(next.is_none());
    }

    /// A WebDAV discovery is a PROPFIND: its redirect asks, and the next
    /// exchange keeps its method, body and headers.
    #[test]
    fn redirect_follow_on_a_propfind_asks_and_keeps_its_body() {
        let mut sent = sent("PROPFIND", "https://example.com/.well-known/caldav");
        sent.request.body = b"<propfind/>".to_vec();
        let response = redirect(301, "https://dav.example.com/");
        let proposed = HttpRedirectDecision::Stop;
        let decision = HttpRedirectDecision::FollowWithoutAuth;
        let (next, asked) = follow(&sent, &response, proposed, decision);

        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].method, "PROPFIND");
        assert!(!asked[0].same_origin);

        let next = next.expect("the host decided to follow");
        assert_eq!(next.request.method, "PROPFIND");
        assert_eq!(next.request.url.as_str(), "https://dav.example.com/");
        assert_eq!(next.request.body, b"<propfind/>");
        assert_eq!(header(&next, "accept"), Some("*/*"));
        assert_eq!(header(&next, "authorization"), None);
    }

    /// Every safe method asks, whatever the redirect status: RFC 9110's
    /// four and the WebDAV PROPFIND and REPORT.
    #[test]
    fn redirect_follow_on_every_safe_method_asks() {
        let safe = ["GET", "HEAD", "OPTIONS", "TRACE", "PROPFIND", "REPORT"];

        for method in safe {
            for status in [301, 302, 303, 307, 308] {
                let sent = sent(method, "http://example.com/a");
                let response = redirect(status, "/b");
                let follow_all = HttpRedirectDecision::FollowWithAuth;
                let (next, asked) = follow(&sent, &response, follow_all, follow_all);

                assert_eq!(asked.len(), 1, "{method} {status} did not ask");
                assert_eq!(asked[0].method, method);
                let next = next.expect("the host decided to follow");
                assert_eq!(next.request.method, method);
            }
        }
    }

    /// A method that is not safe never asks, idempotent or not, so that
    /// a request changing the server's state is never sent again
    /// elsewhere. Methods are case-sensitive: a lowercase `propfind` is
    /// another method.
    #[test]
    fn redirect_follow_on_an_unsafe_method_never_asks() {
        let unsafe_methods = [
            "PUT",
            "DELETE",
            "PATCH",
            "PROPPATCH",
            "MKCOL",
            "COPY",
            "MOVE",
            "LOCK",
            "UNLOCK",
            "MKCALENDAR",
            "propfind",
        ];

        for method in unsafe_methods {
            for status in [301, 302, 303, 307, 308] {
                let sent = sent(method, "http://example.com/a");
                let response = redirect(status, "/b");
                let follow_all = HttpRedirectDecision::FollowWithAuth;
                let (next, asked) = follow(&sent, &response, follow_all, follow_all);

                assert!(asked.is_empty(), "{method} {status} asked");
                assert!(next.is_none(), "{method} {status} followed");
            }
        }
    }

    /// A redirect leaving `https` never asks and never follows, whatever
    /// the host would decide, its status and the method being safe.
    #[test]
    fn redirect_follow_leaving_https_never_asks() {
        let targets = [
            "http://example.com/b",
            "http://other.example/b",
            "ws://example.com/b",
            "ftp://example.com/b",
        ];

        for to in targets {
            for status in [301, 302, 303, 307, 308] {
                let sent = sent("GET", "https://example.com/a");
                let response = redirect(status, to);
                let follow_all = HttpRedirectDecision::FollowWithAuth;
                let (next, asked) = follow(&sent, &response, follow_all, follow_all);

                assert!(asked.is_empty(), "{status} to {to} asked");
                assert!(next.is_none(), "{status} to {to} followed");
            }
        }
    }

    /// A redirect staying on `https`, or rising from `http` to `https`,
    /// still asks and follows as the host decides.
    #[test]
    fn redirect_follow_onto_https_asks() {
        let hops = [
            ("https://example.com/a", "https://other.example/b"),
            ("http://example.com/a", "https://example.com/b"),
            ("http://example.com/a", "http://other.example/b"),
        ];

        for (from, to) in hops {
            let sent = sent("GET", from);
            let response = redirect(302, to);
            let follow_all = HttpRedirectDecision::FollowWithAuth;
            let (next, asked) = follow(&sent, &response, follow_all, follow_all);

            assert_eq!(asked.len(), 1, "{from} to {to} did not ask");
            let next = next.expect("the host decided to follow");
            assert_eq!(next.request.url.as_str(), to);
        }
    }

    /// A POST never asks, so that it is never sent again elsewhere,
    /// whatever its redirect.
    #[test]
    fn redirect_follow_on_a_post_never_asks() {
        for status in [301, 302, 303, 307, 308] {
            let sent = sent("POST", "http://example.com/a");
            let response = redirect(status, "/b");
            let follow_all = HttpRedirectDecision::FollowWithAuth;
            let (next, asked) = follow(&sent, &response, follow_all, follow_all);

            assert!(asked.is_empty(), "{status} asked");
            assert!(next.is_none(), "{status} followed");
        }
    }

    /// A response that is no redirect never asks, a 300 or a 304 carrying
    /// a location included.
    #[test]
    fn redirect_follow_on_another_response_never_asks() {
        for status in [200, 300, 304, 404] {
            let sent = sent("GET", "http://example.com/a");
            let response = redirect(status, "/b");
            let follow_all = HttpRedirectDecision::FollowWithAuth;
            let (next, asked) = follow(&sent, &response, follow_all, follow_all);

            assert!(asked.is_empty(), "{status} asked");
            assert!(next.is_none(), "{status} followed");
        }
    }

    /// The URLs of a redirect to decide print redacted.
    #[test]
    fn redirect_decide_params_debug_redacts_the_urls() {
        let to = "https://alice:hunter2@other.example/?token=s3cr3t";
        let mut params = decide(to, HttpRedirectDecision::Stop);
        params.from = Url::parse("https://example.com/?code=abc123").unwrap();

        let debug = alloc::format!("{params:?}");
        assert!(!debug.contains("hunter2"), "{debug}");
        assert!(!debug.contains("s3cr3t"), "{debug}");
        assert!(!debug.contains("abc123"), "{debug}");
        assert!(debug.contains("other.example"), "{debug}");
    }

    #[test]
    fn set_profile_stamps_the_exchanges_only() {
        let profile = NetProfile(3);
        let decision = HttpRedirectDecision::Stop;

        let mut asks = [
            HttpYield::Send(params()),
            HttpYield::StreamOpen(params()),
            HttpYield::StreamRead(HttpStream(1)),
            HttpYield::StreamClose(HttpStream(1)),
            HttpYield::RedirectDecide(decide("http://other.example/", decision)),
        ];

        for ask in &mut asks {
            ask.set_profile(profile);
        }

        let [HttpYield::Send(send), HttpYield::StreamOpen(open), ..] = &asks else {
            unreachable!();
        };

        assert_eq!(send.profile, profile);
        assert_eq!(open.profile, profile);
        assert!(matches!(asks[2], HttpYield::StreamRead(HttpStream(1))));
        assert!(matches!(asks[3], HttpYield::StreamClose(HttpStream(1))));
    }

    #[derive(Debug)]
    enum ApiError {
        Status(u16),
        Client(HttpClientError),
    }

    impl fmt::Display for ApiError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                Self::Status(status) => write!(f, "API status {status}"),
                Self::Client(_) => f.write_str("API call failed"),
            }
        }
    }

    impl Error for ApiError {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            match self {
                Self::Status(_) => None,
                Self::Client(err) => Some(err),
            }
        }
    }

    /// The walk finds the failure of the exchange wherever it lies in the
    /// chain, behind an [`HttpClientError`] too, and nothing for a refusal
    /// or a chain without an exchange.
    #[test]
    fn http_send_error_finds_a_failure_never_a_refusal() {
        use alloc::boxed::Box;

        let lost = || HttpSendError::Net(NetError::Eof);
        let refused = || HttpSendError::UrlMissingHost;

        let transport = |err: HttpSendError| HttpClientError::Transport(Box::new(err));
        let client = |err| ApiError::Client(transport(err));

        let found: [&(dyn Error + 'static); 4] = [
            &lost(),
            &ApiError::Client(HttpClientError::Send(lost())),
            &client(lost()),
            &crate::rfc8615::well_known::HttpWellKnownError::Send(lost()),
        ];

        for err in found {
            let send = http_send_error(err);
            assert!(matches!(send, Some(HttpSendError::Net(_))), "{err:?}");
        }

        let none: [&(dyn Error + 'static); 5] = [
            &refused(),
            &client(refused()),
            &ApiError::Status(500),
            &HttpClientError::StreamingNotChunked(200),
            &NetError::Eof,
        ];

        for err in none {
            assert!(http_send_error(err).is_none(), "{err:?}");
        }

        assert!(transport(lost()).http_send_error().is_some());
        assert!(HttpClientError::Send(lost()).http_send_error().is_some());
        assert!(HttpClientError::Send(refused()).http_send_error().is_none());
    }

    /// Each message of a chain says its own level once: none repeats the
    /// message of the error its `source` returns (GUIDELINES crate-009).
    #[test]
    fn no_error_message_repeats_its_source() {
        use alloc::{boxed::Box, string::ToString, vec, vec::Vec};

        use crate::{
            rfc1945::send::Http10SendError,
            rfc8615::well_known::HttpWellKnownError,
            rfc9110::request::HttpRequestError,
            rfc9112::{
                chunk::Http11ChunksReadError, chunk_stream::Http11ChunksReadStreamError,
                read_headers::Http11HeadersReadError,
            },
        };

        let failed = || NetError::Failed(Arc::new(PlatformError));
        let invalid = || HttpRequestError::InvalidMethod("G T".into());
        let chunks = || Http11ChunksReadError::Net(failed());

        let errors: Vec<Box<dyn Error>> = vec![
            Box::new(HttpSendError::Connect(failed())),
            Box::new(HttpSendError::Net(failed())),
            Box::new(HttpSendError::Send(Http11SendError::ReadChunks(chunks()))),
            Box::new(Http11SendError::Net(failed())),
            Box::new(Http11SendError::ReadChunks(chunks())),
            Box::new(Http11SendError::InvalidRequest(invalid())),
            Box::new(Http10SendError::Net(failed())),
            Box::new(Http10SendError::InvalidRequest(invalid())),
            Box::new(Http11HeadersReadError::Net(failed())),
            Box::new(Http11ChunksReadStreamError::Net(failed())),
            Box::new(HttpWellKnownError::Send(HttpSendError::Net(failed()))),
            Box::new(HttpClientError::Send(HttpSendError::Connect(failed()))),
        ];

        for err in errors {
            let mut cur: Option<&dyn Error> = Some(err.as_ref());
            let mut chain = Vec::new();

            while let Some(err) = cur {
                chain.push(err.to_string());
                cur = err.source();
            }

            for pair in chain.windows(2) {
                assert!(!pair[0].contains(&pair[1]), "{chain:#?}");
            }
        }
    }
}
