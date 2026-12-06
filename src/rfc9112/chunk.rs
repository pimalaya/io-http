//! I/O-free coroutine decoding a `Transfer-Encoding: chunked` body
//! ([RFC 9112 §7.1]) into a single buffer. For incremental consumption
//! use [`crate::rfc9112::chunk_stream::Http11ChunksReadStream`].
//!
//! The chunk data moves out of the host's read buffer as it comes, the
//! framing consumed with it; the bytes past the trailer section stay
//! there.
//!
//! [RFC 9112 §7.1]: https://www.rfc-editor.org/rfc/rfc9112#section-7.1

use core::{error::Error, fmt};

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use io_free::{
    io::Io,
    net::{Handle, NetError, NetRead, ReadView},
    vocab::Yields,
};
use log::{debug, trace};

use crate::{
    rfc9110::{chars::CRLF, send::HTTP_DEFAULT_MAX_BODY_LEN},
    rfc9112::read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN,
    scan::{crlf_position, position},
};

/// Maximum size in bytes of a chunk size line, extensions included
/// and CRLF excluded: 4 KiB.
pub const HTTP11_MAX_CHUNK_LINE_LEN: usize = 4 * 1024;

/// Failure causes during the HTTP/1.1 chunked-body read flow.
#[derive(Debug)]
pub enum Http11ChunksReadError {
    /// The chunk size line is not a valid hexadecimal integer.
    InvalidChunkSize(String),
    /// The stream reached EOF before the end of the chunked body.
    Eof,
    /// The chunk size line exceeds [`HTTP11_MAX_CHUNK_LINE_LEN`].
    ChunkLineTooLarge(usize),
    /// The decoded body would exceed
    /// [`Http11ChunksReadOptions::max_body_len`].
    BodyTooLarge(usize),
    /// The chunk data is not followed by CRLF.
    InvalidChunkTerminator,
    /// The trailer section exceeds
    /// [`Http11ChunksReadOptions::max_trailers_len`].
    TrailersTooLarge(usize),
    /// The host failed the read.
    Net(NetError),
}

impl fmt::Display for Http11ChunksReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidChunkSize(size) => {
                write!(
                    f,
                    "HTTP/1.1 read chunks failed: invalid chunk size `{size}`"
                )
            }
            Self::Eof => f.write_str("HTTP/1.1 read chunks failed: reached unexpected EOF"),
            Self::ChunkLineTooLarge(n) => {
                write!(
                    f,
                    "HTTP/1.1 read chunks failed: chunk size line exceeds {n} bytes"
                )
            }
            Self::BodyTooLarge(n) => {
                write!(f, "HTTP/1.1 read chunks failed: body exceeds {n} bytes")
            }
            Self::InvalidChunkTerminator => {
                f.write_str("HTTP/1.1 read chunks failed: chunk data not followed by CRLF")
            }
            Self::TrailersTooLarge(n) => {
                write!(f, "HTTP/1.1 read chunks failed: trailers exceed {n} bytes")
            }
            Self::Net(_) => f.write_str("HTTP/1.1 read chunks failed"),
        }
    }
}

impl Error for Http11ChunksReadError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Net(err) => Some(err),
            _ => None,
        }
    }
}

/// The limits of [`http11_chunks_read`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Http11ChunksReadOptions {
    /// Maximum size in bytes of the decoded body, all chunks
    /// concatenated. A chunk announcing more fails the read with
    /// [`Http11ChunksReadError::BodyTooLarge`] before any of it is
    /// read. Defaults to [`HTTP_DEFAULT_MAX_BODY_LEN`].
    pub max_body_len: usize,
    /// Maximum size in bytes of the trailer section, line ends
    /// excluded. A server exceeding it fails the read with
    /// [`Http11ChunksReadError::TrailersTooLarge`]. Defaults to
    /// [`HTTP_DEFAULT_MAX_HEADERS_LEN`].
    pub max_trailers_len: usize,
}

impl Default for Http11ChunksReadOptions {
    fn default() -> Self {
        Self {
            max_body_len: HTTP_DEFAULT_MAX_BODY_LEN,
            max_trailers_len: HTTP_DEFAULT_MAX_HEADERS_LEN,
        }
    }
}

/// Reads a response body using chunked transfer coding on `handle`,
/// all chunks concatenated. Trailer fields are read and dropped.
pub async fn http11_chunks_read<V: Yields<NetRead>>(
    io: Io<V>,
    handle: Handle,
    opts: Http11ChunksReadOptions,
) -> Result<Vec<u8>, Http11ChunksReadError> {
    let mut decoder = ChunkDecoder::default();
    let mut body = Vec::new();

    let read = io.read_until(handle, |mut view| {
        let done = decoder.decode(&mut view, &mut body, false, opts);
        (!matches!(done, Ok(Decoded::More))).then_some(done)
    });

    match read.await {
        Ok(Ok(_)) => Ok(body),
        Ok(Err(err)) => Err(err),
        Err(err) => Err(Http11ChunksReadError::Net(err)),
    }
}

/// What one decoding pass over the unread bytes reached.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Decoded {
    /// More bytes are needed.
    More,
    /// Some chunk data was handed over, the body goes on.
    Piece,
    /// The last chunk and the trailer section were consumed.
    Done,
}

/// What the unread bytes start with.
enum ChunkStep {
    /// Framing bytes to consume: a trailer field line.
    Skip(usize),
    /// A size line of `skip` bytes announcing `len` bytes of data.
    Start { skip: usize, len: usize },
    /// `len` bytes of chunk data, then `skip` framing bytes to consume.
    Data { len: usize, skip: usize },
    /// A chunk announced more bytes than the room it was given.
    TooLarge,
    /// More bytes are needed.
    More,
    /// The empty line ending the trailer section, of `n` bytes.
    Done(usize),
}

#[derive(Debug, Default)]
enum State {
    #[default]
    ChunkSize,
    /// The bytes of chunk data still to read.
    ChunkData(usize),
    Trailers,
    End,
}
/// The chunked transfer coding decoder, over the unread bytes of a stream.
///
/// The last byte of a chunk is handed over only once its CRLF is read and
/// checked, so that a broken chunk gives none of its tail; the bytes
/// before it go as soon as they come. At most that byte and the CR wait
/// unread, so that a chunk as large as the host's read buffer never fills
/// it.
#[derive(Debug, Default)]
pub(crate) struct ChunkDecoder {
    state: State,
    trailers_len: usize,
    /// How many bytes of data were handed over.
    len: usize,
    /// Whether the limit bounds each chunk rather than the whole body.
    per_chunk: bool,
}

impl ChunkDecoder {
    /// A decoder whose limit bounds each chunk, the body itself unbounded.
    pub(crate) fn per_chunk() -> Self {
        Self {
            per_chunk: true,
            ..Self::default()
        }
    }

    /// Consumes the chunk framing of `view` and appends the chunk data to
    /// `body`, until the body ends, more bytes are needed, or, with
    /// `piece`, some chunk data was appended.
    ///
    /// Without `piece`, each chunk reserves its size in `body` first.
    /// `opts.max_body_len` bounds the body, or each chunk for a decoder
    /// made by [`Self::per_chunk`].
    pub(crate) fn decode(
        &mut self,
        view: &mut ReadView<'_>,
        body: &mut Vec<u8>,
        piece: bool,
        opts: Http11ChunksReadOptions,
    ) -> Result<Decoded, Http11ChunksReadError> {
        loop {
            let data = view.data();
            let room = match self.per_chunk {
                true => opts.max_body_len,
                false => opts.max_body_len.saturating_sub(self.len),
            };

            match self.step(data, view.eof(), room, opts.max_trailers_len)? {
                ChunkStep::Skip(n) => view.consume(n),
                ChunkStep::Start { skip, len } => {
                    if !piece {
                        let _ = body.try_reserve(len);
                    }

                    view.consume(skip);
                }
                ChunkStep::Data { len, skip } => {
                    body.extend_from_slice(&data[..len]);
                    view.consume(len + skip);
                    self.len += len;

                    if piece {
                        return Ok(Decoded::Piece);
                    }
                }
                ChunkStep::TooLarge => {
                    return Err(Http11ChunksReadError::BodyTooLarge(opts.max_body_len));
                }
                ChunkStep::More => return Ok(Decoded::More),
                ChunkStep::Done(n) => {
                    view.consume(n);
                    return Ok(Decoded::Done);
                }
            }
        }
    }

    /// Tells what `rest`, the unread bytes, start with.
    fn step(
        &mut self,
        rest: &[u8],
        eof: bool,
        room: usize,
        max_trailers_len: usize,
    ) -> Result<ChunkStep, Http11ChunksReadError> {
        let more = || match eof {
            true => Err(Http11ChunksReadError::Eof),
            false => Ok(ChunkStep::More),
        };

        match self.state {
            State::ChunkSize => {
                let line_window = rest.len().min(HTTP11_MAX_CHUNK_LINE_LEN + CRLF.len());

                let Some(crlf) = crlf_position(&rest[..line_window]) else {
                    if line_window == HTTP11_MAX_CHUNK_LINE_LEN + CRLF.len() {
                        let limit = HTTP11_MAX_CHUNK_LINE_LEN;
                        return Err(Http11ChunksReadError::ChunkLineTooLarge(limit));
                    }

                    return more();
                };

                let ext = match position(&rest[..crlf], |b| b == b';') {
                    None => crlf,
                    Some(ext) => {
                        let exts = String::from_utf8_lossy(rest[ext..crlf].trim_ascii());
                        trace!("ignore extension(s) `{exts}`");
                        ext
                    }
                };

                let chunk_size = String::from_utf8_lossy(rest[..ext].trim_ascii());
                let is_hex = chunk_size.bytes().all(|b| b.is_ascii_hexdigit());

                let Some(len) = is_hex
                    .then(|| usize::from_str_radix(&chunk_size, 16).ok())
                    .flatten()
                else {
                    let chunk_size = chunk_size.to_string();
                    return Err(Http11ChunksReadError::InvalidChunkSize(chunk_size));
                };

                if len > room || len.checked_add(CRLF.len()).is_none() {
                    return Ok(ChunkStep::TooLarge);
                }

                if len == 0 {
                    debug!("reading trailers");
                    self.state = State::Trailers;
                } else {
                    debug!("reading chunk of {len} bytes");
                    self.state = State::ChunkData(len);
                }

                let skip = crlf + CRLF.len();
                Ok(ChunkStep::Start { skip, len })
            }
            State::ChunkData(left) if rest.len() >= left + CRLF.len() => {
                if rest[left..left + CRLF.len()] != CRLF {
                    return Err(Http11ChunksReadError::InvalidChunkTerminator);
                }

                self.state = State::ChunkSize;
                let skip = CRLF.len();
                Ok(ChunkStep::Data { len: left, skip })
            }
            State::ChunkData(left) if rest.len().min(left - 1) > 0 => {
                let len = rest.len().min(left - 1);
                trace!("received incomplete chunk data, {} left", left - len);
                self.state = State::ChunkData(left - len);
                Ok(ChunkStep::Data { len, skip: 0 })
            }
            State::ChunkData(_) => more(),
            State::Trailers => {
                let room = max_trailers_len.saturating_sub(self.trailers_len);
                let room = room.saturating_add(CRLF.len());
                let line_window = rest.len().min(room);

                let Some(crlf) = crlf_position(&rest[..line_window]) else {
                    if line_window == room {
                        let limit = max_trailers_len;
                        return Err(Http11ChunksReadError::TrailersTooLarge(limit));
                    }

                    return more();
                };

                self.trailers_len += crlf;

                if crlf == 0 {
                    self.state = State::End;
                    return Ok(ChunkStep::Done(CRLF.len()));
                }

                trace!("ignore trailer field of {crlf} bytes");
                Ok(ChunkStep::Skip(crlf + CRLF.len()))
            }
            State::End => Ok(ChunkStep::Done(0)),
        }
    }
}

#[cfg(test)]
mod tests {
    use io_free::net::Net;

    use crate::{
        rfc9112::chunk::*,
        script::{HANDLE, Run, Step, exchange, exchange_fixed, script},
    };

    const IO: Io<Net> = Io::new();

    fn read(
        encoded: &[u8],
        opts: Http11ChunksReadOptions,
    ) -> Run<Result<Vec<u8>, Http11ChunksReadError>> {
        exchange(http11_chunks_read(IO, HANDLE, opts), &[encoded])
    }

    fn read_ok(encoded: &[u8]) -> Vec<u8> {
        read(encoded, Http11ChunksReadOptions::default())
            .output
            .unwrap()
    }

    fn read_err(encoded: &[u8], opts: Http11ChunksReadOptions) -> Http11ChunksReadError {
        read(encoded, opts).output.unwrap_err()
    }

    #[test]
    fn single_chunk() {
        let run = read(
            b"5\r\nhello\r\n0\r\n\r\n",
            Http11ChunksReadOptions::default(),
        );
        assert_eq!(run.output.unwrap(), b"hello");
        assert_eq!(run.unread, b"");
    }

    #[test]
    fn empty_body() {
        assert!(read_ok(b"0\r\n\r\n").is_empty());
    }

    #[test]
    fn ignored_extension() {
        assert_eq!(read_ok(b"5;ext\r\nHello\r\n0\r\n\r\n"), b"Hello");
    }

    #[test]
    fn invalid_chunk_size() {
        let err = read_err(b":\r\n0\r\n\r\n", Http11ChunksReadOptions::default());
        let Http11ChunksReadError::InvalidChunkSize(s) = err else {
            panic!("expected InvalidChunkSize, got {err:?}");
        };
        assert_eq!(s, ":");
    }

    #[test]
    fn signed_chunk_size_errors() {
        let err = read_err(
            b"+5\r\nhello\r\n0\r\n\r\n",
            Http11ChunksReadOptions::default(),
        );
        assert!(matches!(err, Http11ChunksReadError::InvalidChunkSize(_)));
    }

    #[test]
    fn max_usize_chunk_size_errors() {
        let opts = Http11ChunksReadOptions {
            max_body_len: usize::MAX,
            ..Http11ChunksReadOptions::default()
        };
        let err = read_err(b"FFFFFFFFFFFFFFFF\r\n", opts);
        assert!(matches!(err, Http11ChunksReadError::BodyTooLarge(_)));
    }

    #[test]
    fn chunk_over_body_limit_errors() {
        let opts = Http11ChunksReadOptions {
            max_body_len: 8,
            ..Http11ChunksReadOptions::default()
        };
        let err = read_err(b"5\r\nhello\r\n4\r\n", opts);
        assert!(matches!(err, Http11ChunksReadError::BodyTooLarge(8)));
    }

    #[test]
    fn chunk_line_over_limit_errors() {
        let line = [b'0'; HTTP11_MAX_CHUNK_LINE_LEN + 2];
        let err = read_err(&line, Http11ChunksReadOptions::default());
        assert!(matches!(err, Http11ChunksReadError::ChunkLineTooLarge(_)));
    }

    #[test]
    fn incomplete_chunk_size_then_resume() {
        let steps = [Step::Read(b"5\r"), Step::Read(b"\nHello\r\n0\r\n\r\n")];
        let opts = Http11ChunksReadOptions::default();
        let run = script(http11_chunks_read(IO, HANDLE, opts), &steps);
        assert_eq!(run.output.unwrap(), b"Hello");
    }

    #[test]
    fn incomplete_chunk_data_then_resume() {
        let steps = [Step::Read(b"5\r\nHell"), Step::Read(b"o\r\n0\r\n\r\n")];
        let opts = Http11ChunksReadOptions::default();
        let run = script(http11_chunks_read(IO, HANDLE, opts), &steps);
        assert_eq!(run.output.unwrap(), b"Hello");
    }

    #[test]
    fn wiki_ru_multi_chunk() {
        let encoded = "9\r\nchunk 1, \r\n7\r\nchunk 2\r\n0\r\n\r\n";
        assert_eq!(read_ok(encoded.as_bytes()), b"chunk 1, chunk 2");
    }

    #[test]
    fn github_frewsxcv_test_vector() {
        let encoded = "3\r\nhel\r\nb\r\nlo world!!!\r\n0\r\n\r\n";
        assert_eq!(read_ok(encoded.as_bytes()), b"hello world!!!");
    }

    /// A chunk as large as a host buffer that never grows completes: no
    /// more than its last byte and the CR wait unread.
    #[test]
    fn chunk_as_large_as_a_fixed_buffer_completes() {
        let reads: [&[u8]; 3] = [b"8\r\n", b"01234567", b"\r\n0\r\n\r\n"];
        let opts = Http11ChunksReadOptions::default();
        let run = exchange_fixed(http11_chunks_read(IO, HANDLE, opts), &reads, 8);
        assert_eq!(run.output.unwrap(), b"01234567");
        assert_eq!(run.unread, b"");
    }
}
