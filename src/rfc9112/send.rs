//! I/O-free coroutine sending an HTTP/1.1 request and receiving its
//! response ([RFC 9112]).
//!
//! Serialises the request, reads the head through
//! [`http11_headers_read`] and selects a body-reading strategy from the
//! response headers:
//!
//! | Strategy     | Trigger                                   |
//! |--------------|-------------------------------------------|
//! | No body      | HEAD request, or status 1xx, 204 or 304   |
//! | Chunked      | `chunked` as the final transfer coding    |
//! | Fixed-length | `Content-Length: <n>`                     |
//! | Read-to-EOF  | Neither header present                    |
//!
//! Interim 1xx responses are skipped. A lone `identity` transfer coding
//! is ignored, any other final transfer coding fails the exchange, and
//! codings before `chunked` stay applied to the body. A 3xx response is
//! returned as any other; [`HttpRedirect`] tells where it points.
//!
//! The response is framed in the host's read buffer: its body moves out
//! as it is read, and the bytes past it stay there.
//!
//! [`HttpRedirect`]: crate::rfc9110::send::HttpRedirect
//! [`http11_headers_read`]: crate::rfc9112::read_headers::http11_headers_read
//!
//! # Example
//!
//! ```rust,no_run
//! use std::{
//!     io::{Read, Write},
//!     net::TcpStream,
//!     pin::pin,
//! };
//!
//! use io_free::{
//!     buffer::ReadBuffer,
//!     io::Io,
//!     net::{Handle, Net, NetOutput, NetYield},
//!     pump::{Pump, PumpState},
//! };
//! use io_http::{
//!     rfc9110::{request::HttpRequest, send::HttpSendOptions},
//!     rfc9112::send::http11_send,
//! };
//! use url::Url;
//!
//! let url = Url::parse("http://example.com/").unwrap();
//! let request = HttpRequest::get(url).header("Connection", "close");
//! let mut stream = TcpStream::connect("example.com:80").unwrap();
//!
//! let opts = HttpSendOptions::default();
//! let send = pin!(http11_send(Io::<Net>::new(), Handle(0), &request, opts));
//! let buffer = ReadBuffer::new(4096, 1024 * 1024);
//! let mut pump = Pump::<Net, _, _>::new(send, buffer);
//!
//! let output = loop {
//!     match pump.resume() {
//!         PumpState::Yielded {
//!             request,
//!             mut answer,
//!         } => match request {
//!             NetYield::Write((_, bytes)) => {
//!                 stream.write_all(&bytes).unwrap();
//!                 answer.reply(NetOutput::Write(Ok(())));
//!             }
//!             NetYield::Read((handle, _)) => {
//!                 let n = stream.read(answer.spare(handle).unwrap()).unwrap();
//!                 answer.filled(handle, n);
//!             }
//!             _ => unreachable!("an exchange only reads and writes"),
//!         },
//!         PumpState::Complete(output) => break output,
//!     }
//! };
//!
//! println!("{}", *output.unwrap().response.status);
//! ```
//!
//! [RFC 9112]: https://www.rfc-editor.org/rfc/rfc9112

use core::{error::Error, fmt};

use alloc::{borrow::ToOwned, string::String};

use httparse::Error as HttparseError;
use io_free::{
    io::Io,
    net::{Handle, NetError, NetRead, NetWrite},
    vocab::Yields,
};
use log::{debug, trace};

use crate::{
    rfc1945::version::HTTP_10,
    rfc9110::{
        headers::HTTP_TRANSFER_ENCODING,
        request::{HttpRequest, HttpRequestError},
        response::HttpResponse,
        send::{HttpSendOptions, HttpSendOutput},
    },
    rfc9112::{
        body::{HttpBodyError, HttpBodyFraming, HttpBodyRead},
        chunk::Http11ChunksReadError,
        read_headers::{Http11HeadersReadError, http11_headers_read_seen},
    },
};

/// Failure causes during the HTTP/1.1 send flow.
#[derive(Debug)]
pub enum Http11SendError {
    /// The stream reached EOF before the response was complete.
    Eof,
    /// The response head could not be parsed.
    ParseResponseHeaders(HttparseError),
    /// A content length value is not a valid integer, or two differ.
    InvalidContentLength(String),
    /// The final transfer coding is not `chunked`.
    UnsupportedTransferCoding(String),
    /// The chunked-body decoder failed.
    ReadChunks(Http11ChunksReadError),
    /// The response head exceeds [`HttpSendOptions::max_headers_len`].
    HeadersTooLarge(usize),
    /// The response body exceeds [`HttpSendOptions::max_body_len`].
    BodyTooLarge(usize),
    /// The server sent too many interim responses.
    TooManyInterimResponses(usize),
    /// The request cannot be serialised, nothing was written.
    InvalidRequest(HttpRequestError),
    /// The host failed a read or a write: the stream stands somewhere
    /// inside the exchange, to be closed.
    Net(NetError),
}

impl fmt::Display for Http11SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Eof => f.write_str("HTTP/1.1 send failed: reached unexpected EOF"),
            Self::ParseResponseHeaders(err) => {
                write!(f, "HTTP/1.1 send failed: parse response headers: {err}")
            }
            Self::InvalidContentLength(value) => {
                write!(f, "HTTP/1.1 send failed: invalid content length `{value}`")
            }
            Self::UnsupportedTransferCoding(coding) => {
                write!(
                    f,
                    "HTTP/1.1 send failed: unsupported transfer coding `{coding}`"
                )
            }
            Self::HeadersTooLarge(n) => {
                write!(f, "HTTP/1.1 send failed: response head exceeds {n} bytes")
            }
            Self::BodyTooLarge(n) => {
                write!(f, "HTTP/1.1 send failed: response body exceeds {n} bytes")
            }
            Self::TooManyInterimResponses(n) => {
                write!(f, "HTTP/1.1 send failed: more than {n} interim responses")
            }
            Self::ReadChunks(_) | Self::InvalidRequest(_) | Self::Net(_) => {
                f.write_str("HTTP/1.1 send failed")
            }
        }
    }
}

impl Error for Http11SendError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::ReadChunks(err) => Some(err),
            Self::InvalidRequest(err) => Some(err),
            Self::Net(err) => Some(err),
            _ => None,
        }
    }
}

impl From<Http11ChunksReadError> for Http11SendError {
    fn from(err: Http11ChunksReadError) -> Self {
        Self::ReadChunks(err)
    }
}

impl From<HttpRequestError> for Http11SendError {
    fn from(err: HttpRequestError) -> Self {
        Self::InvalidRequest(err)
    }
}

impl From<Http11HeadersReadError> for Http11SendError {
    fn from(err: Http11HeadersReadError) -> Self {
        match err {
            Http11HeadersReadError::Eof => Self::Eof,
            Http11HeadersReadError::ParseResponseHeaders(e) => Self::ParseResponseHeaders(e),
            Http11HeadersReadError::TooLarge(limit) => Self::HeadersTooLarge(limit),
            Http11HeadersReadError::TooManyInterimResponses(limit) => {
                Self::TooManyInterimResponses(limit)
            }
            Http11HeadersReadError::Net(err) => Self::Net(err),
        }
    }
}

impl Http11SendError {
    /// The error of a body read bounded by `opts`.
    pub(crate) fn body(err: HttpBodyError, opts: HttpSendOptions) -> Self {
        match err {
            HttpBodyError::Eof => Self::Eof,
            HttpBodyError::TooLarge => Self::BodyTooLarge(opts.max_body_len),
            HttpBodyError::Chunks(err) => Self::ReadChunks(err),
            HttpBodyError::Net(err) => Self::Net(err),
        }
    }
}

/// Sends `request` as an HTTP/1.1 message on `handle` and receives its
/// response, bounded by `opts`.
///
/// A request that cannot be serialised fails with
/// [`Http11SendError::InvalidRequest`] before anything is written.
pub async fn http11_send<V>(
    io: Io<V>,
    handle: Handle,
    request: &HttpRequest,
    opts: HttpSendOptions,
) -> Result<HttpSendOutput, Http11SendError>
where
    V: Yields<NetRead> + Yields<NetWrite>,
{
    let head = http11_send_head(io, handle, request, opts, &mut false).await;
    let (mut response, keep_alive, mut body) = head?;

    response.body = match body.read_to_end(io, handle).await {
        Ok(body) => body,
        Err(err) => return Err(Http11SendError::body(err, opts)),
    };

    Ok(HttpSendOutput {
        response,
        keep_alive,
    })
}

/// Sends `request` and receives the head of its response; gives it, with
/// whether the connection can be reused once the body is read, and the
/// reader of that body. `seen` turns true once a byte of the response
/// came.
pub(crate) async fn http11_send_head<V>(
    io: Io<V>,
    handle: Handle,
    request: &HttpRequest,
    opts: HttpSendOptions,
    seen: &mut bool,
) -> Result<(HttpResponse, bool, HttpBodyRead), Http11SendError>
where
    V: Yields<NetRead> + Yields<NetWrite>,
{
    debug!("prepare request to send");
    trace!("{request:?}");

    let head = request.to_http_11_head()?;
    let written = io.write(handle, &[&head, &request.body]).await;
    written.map_err(Http11SendError::Net)?;

    let out = http11_headers_read_seen(io, handle, opts.max_headers_len, seen).await?;
    let framing = http11_body_framing(&out.response, request.method == "HEAD")?;
    let keep_alive = out.keep_alive && framing != HttpBodyFraming::Close;

    match HttpBodyRead::new(framing, opts) {
        Ok(body) => Ok((out.response, keep_alive, body)),
        Err(err) => Err(Http11SendError::body(err, opts)),
    }
}

/// How the body of `response` ends ([RFC 9112 §6.3]).
///
/// [RFC 9112 §6.3]: https://www.rfc-editor.org/rfc/rfc9112#section-6.3
fn http11_body_framing(
    response: &HttpResponse,
    is_head: bool,
) -> Result<HttpBodyFraming, Http11SendError> {
    let status = *response.status;
    let no_body = response.status.is_informational() || status == 204 || status == 304 || is_head;

    if no_body {
        return Ok(HttpBodyFraming::Length(0));
    }

    if response.version != HTTP_10 {
        let mut codings = response
            .header_list(HTTP_TRANSFER_ENCODING)
            .filter(|coding| !coding.is_empty());

        let first = codings.next();
        let more = codings.last();

        let coding = match (first, more) {
            (Some(only), None) if only.eq_ignore_ascii_case("identity") => None,
            (first, more) => more.or(first),
        };

        match coding {
            None => {}
            Some(coding) if coding.eq_ignore_ascii_case("chunked") => {
                return Ok(HttpBodyFraming::Chunked);
            }
            Some(coding) => {
                let coding = coding.to_owned();
                return Err(Http11SendError::UnsupportedTransferCoding(coding));
            }
        }
    }

    match response.content_length() {
        Ok(Some(len)) => Ok(HttpBodyFraming::Length(len)),
        Ok(None) => Ok(HttpBodyFraming::Close),
        Err(len) => Err(Http11SendError::InvalidContentLength(len)),
    }
}

#[cfg(test)]
mod tests {
    use io_free::net::Net;

    use crate::{
        rfc9110::send::HttpRedirect,
        rfc9112::send::*,
        script::{HANDLE, Run, exchange},
    };

    type Sent = Run<Result<HttpSendOutput, Http11SendError>>;

    fn send(url: &str, reads: &[&[u8]]) -> Sent {
        let request = HttpRequest::get(url.try_into().unwrap());
        let opts = HttpSendOptions::default();
        exchange(http11_send(Io::<Net>::new(), HANDLE, &request, opts), reads)
    }

    #[test]
    fn body_chunks_completes() {
        let reply = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        let run = send("https://example.com", &[reply]);
        assert_eq!(
            run.written,
            b"GET / HTTP/1.1\r\nhost: example.com\r\ncontent-length: 0\r\n\r\n"
        );

        let out = run.output.unwrap();
        assert_eq!(out.response.version, "HTTP/1.1");
        assert_eq!(*out.response.status, 200);
        assert_eq!(out.response.body, b"hello world");
        assert!(run.unread.is_empty());
        assert!(out.keep_alive);
    }

    #[test]
    fn body_length_completes() {
        let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";
        let out = send("https://example.com", &[reply]).output.unwrap();
        assert_eq!(*out.response.status, 200);
        assert_eq!(out.response.body, b"hello");
        assert!(out.keep_alive);
    }

    #[test]
    fn body_eof_completes() {
        let reads: [&[u8]; 2] = [b"HTTP/1.1 200 OK\r\n\r\nhello ", b"world"];
        let out = send("https://example.com", &reads).output.unwrap();
        assert_eq!(out.response.body, b"hello world");
    }

    #[test]
    fn invalid_content_length_errors() {
        let reply = b"HTTP/1.1 200 OK\r\nContent-Length: notanumber\r\n\r\n";
        let err = send("https://example.com", &[reply]).output.unwrap_err();
        let Http11SendError::InvalidContentLength(s) = err else {
            panic!("expected InvalidContentLength, got {err:?}");
        };
        assert_eq!(s, "notanumber");
    }

    #[test]
    fn redirect_yields_wants_redirect() {
        let url = "http://example.com/old";
        let reply =
            b"HTTP/1.1 301 Moved Permanently\r\nLocation: /new\r\nContent-Length: 0\r\n\r\n";
        let out = send(url, &[reply]).output.unwrap();
        let redirect = HttpRedirect::from_response(&url.try_into().unwrap(), &out.response);
        let redirect = redirect.expect("a redirect");

        assert_eq!(redirect.url.path(), "/new");
        assert!(redirect.same_origin);
        assert!(out.keep_alive);
    }

    #[test]
    fn body_comes_out_of_the_buffer_and_the_next_response_stays() {
        let reply =
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nokHTTP/1.1 204 No Content\r\n\r\n";
        let run = send("http://example.com", &[reply]);
        assert_eq!(run.output.unwrap().response.body, b"ok");
        assert_eq!(run.unread, b"HTTP/1.1 204 No Content\r\n\r\n".to_vec());
    }
}
