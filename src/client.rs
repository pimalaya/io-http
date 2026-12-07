//! # HTTP client surfaces
//!
//! Two traits and one implementation of them. [`HttpClient`] and
//! [`HttpClientAsync`] carry the request surface (`client` feature, no
//! std): implement one `run` method that pumps a coroutine over the
//! [`Http`] vocabulary, and inherit every command. [`HttpClientStd`]
//! (`std` feature) is the opinionated blocking implementation: an
//! [`HttpLayer`] answering those coroutines over pimalaya-stream's
//! `NetHost`.
//!
//! The crate picks no TLS provider: the application enables one on
//! pimalaya-stream (`rustls-ring`, `rustls-aws` or `native-tls`), and
//! feature unification hands it to the host. Without one, an `https`
//! request fails at its connection.
//!
//! [`HttpLayer`]: crate::layer::HttpLayer

use core::{error::Error, fmt, future::Future};
#[cfg(feature = "std")]
use core::{
    pin::{Pin, pin},
    time::Duration,
};

use alloc::boxed::Box;
#[cfg(feature = "std")]
use alloc::{string::String, vec, vec::Vec};

use io_free::io::Io;
#[cfg(feature = "std")]
use io_free::{
    buffer::{ReadBufferNone, ReadBuffers},
    net::Net,
    pump::{Pump, PumpState},
};
#[cfg(feature = "std")]
use pimalaya_stream::net::NetHost;

use crate::{
    coroutine::{Http, HttpSendError, HttpSendParams, http_send, http_send_error},
    rfc1945::send::Http10SendError,
    rfc9110::{request::HttpRequest, response::HttpResponse},
    rfc9112::send::Http11SendError,
    sse::frame::SseFrameParserError,
};
#[cfg(feature = "std")]
use crate::{
    coroutine::{HttpStream, http_stream_close, http_stream_open, http_stream_read},
    layer::{HttpLayer, http_endpoint},
    rfc1945::send::http10_send,
    rfc9110::{
        headers::HTTP_TRANSFER_ENCODING,
        send::{HttpSendOptions, HttpSendOutput},
    },
    rfc9112::{chunk::Http11ChunksReadError, read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN},
    sse::frame::{SseFrame, SseFrameParser},
};

/// The vocabulary token every client command runs with.
pub const IO: Io<Http> = Io::new();

/// How long a read of [`HttpClientStd`] waits for the server, by default:
/// 60 s, what the streams of pimalaya-stream waited before.
#[cfg(feature = "std")]
#[cfg_attr(docsrs, doc(cfg(feature = "std")))]
pub const HTTP_READ_TIMEOUT: Duration = Duration::from_secs(60);

/// The capacity the read buffers of [`HttpClientStd`] start with.
#[cfg(feature = "std")]
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// The most a read buffer of [`HttpClientStd`] grows to: past the largest
/// head, so that a head too long fails in its coroutine with
/// `HeadersTooLarge` before the buffer is full. A body moves out as it is
/// read and never needs it.
#[cfg(feature = "std")]
const READ_BUFFER_LIMIT: usize = 16 * HTTP_DEFAULT_MAX_HEADERS_LEN;

/// The network vocabulary token the layer of [`HttpClientStd`] runs with.
#[cfg(feature = "std")]
const NET: Io<Net> = Io::new();

/// Errors returned by the client surfaces.
///
/// Every variant but [`Self::StreamingNotChunked`] is transparent: it
/// shows its inner error's message and hands on its inner error's
/// source.
#[derive(Debug)]
pub enum HttpClientError {
    /// An HTTP/1.0 exchange failed.
    Http10Send(Http10SendError),
    /// An HTTP/1.1 exchange failed.
    Http11Send(Http11SendError),
    /// An exchange of the [`Http`] vocabulary failed.
    Send(HttpSendError),
    /// The streaming response did not use chunked transfer coding.
    StreamingNotChunked(u16),
    /// The Server-Sent Events frame parser failed.
    SseFrameParser(SseFrameParserError),
    /// The implementor's own transport failed.
    ///
    /// [`HttpClientStd`] answers its network failures to the coroutine,
    /// so they come back in its error; this variant is for failures
    /// outside any coroutine, such as a JNI upcall or a runtime-specific
    /// socket error.
    Transport(Box<dyn Error + Send + Sync>),
}

impl fmt::Display for HttpClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Http10Send(err) => fmt::Display::fmt(err, f),
            Self::Http11Send(err) => fmt::Display::fmt(err, f),
            Self::Send(err) => fmt::Display::fmt(err, f),
            Self::StreamingNotChunked(status) => write!(
                f,
                "HTTP streaming requires `Transfer-Encoding: chunked` (got status `{status}`)"
            ),
            Self::SseFrameParser(err) => fmt::Display::fmt(err, f),
            Self::Transport(err) => fmt::Display::fmt(err, f),
        }
    }
}

impl Error for HttpClientError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Http10Send(err) => err.source(),
            Self::Http11Send(err) => err.source(),
            Self::Send(err) => err.source(),
            Self::StreamingNotChunked(_) => None,
            Self::SseFrameParser(err) => err.source(),
            Self::Transport(err) => err.source(),
        }
    }
}

impl From<Http10SendError> for HttpClientError {
    fn from(err: Http10SendError) -> Self {
        Self::Http10Send(err)
    }
}

impl From<Http11SendError> for HttpClientError {
    fn from(err: Http11SendError) -> Self {
        Self::Http11Send(err)
    }
}

impl From<HttpSendError> for HttpClientError {
    fn from(err: HttpSendError) -> Self {
        Self::Send(err)
    }
}

impl From<SseFrameParserError> for HttpClientError {
    fn from(err: SseFrameParserError) -> Self {
        Self::SseFrameParser(err)
    }
}

impl HttpClientError {
    /// The [`HttpSendError`] of the exchange that failed, if any, a
    /// refusal apart ([`http_send_error`]): the one of [`Self::Send`], or
    /// the one the source chain of [`Self::Transport`] holds.
    pub fn http_send_error(&self) -> Option<&HttpSendError> {
        match self {
            Self::Send(err) => http_send_error(err),
            Self::Transport(err) => http_send_error(err.as_ref()),
            _ => None,
        }
    }
}

/// Blocking HTTP request surface: implement [`run`] and inherit the
/// commands.
///
/// [`HttpClientStd`] implements it with an [`HttpLayer`] over
/// pimalaya-stream's `NetHost`; a caller whose transport is its own (a
/// platform HTTP stack, a JNI upcall bridge, an in-memory test double)
/// implements the same one method, answering [`HttpSend`], the streaming
/// requests and [`HttpRedirectDecide`], and gets the rest.
///
/// [`run`] takes any future, as io-free pumps them: a coroutine of
/// another vocabulary, or a future that is no coroutine at all, compiles
/// and panics at its first resume. The commands below run over [`Http`],
/// as the coroutines of the API crates can.
///
/// The host stamps the network profile: a coroutine asks its exchanges
/// with the default [`NetProfile`], and a host serving several backends
/// sets the profile of the one whose coroutine it runs on each request
/// before answering it ([`HttpYield::set_profile`]).
///
/// The coroutines read with no deadline of their own: [`run`] bounds each
/// read, as [`HttpClientStd`] does with its `read_timeout`, or a server
/// gone silent blocks the run for ever.
///
/// A host hands a 3xx response back unchanged and never follows it
/// itself: following would send the request, its `Authorization`
/// included, to an origin the coroutine never chose. A coroutine for
/// which a redirect belongs to the protocol (a well-known URI, a session
/// or metadata discovery) asks [`HttpRedirectDecide`] before following
/// one: the host answers it to decide, or leaves it to [`HttpLayer`],
/// which replies what the coroutine proposed. The commands below follow
/// nothing: a redirect comes back as its response ([`HttpRedirect`]).
///
/// A host may resend a safe request: [`HttpLayer`], which
/// [`HttpClientStd`] runs, sends a GET, a HEAD, an OPTIONS, a TRACE, a
/// PROPFIND or a REPORT once more on a new connection when a reused one
/// fails before any byte of the response. It never sends a write again: a
/// PUT, a PATCH, a POST or a DELETE lost that way is written once and
/// fails with the network error that lost it, which
/// [`HttpClientError::http_send_error`] finds. Its first attempt may have
/// landed, so read the resource again before sending it again.
///
/// The trait is not dyn-compatible, because [`run`] is generic.
///
/// [`run`]: Self::run
/// [`HttpSend`]: crate::coroutine::HttpSend
/// [`HttpRedirectDecide`]: crate::coroutine::HttpRedirectDecide
/// [`HttpYield::set_profile`]: crate::coroutine::HttpYield::set_profile
/// [`HttpRedirect`]: crate::rfc9110::send::HttpRedirect
/// [`HttpLayer`]: crate::layer::HttpLayer
/// [`NetProfile`]: io_free::net::NetProfile
pub trait HttpClient {
    /// Runs a coroutine over [`Http`] to completion, answering its
    /// requests against the transport.
    fn run<F, T, E>(&mut self, coroutine: F) -> Result<T, HttpClientError>
    where
        F: Future<Output = Result<T, E>>,
        HttpClientError: From<E>;

    /// Sends one request with the default profile and body bound, and
    /// receives its response.
    fn send(&mut self, request: HttpRequest) -> Result<HttpResponse, HttpClientError> {
        self.send_with(HttpSendParams::new(request))
    }

    /// Sends one request with the profile and body bound of `params`, and
    /// receives its response.
    fn send_with(&mut self, params: HttpSendParams) -> Result<HttpResponse, HttpClientError> {
        self.run(http_send(IO, params))
    }
}

/// Async HTTP request surface, the [`HttpClient`] twin for callers
/// whose transport is a future.
///
/// Everything [`HttpClient`] documents applies here, the profile stamped
/// by the host, the read deadline, the redirects and the resends included,
/// plus the `Send` bounds. They are load-bearing rather than defensive: a
/// plain `async fn` in a trait cannot promise that the future it returns is
/// `Send`, so anything built from the default bodies would fail to
/// compile under `tokio::spawn`, which is the first thing a
/// worker-spawning consumer reaches for. Declaring the return type
/// explicitly as `impl Future<..> + Send`, with `Send` as a supertrait so
/// `&mut Self` carries through, keeps the defaults spawnable.
///
/// [`HttpClient`] deliberately carries no such bound. A blocking call
/// returns a value, so there is no future whose auto-traits need
/// pinning down, and requiring `Send` there would exclude a perfectly
/// good client built on a thread-affine handle.
pub trait HttpClientAsync: Send {
    /// Runs a coroutine over [`Http`] to completion, answering its
    /// requests against the transport.
    fn run<F, T, E>(
        &mut self,
        coroutine: F,
    ) -> impl Future<Output = Result<T, HttpClientError>> + Send
    where
        F: Future<Output = Result<T, E>> + Send,
        T: Send,
        E: Send,
        HttpClientError: From<E>;

    /// Sends one request with the default profile and body bound, and
    /// receives its response.
    fn send(
        &mut self,
        request: HttpRequest,
    ) -> impl Future<Output = Result<HttpResponse, HttpClientError>> + Send {
        self.send_with(HttpSendParams::new(request))
    }

    /// Sends one request with the profile and body bound of `params`, and
    /// receives its response.
    fn send_with(
        &mut self,
        params: HttpSendParams,
    ) -> impl Future<Output = Result<HttpResponse, HttpClientError>> + Send {
        self.run(http_send(IO, params))
    }
}

/// Std-blocking HTTP client: pimalaya-stream's [`NetHost`], the layer
/// keeping one connection per origin on it, and the read buffers of
/// those connections.
///
/// The buffers outlive every request, so bytes a response left unread
/// stay with their connection, which the layer then refuses to reuse.
///
/// An API crate's std client wraps it, running its own coroutines
/// through [`HttpClient::run`] (its error mapped there), tuning
/// [`Self::layer`] and [`Self::read_timeout`], and closing its
/// connections with [`Self::close_connections`].
#[cfg(feature = "std")]
#[cfg_attr(docsrs, doc(cfg(feature = "std")))]
pub struct HttpClientStd {
    host: NetHost,
    buffers: ReadBuffers,
    layer: HttpLayer,
    /// How long a read waits for the server when the request asked no
    /// deadline of its own, `None` waiting for ever.
    ///
    /// Defaults to [`HTTP_READ_TIMEOUT`]: a server gone silent, or a
    /// connection a middle-box dropped, fails the request as lost rather
    /// than blocking it. An event stream that may stay silent longer
    /// raises it.
    ///
    /// Each request sets it as the read timeout of the host
    /// ([`NetHost::set_read_timeout`]), so it bounds every read asking no
    /// deadline, which is every read but the layer's check of an idle
    /// connection. It bounds the connect too, through a proxy or not, the
    /// TLS handshake and each write to a server not reading, set as the
    /// connect and write timeouts of the host
    /// ([`NetHost::set_connect_timeout`], [`NetHost::set_write_timeout`]).
    /// Each replaces the one the host held. Only the name resolution waits
    /// for ever.
    pub read_timeout: Option<Duration>,
}

#[cfg(feature = "std")]
impl Default for HttpClientStd {
    /// A client whose host takes the default TLS and proxy.
    fn default() -> Self {
        Self::new(NetHost::default())
    }
}

#[cfg(feature = "std")]
impl fmt::Debug for HttpClientStd {
    /// Shows the layer and the read timeout, not the host, whose TLS and
    /// proxy settings may hold credentials, nor the read buffers, which
    /// may hold the bytes of a response.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpClientStd")
            .field("layer", &self.layer)
            .field("read_timeout", &self.read_timeout)
            .finish_non_exhaustive()
    }
}

#[cfg(feature = "std")]
impl HttpClient for HttpClientStd {
    fn run<F, T, E>(&mut self, coroutine: F) -> Result<T, HttpClientError>
    where
        F: Future<Output = Result<T, E>>,
        HttpClientError: From<E>,
    {
        let coroutine = pin!(coroutine);
        Ok(self.pump(coroutine)?)
    }
}

#[cfg(feature = "std")]
impl HttpClientStd {
    /// Builds a client opening its connections on `host`, with the TLS
    /// and the proxy of the profile each request names.
    ///
    /// Its layer offers `http/1.1` through ALPN, as
    /// [`HttpLayer::default`] does.
    pub fn new(host: NetHost) -> Self {
        Self {
            host,
            buffers: ReadBuffers::new(READ_BUFFER_SIZE, READ_BUFFER_LIMIT),
            layer: HttpLayer::default(),
            read_timeout: Some(HTTP_READ_TIMEOUT),
        }
    }

    /// Default ALPN identifiers for HTTPS connections, those
    /// [`HttpLayer::default`] offers: `http/1.1` ([RFC 7301] + IANA
    /// registry).
    ///
    /// [RFC 7301]: https://www.rfc-editor.org/rfc/rfc7301
    pub fn default_alpn() -> Vec<String> {
        HttpLayer::default().alpn
    }

    /// The layer answering the requests: its ALPN protocols and head
    /// limit are the client's.
    pub fn layer(&mut self) -> &mut HttpLayer {
        &mut self.layer
    }

    /// Closes every connection the layer holds, the streams' too, so that
    /// the next request opens a fresh one: a device authorization poll
    /// calls it between attempts, a server rarely keeping a connection
    /// alive that long.
    ///
    /// A close failing leaves nothing to recover: the connection is gone
    /// either way.
    pub fn close_connections(&mut self) {
        let Self {
            host,
            buffers,
            layer,
            read_timeout,
        } = self;

        let close = pin!(layer.close(NET));
        let _ = net(host, buffers, *read_timeout, close);
    }

    /// Sends the request of `params` as HTTP/1.0 on a connection of its
    /// own, opened with the profile of `params` and closed once the
    /// response is read, and receives its response, the body bounded by
    /// `params`.
    ///
    /// A redirect comes back as its 3xx response.
    pub fn send_http10(&mut self, params: HttpSendParams) -> Result<HttpResponse, HttpClientError> {
        let HttpSendParams {
            request,
            profile,
            max_body_len,
        } = params;

        let alpn = vec![String::from("http/1.0")];

        let exchange = pin!(async move {
            let endpoint = http_endpoint(&request.url, alpn)?;
            let handle = NET.connect(endpoint, profile).await;
            let handle = handle.map_err(HttpSendError::Connect)?;

            let opts = HttpSendOptions {
                max_body_len,
                ..HttpSendOptions::default()
            };

            let sent = http10_send(NET, handle, &request, opts).await;
            let _ = NET.close(handle).await;
            Ok::<HttpSendOutput, HttpClientError>(sent?)
        });

        let Self {
            host,
            buffers,
            read_timeout,
            ..
        } = self;

        Ok(net(host, buffers, *read_timeout, exchange)?.response)
    }

    /// Opens an HTTP/1.1 Server-Sent Events stream; requires
    /// `Transfer-Encoding: chunked`. Consumes `self`, the client then
    /// serving the stream alone.
    pub fn send_streaming(mut self, request: HttpRequest) -> Result<SseStream, HttpClientError> {
        let params = HttpSendParams {
            max_body_len: usize::MAX,
            ..HttpSendParams::new(request)
        };

        let head = self.run(http_stream_open(IO, params))?;

        let chunked = head
            .response
            .header(HTTP_TRANSFER_ENCODING)
            .is_some_and(|enc| enc.eq_ignore_ascii_case("chunked"));

        if !chunked {
            let _ = self.run(http_stream_close(IO, head.stream));
            return Err(HttpClientError::StreamingNotChunked(*head.response.status));
        }

        Ok(SseStream {
            client: self,
            stream: head.stream,
            response: head.response,
            parser: SseFrameParser::default(),
            done: false,
        })
    }

    /// Runs a coroutine over [`Http`] to completion, each request answered
    /// by the layer over the host.
    ///
    /// The coroutine comes behind a trait object, so this loop compiles
    /// once per output type, not once per command.
    fn pump<O>(&mut self, coroutine: Pin<&mut dyn Future<Output = O>>) -> O {
        let Self {
            host,
            buffers,
            layer,
            read_timeout,
        } = self;

        let mut pump = Pump::<Http, _, _>::new(coroutine, ReadBufferNone::default());

        loop {
            match pump.resume() {
                PumpState::Yielded { request, answer } => {
                    let reply = pin!(layer.answer(NET, request));
                    answer.reply(net(host, buffers, *read_timeout, reply));
                }
                PumpState::Complete(output) => break output,
            }
        }
    }
}

/// Runs a coroutine over the network requests to completion, each answered
/// by `host`, `read_timeout` set as the host's read, connect and write
/// timeouts.
#[cfg(feature = "std")]
fn net<O>(
    host: &mut NetHost,
    buffers: &mut ReadBuffers,
    read_timeout: Option<Duration>,
    coroutine: Pin<&mut dyn Future<Output = O>>,
) -> O {
    host.set_read_timeout(read_timeout);
    host.set_connect_timeout(read_timeout);
    host.set_write_timeout(read_timeout);

    let mut pump = Pump::<Net, _, _>::new(coroutine, buffers);

    loop {
        match pump.resume() {
            PumpState::Yielded { request, answer } => host.answer(request, answer),
            PumpState::Complete(output) => break output,
        }
    }
}

/// Long-lived HTTP/1.1 Server-Sent Events stream; each
/// [`SseStream::next_frame`] / [`Iterator::next`] blocks until the next
/// event arrives or the connection closes.
#[cfg(feature = "std")]
#[cfg_attr(docsrs, doc(cfg(feature = "std")))]
pub struct SseStream {
    client: HttpClientStd,
    stream: HttpStream,
    response: HttpResponse,
    parser: SseFrameParser,
    done: bool,
}

#[cfg(feature = "std")]
impl SseStream {
    /// Parsed response headers (body is the streaming channel itself).
    pub fn response(&self) -> &HttpResponse {
        &self.response
    }

    /// Whether the server signalled the connection can be reused.
    pub fn keep_alive(&self) -> bool {
        self.response.keep_alive()
    }

    /// Last-event-id seen so far; supply via `Last-Event-ID` on reconnect.
    pub fn last_event_id(&self) -> Option<&str> {
        self.parser.last_event_id()
    }

    /// Reads and parses the body until the next event; [`None`] on
    /// connection close or zero-length chunk terminator. A line or an
    /// event over the [`SseFrameParser`] default limits ends the stream.
    pub fn next_frame(&mut self) -> Result<Option<SseFrame>, HttpClientError> {
        if self.done {
            return Ok(None);
        }

        loop {
            match self.parser.next_frame() {
                Ok(Some(frame)) => return Ok(Some(frame)),
                Ok(None) => {}
                Err(err) => {
                    self.done = true;
                    return Err(err.into());
                }
            }

            match self.client.run(http_stream_read(IO, self.stream)) {
                Ok(Some(piece)) => self.parser.feed(&piece),
                Ok(None) => {
                    self.done = true;
                    return Ok(None);
                }
                Err(err) => {
                    self.done = true;

                    return match err {
                        HttpClientError::Send(HttpSendError::Send(
                            Http11SendError::Eof
                            | Http11SendError::ReadChunks(Http11ChunksReadError::Eof),
                        )) => Ok(None),
                        err => Err(err),
                    };
                }
            }
        }
    }

    /// Closes the underlying connection.
    pub fn close(mut self) {
        if !self.done {
            let _ = self.client.run(http_stream_close(IO, self.stream));
        }
    }
}

#[cfg(feature = "std")]
impl Iterator for SseStream {
    type Item = Result<SseFrame, HttpClientError>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.next_frame() {
            Ok(Some(frame)) => Some(Ok(frame)),
            Ok(None) => None,
            Err(err) => Some(Err(err)),
        }
    }
}
