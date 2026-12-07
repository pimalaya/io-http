//! # HTTP std client
//!
//! [`HttpClientStd`], the blocking implementation of [`HttpClient`]: an
//! [`HttpLayer`] answering the coroutines over pimalaya-stream's
//! [`NetHost`], and [`SseStream`], the event stream it opens.

use core::{
    fmt,
    future::Future,
    pin::{Pin, pin},
    time::Duration,
};

use alloc::{string::String, vec, vec::Vec};

use io_free::{
    buffer::{ReadBufferNone, ReadBuffers},
    io::Io,
    net::Net,
    pump::{Pump, PumpState},
};
use pimalaya_stream::net::NetHost;

use crate::{
    client::{HttpClient, IO, error::HttpClientError},
    coroutine::{
        Http, HttpSendError, HttpSendParams, HttpStream, http_stream_close, http_stream_open,
        http_stream_read,
    },
    layer::{HttpLayer, http_endpoint},
    rfc1945::send::http10_send,
    rfc9110::{
        headers::HTTP_TRANSFER_ENCODING,
        request::HttpRequest,
        response::HttpResponse,
        send::{HttpSendOptions, HttpSendOutput},
    },
    rfc9112::{
        chunk::Http11ChunksReadError, read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN,
        send::Http11SendError,
    },
    sse::frame::{SseFrame, SseFrameParser},
};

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

impl Default for HttpClientStd {
    /// A client whose host takes the default TLS and proxy.
    fn default() -> Self {
        Self::new(NetHost::default())
    }
}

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

/// Runs a coroutine over the network requests to completion, each answered
/// by `host`, `read_timeout` set as the host's read, connect and write
/// timeouts.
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
