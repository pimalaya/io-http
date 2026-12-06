//! # HTTP client surfaces
//!
//! Two traits and one implementation of them. [`HttpClient`] and
//! [`HttpClientAsync`] carry the request surface: implement one `run`
//! method that pumps a coroutine over the [`Http`] vocabulary, and
//! inherit every command. [`HttpClientStd`] is the opinionated blocking
//! implementation: an [`HttpLayer`] answering those coroutines over
//! pimalaya-stream's [`NetHost`].
//!
//! The crate picks no TLS provider: the application enables one on
//! pimalaya-stream (`rustls-ring`, `rustls-aws` or `native-tls`), and
//! feature unification hands it to the host. Without one, an `https`
//! request fails at its connection.

use core::{
    future::Future,
    pin::{Pin, pin},
    time::Duration,
};

use alloc::{boxed::Box, string::String, vec, vec::Vec};

use io_free::{
    buffer::{ReadBuffer, ReadBuffers},
    io::Io,
    net::{Net, NetProfile, NetYield},
    pump::{Pump, PumpState},
};
use pimalaya_stream::net::NetHost;
use thiserror::Error;

use crate::{
    coroutine::{
        Http, HttpSendError, HttpSendParams, HttpStream, http_send, http_stream_close,
        http_stream_open, http_stream_read,
    },
    layer::{HttpLayer, http_endpoint},
    rfc1945::send::{Http10SendError, http10_send},
    rfc9110::{
        headers::HTTP_TRANSFER_ENCODING,
        request::HttpRequest,
        response::HttpResponse,
        send::{HttpSendOptions, HttpSendOutput},
    },
    rfc9112::{chunk::Http11ChunksReadError, read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN, send::*},
    sse::frame::*,
};

/// The vocabulary token every client command runs with.
pub const IO: Io<Http> = Io::new();

/// How long a read of [`HttpClientStd`] waits for the server, by default:
/// 60 s, what the streams of pimalaya-stream waited before.
pub const HTTP_READ_TIMEOUT: Duration = Duration::from_secs(60);

/// The capacity the read buffers of [`HttpClientStd`] start with.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// The most a read buffer of [`HttpClientStd`] grows to: past the largest
/// head, so that a head too long fails in its coroutine with
/// `HeadersTooLarge` before the buffer is full. A body moves out as it is
/// read and never needs it.
const READ_BUFFER_LIMIT: usize = 16 * HTTP_DEFAULT_MAX_HEADERS_LEN;

/// The network vocabulary token the layer of [`HttpClientStd`] runs with.
const NET: Io<Net> = Io::new();

/// Errors returned by the client surfaces.
#[derive(Debug, Error)]
pub enum HttpClientError {
    /// An HTTP/1.0 exchange failed.
    #[error(transparent)]
    Http10Send(#[from] Http10SendError),
    /// An HTTP/1.1 exchange failed.
    #[error(transparent)]
    Http11Send(#[from] Http11SendError),
    /// An exchange of the [`Http`] vocabulary failed.
    #[error(transparent)]
    Send(#[from] HttpSendError),
    /// The streaming response did not use chunked transfer coding.
    #[error("HTTP streaming requires `Transfer-Encoding: chunked` (got status `{0}`)")]
    StreamingNotChunked(u16),
    /// The Server-Sent Events frame parser failed.
    #[error(transparent)]
    SseFrameParser(#[from] SseFrameParserError),
    /// The implementor's own transport failed.
    ///
    /// [`HttpClientStd`] answers its network failures to the coroutine,
    /// so they come back in its error; this variant is for failures
    /// outside any coroutine, such as a JNI upcall or a runtime-specific
    /// socket error.
    #[error(transparent)]
    Transport(Box<dyn core::error::Error + Send + Sync>),
}

/// Blocking HTTP request surface: implement [`run`] and inherit the
/// commands.
///
/// [`HttpClientStd`] implements it with an [`HttpLayer`] over
/// pimalaya-stream's `NetHost`; a caller whose transport is its own (a
/// platform HTTP stack, a JNI upcall bridge, an in-memory test double)
/// implements the same one method, answering [`HttpSend`] and the
/// streaming requests, and gets the rest.
///
/// [`run`] takes any future, as io-free pumps them: a coroutine of
/// another vocabulary, or a future that is no coroutine at all, compiles
/// and panics at its first resume. The commands below run over [`Http`],
/// as the coroutines of the API crates can.
///
/// A redirect comes back as its 3xx response: the caller decides whether
/// to follow it ([`HttpRedirect`]).
///
/// The trait is not dyn-compatible, because [`run`] is generic.
///
/// [`run`]: Self::run
/// [`HttpSend`]: crate::coroutine::HttpSend
/// [`HttpRedirect`]: crate::rfc9110::send::HttpRedirect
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
/// Everything [`HttpClient`] documents applies here, plus the `Send`
/// bounds. They are load-bearing rather than defensive: a plain `async
/// fn` in a trait cannot promise that the future it returns is `Send`,
/// so anything built from the default bodies would fail to compile
/// under `tokio::spawn`, which is the first thing a worker-spawning
/// consumer reaches for. Declaring the return type explicitly as `impl
/// Future<..> + Send`, with `Send` as a supertrait so `&mut Self`
/// carries through, keeps the defaults spawnable.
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
    /// It bounds the connect too, through a proxy or not, the TLS
    /// handshake and each write to a server not reading: each request sets
    /// it as the connect and write timeouts of the host
    /// ([`NetHost::set_connect_timeout`], [`NetHost::set_write_timeout`]),
    /// replacing those the host held. Only the name resolution waits for
    /// ever.
    pub read_timeout: Option<Duration>,
}

impl Default for HttpClientStd {
    /// A client whose host takes the default TLS and proxy.
    fn default() -> Self {
        Self::new(NetHost::default())
    }
}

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

impl HttpClientStd {
    /// Builds a client opening its connections on `host`, with the TLS
    /// and the proxy of the profile each request names.
    pub fn new(host: NetHost) -> Self {
        Self {
            host,
            buffers: ReadBuffers::new(READ_BUFFER_SIZE, READ_BUFFER_LIMIT),
            layer: HttpLayer::default(),
            read_timeout: Some(HTTP_READ_TIMEOUT),
        }
    }

    /// Default ALPN identifier for HTTPS connections: `http/1.1`
    /// ([RFC 7301] + IANA registry).
    ///
    /// [RFC 7301]: https://www.rfc-editor.org/rfc/rfc7301
    pub fn default_alpn() -> Vec<String> {
        vec![String::from("http/1.1")]
    }

    /// The layer answering the requests: its ALPN protocols and head
    /// limit are the client's.
    pub fn layer(&mut self) -> &mut HttpLayer {
        &mut self.layer
    }

    /// Sends one request as HTTP/1.0 on a connection of its own, closed
    /// once the response is read, and receives its response.
    ///
    /// A redirect comes back as its 3xx response.
    pub fn send_http10(&mut self, request: HttpRequest) -> Result<HttpResponse, HttpClientError> {
        let alpn = vec![String::from("http/1.0")];

        let exchange = pin!(async move {
            let endpoint = http_endpoint(&request.url, alpn)?;
            let handle = NET.connect(endpoint, NetProfile::default()).await;
            let handle = handle.map_err(HttpSendError::Connect)?;
            let opts = HttpSendOptions::default();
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

        let mut pump = Pump::<Http, _, _>::new(coroutine, ReadBuffer::new(1, 1));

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
/// by `host`, a read asking no deadline waiting `read_timeout`, and every
/// connect, handshake and write waiting it at most as the host's connect
/// and write timeouts.
fn net<O>(
    host: &mut NetHost,
    buffers: &mut ReadBuffers,
    read_timeout: Option<Duration>,
    coroutine: Pin<&mut dyn Future<Output = O>>,
) -> O {
    host.set_connect_timeout(read_timeout);
    host.set_write_timeout(read_timeout);

    let mut pump = Pump::<Net, _, _>::new(coroutine, buffers);

    loop {
        match pump.resume() {
            PumpState::Yielded {
                request: NetYield::Read((handle, timeout)),
                answer,
            } => {
                let ask = NetYield::Read((handle, timeout.or(read_timeout)));
                host.answer(ask, answer);
            }
            PumpState::Yielded { request, answer } => host.answer(request, answer),
            PumpState::Complete(output) => break output,
        }
    }
}

/// Long-lived HTTP/1.1 Server-Sent Events stream; each
/// [`SseStream::next_frame`] / [`Iterator::next`] blocks until the next
/// event arrives or the connection closes.
pub struct SseStream {
    client: HttpClientStd,
    stream: HttpStream,
    response: HttpResponse,
    parser: SseFrameParser,
    done: bool,
}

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
