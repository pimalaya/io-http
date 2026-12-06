//! I/O-free coroutine sending an HTTP/1.0 request and receiving its response
//! ([RFC 1945]).
//!
//! Same shape as [`crate::rfc9112::send::http11_send`] but with the HTTP/1.0
//! wire format: no chunked transfer coding, connections close by default unless
//! the server returns `Connection: keep-alive`.
//!
//! | Strategy     | Trigger                                 |
//! |--------------|-----------------------------------------|
//! | No body      | HEAD request, or status 1xx, 204 or 304 |
//! | Fixed-length | `Content-Length: <n>`                   |
//! | Read-to-EOF  | Header absent                           |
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
//!     rfc1945::send::http10_send,
//!     rfc9110::{request::HttpRequest, send::HttpSendOptions},
//! };
//! use url::Url;
//!
//! let url = Url::parse("http://example.com/").unwrap();
//! let host = url.host_str().unwrap().to_owned();
//! let request = HttpRequest::get(url).header("Host", host);
//! let mut stream = TcpStream::connect("example.com:80").unwrap();
//!
//! let opts = HttpSendOptions::default();
//! let send = pin!(http10_send(Io::<Net>::new(), Handle(0), &request, opts));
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
//! [RFC 1945]: https://www.rfc-editor.org/rfc/rfc1945

use core::{error::Error, fmt};

use alloc::string::String;

use httparse::Error as HttparseError;
use io_free::{
    io::Io,
    net::{Handle, NetError, NetRead, NetWrite},
    vocab::Yields,
};
use log::{debug, trace};

use crate::{
    rfc9110::{
        request::{HttpRequest, HttpRequestError},
        send::{HttpSendOptions, HttpSendOutput},
    },
    rfc9112::{
        body::{HttpBodyError, HttpBodyFraming, HttpBodyRead},
        read_headers::{Http11HeadersReadError, http11_headers_read},
    },
};

/// Failure causes during the HTTP/1.0 send flow.
#[derive(Debug)]
pub enum Http10SendError {
    /// The stream reached EOF before the response was complete.
    Eof,
    /// The response head could not be parsed.
    ParseResponseHeaders(HttparseError),
    /// A content length value is not a valid integer, or two differ.
    InvalidContentLength(String),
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

impl fmt::Display for Http10SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Eof => f.write_str("HTTP/1.0 send failed: reached unexpected EOF"),
            Self::ParseResponseHeaders(err) => {
                write!(f, "HTTP/1.0 send failed: parse response headers: {err}")
            }
            Self::InvalidContentLength(value) => {
                write!(f, "HTTP/1.0 send failed: invalid content length `{value}`")
            }
            Self::HeadersTooLarge(n) => {
                write!(f, "HTTP/1.0 send failed: response head exceeds {n} bytes")
            }
            Self::BodyTooLarge(n) => {
                write!(f, "HTTP/1.0 send failed: response body exceeds {n} bytes")
            }
            Self::TooManyInterimResponses(n) => {
                write!(f, "HTTP/1.0 send failed: more than {n} interim responses")
            }
            Self::InvalidRequest(_) | Self::Net(_) => f.write_str("HTTP/1.0 send failed"),
        }
    }
}

impl Error for Http10SendError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::InvalidRequest(err) => Some(err),
            Self::Net(err) => Some(err),
            _ => None,
        }
    }
}

impl From<HttpRequestError> for Http10SendError {
    fn from(err: HttpRequestError) -> Self {
        Self::InvalidRequest(err)
    }
}

impl From<Http11HeadersReadError> for Http10SendError {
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

/// Sends `request` as an HTTP/1.0 message on `handle` and receives its
/// response, bounded by `opts`.
///
/// A request that cannot be serialised fails with
/// [`Http10SendError::InvalidRequest`] before anything is written.
pub async fn http10_send<V>(
    io: Io<V>,
    handle: Handle,
    request: &HttpRequest,
    opts: HttpSendOptions,
) -> Result<HttpSendOutput, Http10SendError>
where
    V: Yields<NetRead> + Yields<NetWrite>,
{
    debug!("prepare request to send");
    trace!("{request:?}");

    let head = request.to_http_10_head()?;
    let written = io.write(handle, &[&head, &request.body]).await;
    written.map_err(Http10SendError::Net)?;

    let out = http11_headers_read(io, handle, opts.max_headers_len).await?;
    let mut response = out.response;
    let status = *response.status;

    let no_body = response.status.is_informational()
        || status == 204
        || status == 304
        || request.method == "HEAD";

    let framing = match response.content_length() {
        _ if no_body => HttpBodyFraming::Length(0),
        Ok(Some(len)) => HttpBodyFraming::Length(len),
        Ok(None) => HttpBodyFraming::Close,
        Err(len) => return Err(Http10SendError::InvalidContentLength(len)),
    };

    let body = match HttpBodyRead::new(framing, opts) {
        Ok(mut body) => body.read_to_end(io, handle).await,
        Err(err) => Err(err),
    };

    response.body = match body {
        Ok(body) => body,
        Err(HttpBodyError::Eof) => return Err(Http10SendError::Eof),
        Err(HttpBodyError::TooLarge) => {
            return Err(Http10SendError::BodyTooLarge(opts.max_body_len));
        }
        Err(HttpBodyError::Net(err)) => return Err(Http10SendError::Net(err)),
        Err(HttpBodyError::Chunks(_)) => unreachable!("an HTTP/1.0 body is never chunked"),
    };

    Ok(HttpSendOutput {
        keep_alive: out.keep_alive && framing != HttpBodyFraming::Close,
        response,
    })
}

#[cfg(test)]
mod tests {
    use io_free::net::Net;

    use crate::{
        rfc1945::send::*,
        script::{HANDLE, Run, exchange},
    };

    fn send(reads: &[&[u8]]) -> Run<Result<HttpSendOutput, Http10SendError>> {
        let request = HttpRequest::get("http://example.com".try_into().unwrap());
        let opts = HttpSendOptions::default();
        exchange(http10_send(Io::<Net>::new(), HANDLE, &request, opts), reads)
    }

    #[test]
    fn body_length_completes() {
        let run = send(&[b"HTTP/1.0 200 OK\r\nContent-Length: 5\r\n\r\nhello"]);
        assert_eq!(run.written, b"GET / HTTP/1.0\r\ncontent-length: 0\r\n\r\n");

        let out = run.output.unwrap();
        assert_eq!(out.response.version, "HTTP/1.0");
        assert_eq!(*out.response.status, 200);
        assert_eq!(out.response.body, b"hello");
        assert!(!out.keep_alive);
    }

    #[test]
    fn body_eof_completes() {
        let out = send(&[b"HTTP/1.0 200 OK\r\n\r\nhello ", b"world"])
            .output
            .unwrap();
        assert_eq!(out.response.body, b"hello world");
        assert!(!out.keep_alive);
    }

    #[test]
    fn keep_alive_when_server_says_so() {
        let reply = b"HTTP/1.0 200 OK\r\nConnection: keep-alive\r\nContent-Length: 0\r\n\r\n";
        assert!(send(&[reply]).output.unwrap().keep_alive);
    }

    #[test]
    fn invalid_content_length_errors() {
        let reply = b"HTTP/1.0 200 OK\r\nContent-Length: notanumber\r\n\r\n";
        let err = send(&[reply]).output.unwrap_err();
        let Http10SendError::InvalidContentLength(s) = err else {
            panic!("expected InvalidContentLength, got {err:?}");
        };
        assert_eq!(s, "notanumber");
    }
}
