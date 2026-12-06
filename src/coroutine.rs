//! The HTTP side of the coroutine core: the exchange request API crates
//! bind, the streaming requests, and the vocabulary holding them.
//!
//! The core itself (requests, vocabularies, driver, pump, buffers,
//! layers) lives in [io-free](io_free). A coroutine of an API crate (JMAP,
//! WebDAV, Graph and the others) asks [`HttpSend`] and nothing else: the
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
//! A redirect comes back as its 3xx response: neither the layer nor the
//! exchange follows it, the caller decides
//! ([`HttpRedirect`](crate::rfc9110::send::HttpRedirect)).
//!
//! A body too large to hold, or one that never ends (server-sent events),
//! streams instead: [`HttpStreamOpen`] sends the request and gives the
//! head, each [`HttpStreamRead`] the next piece of the body as it came,
//! and [`HttpStreamClose`] ends the stream early. A stream is read to its
//! end or closed: until then its connection stays busy.
//!
//! Every request here replies an owned value, so a layer passes it one
//! level down as it is ([`Forward`], through [`forward::owned`]), and a
//! host fails it with a network error ([`NetFallible`]).
//!
//! A host answering [`HttpSend`] itself matches it in its own loop:
//!
//! ```rust
//! use std::pin::pin;
//!
//! use io_free::{
//!     buffer::ReadBuffer,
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
//! let mut pump = Pump::<Http, _, _>::new(coroutine, ReadBuffer::new(1, 1));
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

use core::future::Future;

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
use thiserror::Error;

use crate::{
    rfc9110::{request::HttpRequest, response::HttpResponse, send::HTTP_DEFAULT_MAX_BODY_LEN},
    rfc9112::send::Http11SendError,
};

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
#[derive(Debug, Error)]
pub enum HttpSendError {
    /// The request URL carries a scheme other than `http` and `https`.
    #[error("HTTP send failed: unsupported URL scheme `{0}`")]
    UrlUnsupportedScheme(String),
    /// The request URL carries no host.
    #[error("HTTP send failed: URL has no host")]
    UrlMissingHost,
    /// The connection could not be opened (the connect, or the TLS
    /// handshake it runs): no byte of the request was written.
    #[error("HTTP send failed: connect: {0}")]
    Connect(#[source] NetError),
    /// The exchange failed, its connection closed.
    #[error(transparent)]
    Send(Http11SendError),
    /// The connection or the host failed once the exchange started, or
    /// the host interrupted it.
    #[error("HTTP send failed: {0}")]
    Net(#[source] NetError),
    /// A streaming request named a stream the host does not hold, never
    /// opened or already ended.
    #[error("HTTP stream {0:?} unknown")]
    UnknownStream(HttpStream),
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

#[cfg(test)]
mod tests {
    use core::pin::{Pin, pin};

    use alloc::sync::Arc;

    use io_free::{
        buffer::ReadBuffer,
        pump::{Pump, PumpState},
    };
    use url::Url;

    use crate::{coroutine::*, rfc9110::status::HttpStatusCode};

    vocab! {
        Outer, OuterYield, OuterOutput {
            Send(HttpSend),
            StreamOpen(HttpStreamOpen),
            StreamRead(HttpStreamRead),
            StreamClose(HttpStreamClose),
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

    /// A layer passing every request of `inner` down to [`Outer`].
    async fn relay<F: Future + ?Sized>(inner: Pin<&mut F>) -> F::Output {
        let mut pump = Pump::<Http, _, _>::new(inner, ReadBuffer::new(1, 1));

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
            (sent, head, piece, closed)
        });

        let coroutine = pin!(relay(inner));
        let mut pump = Pump::<Outer, _, _>::new(coroutine, ReadBuffer::new(1, 1));

        let (sent, head, piece, closed) = loop {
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
                },
                PumpState::Complete(output) => break output,
            }
        };

        assert_eq!(*sent.unwrap().status, 204);
        assert_eq!(head.unwrap().stream, HttpStream(7));
        assert_eq!(piece.unwrap().as_deref(), Some(&b"piece"[..]));
        closed.unwrap();
    }

    #[derive(Debug, Error)]
    #[error("platform failure")]
    struct PlatformError;

    #[test]
    fn a_host_fails_an_exchange_with_its_own_error() {
        let coroutine = pin!(http_send(Io::<Http>::new(), params()));
        let mut pump = Pump::<Http, _, _>::new(coroutine, ReadBuffer::new(1, 1));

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
}
