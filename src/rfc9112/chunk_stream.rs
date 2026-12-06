//! I/O-free coroutine decoding a `Transfer-Encoding: chunked` body
//! ([RFC 9112 §7.1]) piece by piece; suitable for SSE and other
//! long-lived streams.
//!
//! Each call to [`Http11ChunksReadStream::next`] gives the chunk data that
//! came, moved out of the host's read buffer: a whole chunk when it is
//! there, else the part of it read so far, so that no chunk needs to fit
//! the buffer whole.
//!
//! [RFC 9112 §7.1]: https://www.rfc-editor.org/rfc/rfc9112#section-7.1

use alloc::{string::String, vec::Vec};

use io_free::{
    io::Io,
    net::{Handle, NetError, NetRead},
    vocab::Yields,
};
use thiserror::Error;

use crate::{
    rfc9110::send::HTTP_DEFAULT_MAX_BODY_LEN,
    rfc9112::{
        chunk::{ChunkDecoder, Decoded, Http11ChunksReadError, Http11ChunksReadOptions},
        read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN,
    },
};

/// Failure causes during the HTTP/1.1 chunked-body streaming flow.
#[derive(Debug, Error)]
pub enum Http11ChunksReadStreamError {
    /// The chunk size line is not a valid hexadecimal integer.
    #[error("HTTP/1.1 read chunks failed: invalid chunk size `{0}`")]
    InvalidChunkSize(String),
    /// The stream reached EOF before the end of the chunked body.
    #[error("HTTP/1.1 read chunks failed: reached unexpected EOF")]
    Eof,
    /// The chunk size line exceeds
    /// [`HTTP11_MAX_CHUNK_LINE_LEN`].
    ///
    /// [`HTTP11_MAX_CHUNK_LINE_LEN`]: super::chunk::HTTP11_MAX_CHUNK_LINE_LEN
    #[error("HTTP/1.1 read chunks failed: chunk size line exceeds {0} bytes")]
    ChunkLineTooLarge(usize),
    /// A chunk exceeds [`Http11ChunksReadStream::max_chunk_len`].
    #[error("HTTP/1.1 read chunks failed: chunk exceeds {0} bytes")]
    ChunkTooLarge(usize),
    /// The chunk data is not followed by CRLF.
    #[error("HTTP/1.1 read chunks failed: chunk data not followed by CRLF")]
    InvalidChunkTerminator,
    /// The trailer section exceeds
    /// [`Http11ChunksReadStream::max_trailers_len`].
    #[error("HTTP/1.1 read chunks failed: trailers exceed {0} bytes")]
    TrailersTooLarge(usize),
    /// The host failed the read.
    #[error("HTTP/1.1 read chunks failed: {0}")]
    Net(#[source] NetError),
}

impl From<Http11ChunksReadError> for Http11ChunksReadStreamError {
    fn from(err: Http11ChunksReadError) -> Self {
        match err {
            Http11ChunksReadError::InvalidChunkSize(size) => Self::InvalidChunkSize(size),
            Http11ChunksReadError::Eof => Self::Eof,
            Http11ChunksReadError::ChunkLineTooLarge(limit) => Self::ChunkLineTooLarge(limit),
            Http11ChunksReadError::BodyTooLarge(limit) => Self::ChunkTooLarge(limit),
            Http11ChunksReadError::InvalidChunkTerminator => Self::InvalidChunkTerminator,
            Http11ChunksReadError::TrailersTooLarge(limit) => Self::TrailersTooLarge(limit),
            Http11ChunksReadError::Net(err) => Self::Net(err),
        }
    }
}

/// I/O-free streaming chunked-body decoder. Trailer fields are read and
/// dropped; the bytes past the trailer section stay in the host's read
/// buffer.
#[derive(Debug)]
pub struct Http11ChunksReadStream {
    /// Maximum size in bytes of a single chunk. A chunk announcing more
    /// fails the read with [`Http11ChunksReadStreamError::ChunkTooLarge`]
    /// before any of it is read. The stream itself is unbounded.
    /// Defaults to [`HTTP_DEFAULT_MAX_BODY_LEN`].
    pub max_chunk_len: usize,
    /// Maximum size in bytes of the trailer section, line ends
    /// excluded. A server exceeding it fails the read with
    /// [`Http11ChunksReadStreamError::TrailersTooLarge`]. Defaults to
    /// [`HTTP_DEFAULT_MAX_HEADERS_LEN`].
    pub max_trailers_len: usize,
    decoder: ChunkDecoder,
    done: bool,
}

impl Default for Http11ChunksReadStream {
    fn default() -> Self {
        Self {
            max_chunk_len: HTTP_DEFAULT_MAX_BODY_LEN,
            max_trailers_len: HTTP_DEFAULT_MAX_HEADERS_LEN,
            decoder: ChunkDecoder::per_chunk(),
            done: false,
        }
    }
}

impl Http11ChunksReadStream {
    /// Reads the next piece of chunk data on `handle`, `None` once the
    /// last chunk and the trailer section were read.
    pub async fn next<V: Yields<NetRead>>(
        &mut self,
        io: Io<V>,
        handle: Handle,
    ) -> Result<Option<Vec<u8>>, Http11ChunksReadStreamError> {
        if self.done {
            return Ok(None);
        }

        let Self {
            max_chunk_len,
            max_trailers_len,
            decoder,
            done,
        } = self;

        let opts = Http11ChunksReadOptions {
            max_body_len: *max_chunk_len,
            max_trailers_len: *max_trailers_len,
        };

        let read = io.read_until(handle, |mut view| {
            let mut piece = Vec::new();

            match decoder.decode(&mut view, &mut piece, true, opts) {
                Ok(Decoded::More) => None,
                Ok(Decoded::Piece) => Some(Ok(Some(piece))),
                Ok(Decoded::Done) => {
                    *done = true;
                    Some(Ok(None))
                }
                Err(err) => Some(Err(err.into())),
            }
        });

        match read.await {
            Ok(next) => next,
            Err(err) => Err(Http11ChunksReadStreamError::Net(err)),
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use io_free::net::Net;

    use crate::{
        rfc9112::{chunk::HTTP11_MAX_CHUNK_LINE_LEN, chunk_stream::*},
        script::{HANDLE, Run, Step, exchange, exchange_fixed, script},
    };

    const IO: Io<Net> = Io::new();

    type Pieces = (Vec<Vec<u8>>, Result<(), Http11ChunksReadStreamError>);

    /// Reads every piece of `chunks` over `host`, until the end or an
    /// error.
    async fn pieces(mut chunks: Http11ChunksReadStream) -> Pieces {
        let mut pieces = Vec::new();

        loop {
            match chunks.next(IO, HANDLE).await {
                Ok(Some(piece)) => pieces.push(piece),
                Ok(None) => return (pieces, Ok(())),
                Err(err) => return (pieces, Err(err)),
            }
        }
    }

    fn collect_all(encoded: &[u8]) -> Vec<Vec<u8>> {
        let run = exchange(pieces(Http11ChunksReadStream::default()), &[encoded]);
        assert!(run.unread.is_empty(), "unexpected remaining bytes");
        let (pieces, end) = run.output;
        end.unwrap();
        pieces
    }

    fn expect_err(chunks: Http11ChunksReadStream, encoded: &[u8]) -> Http11ChunksReadStreamError {
        let Run { output, .. } = exchange(pieces(chunks), &[encoded]);
        output.1.unwrap_err()
    }

    #[test]
    fn single_chunk() {
        let frames = collect_all(b"5\r\nhello\r\n0\r\n\r\n");
        assert_eq!(frames, vec![b"hello".to_vec()]);
    }

    #[test]
    fn two_chunks_yielded_separately() {
        let frames = collect_all(b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n");
        assert_eq!(frames, vec![b"hello".to_vec(), b" world".to_vec()]);
    }

    #[test]
    fn empty_body() {
        let frames = collect_all(b"0\r\n\r\n");
        assert!(frames.is_empty());
    }

    #[test]
    fn ignored_extension() {
        let frames = collect_all(b"5;ext\r\nHello\r\n0\r\n\r\n");
        assert_eq!(frames, vec![b"Hello".to_vec()]);
    }

    #[test]
    fn invalid_chunk_size() {
        let err = expect_err(Http11ChunksReadStream::default(), b":\r\n0\r\n\r\n");
        let Http11ChunksReadStreamError::InvalidChunkSize(s) = err else {
            panic!("expected InvalidChunkSize, got {err:?}");
        };
        assert_eq!(s, ":");
    }

    #[test]
    fn max_usize_chunk_size_errors() {
        let chunks = Http11ChunksReadStream {
            max_chunk_len: usize::MAX,
            ..Http11ChunksReadStream::default()
        };
        let err = expect_err(chunks, b"FFFFFFFFFFFFFFFF\r\n");
        assert!(matches!(err, Http11ChunksReadStreamError::ChunkTooLarge(_)));
    }

    #[test]
    fn chunk_over_limit_errors() {
        let chunks = Http11ChunksReadStream {
            max_chunk_len: 4,
            ..Http11ChunksReadStream::default()
        };
        let err = expect_err(chunks, b"5\r\nhello\r\n");
        assert!(matches!(err, Http11ChunksReadStreamError::ChunkTooLarge(4)));
    }

    #[test]
    fn chunk_line_over_limit_errors() {
        let line = [b'0'; HTTP11_MAX_CHUNK_LINE_LEN + 2];
        let err = expect_err(Http11ChunksReadStream::default(), &line);
        assert!(matches!(
            err,
            Http11ChunksReadStreamError::ChunkLineTooLarge(_)
        ));
    }

    #[test]
    fn incomplete_chunk_size_then_resume() {
        let steps = [Step::Read(b"5\r"), Step::Read(b"\nHello\r\n0\r\n\r\n")];
        let run = script(pieces(Http11ChunksReadStream::default()), &steps);
        let (pieces, end) = run.output;
        end.unwrap();
        assert_eq!(pieces, vec![b"Hello".to_vec()]);
        assert!(run.unread.is_empty());
    }

    #[test]
    fn remaining_bytes_after_terminator() {
        let encoded = b"5\r\nhello\r\n0\r\n\r\nNEXT";
        let run = exchange(pieces(Http11ChunksReadStream::default()), &[encoded]);
        let (pieces, end) = run.output;
        end.unwrap();
        assert_eq!(pieces, vec![b"hello".to_vec()]);
        assert_eq!(run.unread, b"NEXT");
    }

    #[test]
    fn chunk_larger_than_a_read_comes_in_pieces() {
        let steps = [Step::Read(b"a\r\n01234"), Step::Read(b"56789\r\n0\r\n\r\n")];
        let run = script(pieces(Http11ChunksReadStream::default()), &steps);
        let (pieces, end) = run.output;
        end.unwrap();
        assert_eq!(pieces, vec![b"01234".to_vec(), b"56789".to_vec()]);
    }

    /// A chunk as large as a host buffer that never grows: all of it but
    /// its last byte comes before the CRLF, which then fits beside it.
    #[test]
    fn chunk_filling_a_fixed_buffer_comes_in_pieces() {
        let reads: [&[u8]; 3] = [b"8\r\n", b"01234567", b"\r\n0\r\n\r\n"];
        let run = exchange_fixed(pieces(Http11ChunksReadStream::default()), &reads, 8);
        let (pieces, end) = run.output;
        end.unwrap();
        assert_eq!(pieces, vec![b"0123456".to_vec(), b"7".to_vec()]);
        assert!(run.unread.is_empty());
    }
}
