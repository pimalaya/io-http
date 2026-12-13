//! # Response body
//!
//! Reading a response body whatever its framing ([RFC 9112 §6.3]), whole
//! or piece by piece.
//!
//! The body moves out of the host's read buffer as it is read, copied once
//! into the buffer handed over; the bytes past it stay there.
//!
//! [RFC 9112 §6.3]: https://www.rfc-editor.org/rfc/rfc9112#section-6.3

use alloc::vec::Vec;

use io_free::{
    buffer::{Handle, ReadView},
    io::Io,
    vocab::Yields,
};
use io_net::{NetAsk, NetError, NetRead};
use log::{debug, trace};

use crate::{
    rfc9110::send::HttpSendOptions,
    rfc9112::chunk::{ChunkDecoder, Decoded, Http11ChunksReadError, Http11ChunksReadOptions},
};

/// Why a body read failed.
#[derive(Debug)]
pub(crate) enum HttpBodyError {
    /// The stream ended before the length or chunked body did.
    Eof,
    /// A length or read-to-close body exceeds the limit.
    TooLarge,
    /// The chunked body failed.
    Chunks(Http11ChunksReadError),
    /// The host failed the read.
    Net(NetError),
}

/// How a response body ends.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HttpBodyFraming {
    /// After this many bytes; none for a response without body.
    Length(usize),
    /// After the last chunk and the trailer section.
    Chunked,
    /// When the server closes the connection.
    Close,
}

/// A response body being read.
#[derive(Debug)]
pub(crate) struct HttpBodyRead {
    framing: HttpBodyFraming,
    opts: Http11ChunksReadOptions,
    chunks: ChunkDecoder,
    /// How many bytes of a length or read-to-close body were read.
    len: usize,
    done: bool,
}

impl HttpBodyRead {
    /// Starts reading a body framed by `framing`, bounded by `opts`.
    ///
    /// A length over `opts.max_body_len` fails at once, before any of it
    /// is read.
    pub(crate) fn new(
        framing: HttpBodyFraming,
        opts: HttpSendOptions,
    ) -> Result<Self, HttpBodyError> {
        match framing {
            HttpBodyFraming::Length(len) if len > opts.max_body_len => {
                return Err(HttpBodyError::TooLarge);
            }
            HttpBodyFraming::Length(len) => debug!("reading body of length {len}"),
            HttpBodyFraming::Chunked => debug!("reading chunked body"),
            HttpBodyFraming::Close => debug!("reading body until connection closes"),
        }

        Ok(Self {
            framing,
            opts: Http11ChunksReadOptions {
                max_body_len: opts.max_body_len,
                max_trailers_len: opts.max_headers_len,
            },
            chunks: ChunkDecoder::default(),
            len: 0,
            done: framing == HttpBodyFraming::Length(0),
        })
    }

    /// Reads the whole body on `handle`.
    pub(crate) async fn read_to_end<V: Yields<NetRead>>(
        &mut self,
        io: Io<V>,
        handle: Handle,
    ) -> Result<Vec<u8>, HttpBodyError> {
        let mut body = Vec::new();

        if let HttpBodyFraming::Length(len) = self.framing {
            let _ = body.try_reserve_exact(len);
        }

        if self.done {
            return Ok(body);
        }

        let read = io.read_until(handle, |mut view| {
            match self.decode(&mut view, &mut body, false) {
                Ok(Decoded::Done) => Some(Ok(())),
                Ok(_) => None,
                Err(err) => Some(Err(err)),
            }
        });

        match read.await {
            Ok(Ok(())) => Ok(body),
            Ok(Err(err)) => Err(err),
            Err(err) => Err(HttpBodyError::Net(err)),
        }
    }

    /// Reads the next piece of the body on `handle`, `None` once it
    /// ended.
    pub(crate) async fn next<V: Yields<NetRead>>(
        &mut self,
        io: Io<V>,
        handle: Handle,
    ) -> Result<Option<Vec<u8>>, HttpBodyError> {
        if self.done {
            return Ok(None);
        }

        let read = io.read_until(handle, |mut view| {
            let mut piece = Vec::new();

            match self.decode(&mut view, &mut piece, true) {
                Ok(Decoded::More) => None,
                Ok(Decoded::Piece) => Some(Ok(Some(piece))),
                Ok(Decoded::Done) => Some(Ok((!piece.is_empty()).then_some(piece))),
                Err(err) => Some(Err(err)),
            }
        });

        match read.await {
            Ok(next) => next,
            Err(err) => Err(HttpBodyError::Net(err)),
        }
    }

    /// Whether the whole body was read.
    pub(crate) fn is_done(&self) -> bool {
        self.done
    }

    /// Moves the body bytes of `view` into `body`, until the body ends,
    /// more bytes are needed, or, with `piece`, some were moved.
    fn decode(
        &mut self,
        view: &mut ReadView<'_>,
        body: &mut Vec<u8>,
        piece: bool,
    ) -> Result<Decoded, HttpBodyError> {
        let data = view.data();

        let decoded = match self.framing {
            HttpBodyFraming::Chunked => {
                let decoded = self.chunks.decode(view, body, piece, self.opts);
                decoded.map_err(HttpBodyError::Chunks)?
            }
            HttpBodyFraming::Length(len) => {
                let n = data.len().min(len - self.len);
                body.extend_from_slice(&data[..n]);
                view.consume(n);
                self.len += n;

                if self.len == len {
                    Decoded::Done
                } else if view.eof() {
                    return Err(HttpBodyError::Eof);
                } else if n > 0 && piece {
                    Decoded::Piece
                } else {
                    trace!("received incomplete body {}/{len}", self.len);
                    Decoded::More
                }
            }
            HttpBodyFraming::Close => {
                if data.len() > self.opts.max_body_len.saturating_sub(self.len) {
                    return Err(HttpBodyError::TooLarge);
                }

                body.extend_from_slice(data);
                view.consume(data.len());
                self.len += data.len();

                match view.eof() {
                    true => Decoded::Done,
                    false if !data.is_empty() && piece => Decoded::Piece,
                    false => Decoded::More,
                }
            }
        };

        self.done = decoded == Decoded::Done;
        Ok(decoded)
    }
}
