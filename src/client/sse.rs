//! # Server-sent event stream
//!
//! [`SseStream`], an event stream opened through an [`HttpLayer`]: a value
//! the application keeps between commands, each read running one coroutine
//! of the layer that opened it.

use io_free::io::Io;
use io_net::NetIo;

use crate::{
    client::error::HttpClientError,
    coroutine::{HttpSendError, HttpSendParams, HttpStream},
    layer::HttpLayer,
    rfc9110::{headers::HTTP_TRANSFER_ENCODING, request::HttpRequest, response::HttpResponse},
    rfc9112::{chunk::Http11ChunksReadError, send::Http11SendError},
    sse::frame::{SseFrame, SseFrameParser},
};

/// An HTTP/1.1 server-sent event stream, its body read event by event on
/// the connection the layer lent it.
///
/// Read it, or close it, through the layer that opened it: until it ends,
/// its connection stays out of the layer's pool.
#[derive(Debug)]
pub struct SseStream {
    stream: HttpStream,
    response: HttpResponse,
    parser: SseFrameParser,
    done: bool,
}

impl SseStream {
    /// Sends `request` through `layer` and opens the stream of its
    /// response, the body unbounded.
    ///
    /// Fails with [`HttpClientError::StreamingNotChunked`] when the
    /// response's `Transfer-Encoding` is not `chunked` alone: the layer
    /// streams a body of another coding (`gzip, chunked`) still coded,
    /// which the event parser cannot read. The stream is then closed.
    pub async fn open<V: NetIo>(
        io: Io<V>,
        layer: &mut HttpLayer,
        request: HttpRequest,
    ) -> Result<Self, HttpClientError> {
        let params = HttpSendParams {
            max_body_len: usize::MAX,
            ..HttpSendParams::new(request)
        };

        let head = layer.stream_open(io, params).await?;

        let chunked = head
            .response
            .header(HTTP_TRANSFER_ENCODING)
            .is_some_and(|enc| enc.eq_ignore_ascii_case("chunked"));

        if !chunked {
            let _ = layer.stream_close(io, head.stream).await;
            return Err(HttpClientError::StreamingNotChunked(*head.response.status));
        }

        Ok(Self {
            stream: head.stream,
            response: head.response,
            parser: SseFrameParser::default(),
            done: false,
        })
    }

    /// The response head, its body the stream itself.
    pub fn response(&self) -> &HttpResponse {
        &self.response
    }

    /// Whether the server allows the connection to be reused once the
    /// stream ended.
    pub fn keep_alive(&self) -> bool {
        self.response.keep_alive()
    }

    /// The last event id seen, to send as `Last-Event-ID` on reconnect.
    pub fn last_event_id(&self) -> Option<&str> {
        self.parser.last_event_id()
    }

    /// Reads the body through `layer` until the next event.
    ///
    /// Gives `None`, then always, once the body ended or the connection
    /// closed, or after an error. A line or an event over the
    /// [`SseFrameParser`] default limits ends the stream with the error.
    pub async fn read<V: NetIo>(
        &mut self,
        io: Io<V>,
        layer: &mut HttpLayer,
    ) -> Result<Option<SseFrame>, HttpClientError> {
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

            match layer.stream_read(io, self.stream).await {
                Ok(Some(piece)) => self.parser.feed(&piece),
                Ok(None) => {
                    self.done = true;
                    return Ok(None);
                }
                Err(err) => {
                    self.done = true;

                    return match err {
                        HttpSendError::Send(
                            Http11SendError::Eof
                            | Http11SendError::ReadChunks(Http11ChunksReadError::Eof),
                        ) => Ok(None),
                        err => Err(err.into()),
                    };
                }
            }
        }
    }

    /// Ends the stream through `layer`: its connection is closed unless the
    /// body was read whole.
    pub async fn close<V: NetIo>(
        self,
        io: Io<V>,
        layer: &mut HttpLayer,
    ) -> Result<(), HttpSendError> {
        if self.done {
            return Ok(());
        }

        layer.stream_close(io, self.stream).await
    }
}
