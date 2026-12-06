//! I/O-free coroutine reading and parsing an HTTP/1.X response head
//! ([RFC 9112 §6]). Composed by `http10_send`, `http11_send` and the
//! layer's streams.
//!
//! The head is framed in the host's read buffer and consumed from it; the
//! bytes past it stay there for the body.
//!
//! [RFC 9112 §6]: https://www.rfc-editor.org/rfc/rfc9112#section-6

use core::{error::Error, fmt};

use alloc::{vec, vec::Vec};

use httparse::{EMPTY_HEADER, Error as HttparseError, Response, Status};
use io_free::{
    io::Io,
    net::{Handle, NetError, NetRead, ReadView},
    vocab::Yields,
};
use log::{debug, trace};

use crate::{
    rfc1945::version::HTTP_10,
    rfc9110::{
        chars::{CR, LF},
        response::{HttpResponse, HttpResponseBuilder},
        status::HttpStatusCode,
    },
    rfc9112::version::HTTP_11,
};

/// Failure causes during the HTTP/1.X read-headers flow.
#[derive(Debug)]
pub enum Http11HeadersReadError {
    /// The stream reached EOF before the head was complete.
    Eof,
    /// The response head could not be parsed.
    ParseResponseHeaders(HttparseError),
    /// The response head exceeds the limit given to
    /// [`http11_headers_read`].
    TooLarge(usize),
    /// The server sent over [`HTTP11_MAX_INTERIM_RESPONSES`] interim
    /// responses.
    TooManyInterimResponses(usize),
    /// The host failed the read.
    Net(NetError),
}

impl fmt::Display for Http11HeadersReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Eof => f.write_str(
                "HTTP/1.X read headers failed: reached unexpected EOF before headers were complete",
            ),
            Self::ParseResponseHeaders(err) => {
                write!(
                    f,
                    "HTTP/1.X read headers failed: parse response headers: {err}"
                )
            }
            Self::TooLarge(n) => {
                write!(
                    f,
                    "HTTP/1.X read headers failed: response head exceeds {n} bytes"
                )
            }
            Self::TooManyInterimResponses(n) => {
                write!(
                    f,
                    "HTTP/1.X read headers failed: more than {n} interim responses"
                )
            }
            Self::Net(_) => f.write_str("HTTP/1.X read headers failed"),
        }
    }
}

impl Error for Http11HeadersReadError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Net(err) => Some(err),
            _ => None,
        }
    }
}

/// Terminal output of [`http11_headers_read`]; the response body is
/// empty at this stage.
#[derive(Debug)]
pub struct Http11HeadersReadOutput {
    /// The parsed response, head only.
    pub response: HttpResponse,
    /// Whether the server signalled the connection can be reused.
    pub keep_alive: bool,
}

/// Default maximum size in bytes of a response head: 64 KiB.
pub const HTTP_DEFAULT_MAX_HEADERS_LEN: usize = 64 * 1024;

/// Maximum number of interim 1xx responses skipped before the final
/// one: 8.
pub const HTTP11_MAX_INTERIM_RESPONSES: usize = 8;

/// Reads and parses an HTTP/1.X response head on `handle`, consuming it
/// from the host's read buffer. Interim 1xx responses are skipped, except
/// 101.
///
/// `max_len` bounds the head, status line and terminating empty line
/// included: a peer exceeding it fails the read with
/// [`Http11HeadersReadError::TooLarge`] instead of growing the buffer
/// without bound. It is the only limit on the number of headers. The
/// host's read buffer must take `max_len` bytes and one more, or the
/// read fails with [`NetError::BufferFull`] first.
pub async fn http11_headers_read<V: Yields<NetRead>>(
    io: Io<V>,
    handle: Handle,
    max_len: usize,
) -> Result<Http11HeadersReadOutput, Http11HeadersReadError> {
    http11_headers_read_seen(io, handle, max_len, &mut false).await
}

/// Reads a response head as [`http11_headers_read`] does, `seen` turning
/// true once a byte of it came.
pub(crate) async fn http11_headers_read_seen<V: Yields<NetRead>>(
    io: Io<V>,
    handle: Handle,
    max_len: usize,
    seen: &mut bool,
) -> Result<Http11HeadersReadOutput, Http11HeadersReadError> {
    let mut scan = HeadScan {
        max_len,
        headers_cap: 64,
        interim: 0,
        scanned: 0,
        started: false,
        parsed_len: 0,
    };

    let read = io.read_until(handle, |view| {
        *seen |= !view.data().is_empty();
        scan.step(view)
    });

    match read.await {
        Ok(head) => head,
        Err(err) => Err(Http11HeadersReadError::Net(err)),
    }
}

/// Where the scan of a head stands across reads.
struct HeadScan {
    max_len: usize,
    /// How many headers the next parse has room for.
    headers_cap: usize,
    /// How many interim responses were skipped.
    interim: usize,
    /// How many unread bytes were searched for the end of the head.
    scanned: usize,
    /// Whether the head started, past the empty lines that may lead it.
    started: bool,
    /// How many bytes the last parse was given.
    parsed_len: usize,
}

impl HeadScan {
    /// Looks for a whole head in `view`, consuming it once parsed; `None`
    /// to read more.
    fn step(
        &mut self,
        mut view: ReadView<'_>,
    ) -> Option<Result<Http11HeadersReadOutput, Http11HeadersReadError>> {
        loop {
            let eof = view.eof();
            let data = view.data();
            let window = &data[..data.len().min(self.max_len)];
            let mut ended = false;

            for (i, &b) in window.iter().enumerate().skip(self.scanned) {
                if b != CR && b != LF {
                    self.started = true;
                } else if b == LF && self.started {
                    let line = &window[..i];
                    ended |= line.ends_with(b"\n") || line.ends_with(b"\n\r");
                }
            }

            self.scanned = window.len();

            let cut = eof || data.len() > self.max_len;
            let doubled = window.len() >= self.parsed_len.saturating_mul(2);

            if !ended && !cut && !doubled {
                trace!("received incomplete headers");
                return None;
            }

            self.parsed_len = window.len();

            let mut headers = vec![EMPTY_HEADER; self.headers_cap];
            let mut parsed = Response::new(&mut headers);

            let header_end = match parsed.parse(window) {
                Ok(Status::Complete(n)) => n,
                Ok(Status::Partial) if data.len() > self.max_len => {
                    return Some(Err(Http11HeadersReadError::TooLarge(self.max_len)));
                }
                Ok(Status::Partial) if eof => return Some(Err(Http11HeadersReadError::Eof)),
                Ok(Status::Partial) => {
                    trace!("received incomplete headers");
                    return None;
                }
                Err(HttparseError::TooManyHeaders) => {
                    self.headers_cap *= 2;
                    self.parsed_len = 0;
                    continue;
                }
                Err(err) => {
                    return Some(Err(Http11HeadersReadError::ParseResponseHeaders(err)));
                }
            };

            let status = parsed.code.map(HttpStatusCode);

            if status.is_some_and(|status| status.is_informational() && *status != 101) {
                if self.interim == HTTP11_MAX_INTERIM_RESPONSES {
                    let limit = HTTP11_MAX_INTERIM_RESPONSES;
                    return Some(Err(Http11HeadersReadError::TooManyInterimResponses(limit)));
                }

                debug!("skip interim response");
                self.interim += 1;
                view.consume(header_end);
                self.scanned = 0;
                self.started = false;
                self.parsed_len = 0;
                continue;
            }

            let mut builder = HttpResponseBuilder::default();
            let is_http10 = matches!(parsed.version, Some(0));
            builder.version = if is_http10 { HTTP_10 } else { HTTP_11 }.into();
            builder.status = status;
            for header in parsed.headers.iter() {
                builder.header(header.name, header.value);
            }

            let response = builder.build(Vec::new());
            view.consume(header_end);

            debug!("received complete headers");
            trace!("{response:?}");

            let keep_alive = response.keep_alive();
            return Some(Ok(Http11HeadersReadOutput {
                response,
                keep_alive,
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        rfc9112::read_headers::*,
        script::{HANDLE, Step, exchange, script},
    };

    type Read = (
        Result<Http11HeadersReadOutput, Http11HeadersReadError>,
        Vec<u8>,
    );

    fn read(reads: &[&[u8]], max_len: usize) -> Read {
        let io = Io::<io_free::net::Net>::new();
        let run = exchange(http11_headers_read(io, HANDLE, max_len), reads);
        (run.output, run.unread)
    }

    #[test]
    fn parses_complete_head() {
        let reply = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nbody";
        let (out, unread) = read(&[reply], HTTP_DEFAULT_MAX_HEADERS_LEN);
        let out = out.unwrap();
        assert_eq!(*out.response.status, 200);
        assert_eq!(out.response.version, "HTTP/1.1");
        assert_eq!(out.response.header("content-type"), Some("text/plain"));
        assert_eq!(unread, b"body");
    }

    #[test]
    fn incomplete_head_wants_read() {
        let io = Io::<io_free::net::Net>::new();
        let steps = [Step::Read(b"HTTP/1.1 200 OK\r\n"), Step::Read(b"\r\n")];
        let run = script(http11_headers_read(io, HANDLE, 64), &steps);
        assert_eq!(*run.output.unwrap().response.status, 200);
    }

    #[test]
    fn eof_returns_eof_error() {
        let (out, _) = read(&[b""], HTTP_DEFAULT_MAX_HEADERS_LEN);
        assert!(matches!(out, Err(Http11HeadersReadError::Eof)));
    }

    #[test]
    fn http10_keep_alive_defaults_false() {
        let (out, _) = read(&[b"HTTP/1.0 200 OK\r\n\r\n"], HTTP_DEFAULT_MAX_HEADERS_LEN);
        let out = out.unwrap();
        assert!(!out.keep_alive);
        assert_eq!(out.response.version, "HTTP/1.0");
    }

    #[test]
    fn http11_keep_alive_defaults_true() {
        let (out, _) = read(&[b"HTTP/1.1 200 OK\r\n\r\n"], HTTP_DEFAULT_MAX_HEADERS_LEN);
        assert!(out.unwrap().keep_alive);
    }

    #[test]
    fn connection_close_overrides_default() {
        let reply = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
        let (out, _) = read(&[reply], HTTP_DEFAULT_MAX_HEADERS_LEN);
        assert!(!out.unwrap().keep_alive);
    }

    #[test]
    fn partial_head_over_limit_errors() {
        let reads: [&[u8]; 2] = [b"HTTP/1.1 200 OK\r\n", b"X-Filler: aaaaaaaaaaaaaaaa\r\n"];
        let (out, _) = read(&reads, 32);
        assert!(
            matches!(out, Err(Http11HeadersReadError::TooLarge(32))),
            "{out:?}"
        );
    }

    #[test]
    fn complete_head_over_limit_errors() {
        let (out, _) = read(&[b"HTTP/1.1 200 OK\r\n\r\n"], 16);
        assert!(
            matches!(out, Err(Http11HeadersReadError::TooLarge(16))),
            "{out:?}"
        );
    }
}
