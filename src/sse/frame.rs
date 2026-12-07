//! # Server-Sent Events frames
//!
//! I/O-free parser decoding a W3C [Server-Sent Events] stream.
//! Line-oriented: the parser never completes on its own, it fails once
//! a line or an event exceeds its limit, and the caller stops when the
//! body stream closes.
//!
//! [Server-Sent Events]: https://html.spec.whatwg.org/multipage/server-sent-events.html

use core::{error::Error, fmt, mem, str};

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use log::trace;
use memchr::{memchr, memchr2};

use crate::rfc9110::chars::{CR, LF};

/// Default value of [`SseFrameParser::max_line_len`]: 64 KiB.
pub const SSE_DEFAULT_MAX_LINE_LEN: usize = 64 * 1024;

/// Default value of [`SseFrameParser::max_event_len`]: 1 MiB.
pub const SSE_DEFAULT_MAX_EVENT_LEN: usize = 1024 * 1024;

/// The UTF-8 byte order mark, ignored once at the stream start.
const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// Failure causes of the Server-Sent Events frame parser.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SseFrameParserError {
    /// A line exceeds [`SseFrameParser::max_line_len`].
    LineTooLarge(usize),
    /// The data of an event exceeds [`SseFrameParser::max_event_len`].
    EventTooLarge(usize),
}

impl fmt::Display for SseFrameParserError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LineTooLarge(n) => write!(f, "SSE parse frame failed: line exceeds {n} bytes"),
            Self::EventTooLarge(n) => write!(f, "SSE parse frame failed: event exceeds {n} bytes"),
        }
    }
}

impl Error for SseFrameParserError {}

/// One dispatched Server-Sent Event. `event` is `None` when the
/// `event:` field was absent; `data` has the trailing newline stripped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SseFrame {
    /// The event type, when the stream named one.
    pub event: Option<String>,
    /// The event payload, data lines joined by newlines.
    pub data: String,
    /// The last event id in effect when the event was dispatched.
    pub id: Option<String>,
    /// The reconnection delay in milliseconds, when the stream set one.
    pub retry: Option<u64>,
}

/// I/O-free Server-Sent Events frame parser.
#[derive(Debug)]
pub struct SseFrameParser {
    /// Maximum size in bytes of one line, its terminator excluded. A
    /// longer line fails with [`SseFrameParserError::LineTooLarge`].
    /// Defaults to [`SSE_DEFAULT_MAX_LINE_LEN`].
    pub max_line_len: usize,
    /// Maximum size in bytes of [`SseFrame::data`]. An event growing
    /// past it fails with [`SseFrameParserError::EventTooLarge`].
    /// Defaults to [`SSE_DEFAULT_MAX_EVENT_LEN`].
    pub max_event_len: usize,
    buf: Vec<u8>,
    /// Where the bytes not consumed yet start in `buf`.
    start: usize,
    /// How many bytes past `start` hold no line end.
    scanned: usize,
    /// Whether the stream start was checked for a byte order mark.
    bom_checked: bool,
    event: Option<String>,
    data: String,
    last_event_id: Option<String>,
    retry: Option<u64>,
}

impl SseFrameParser {
    /// Last-event-id seen so far; persists across dispatched frames so a
    /// reconnecting caller can resume via the `Last-Event-ID` header.
    pub fn last_event_id(&self) -> Option<&str> {
        self.last_event_id.as_deref()
    }

    /// Returns (line_end_excl_terminator, total_consumed) past `start`, or
    /// None when the buffer doesn't yet contain a complete line. Terminator
    /// may be \r\n, \n, or bare \r; a trailing \r is treated as incomplete
    /// pending \n.
    fn next_line(&mut self) -> Option<(usize, usize)> {
        let rest = &self.buf[self.start..];
        let from = self.scanned;

        let Some(eol) = memchr2(CR, LF, &rest[from..]) else {
            self.scanned = rest.len();
            return None;
        };

        let eol = from + eol;

        let consumed = match (rest[eol], rest.get(eol + 1)) {
            (LF, _) => eol + 1,
            (_, None) => {
                self.scanned = eol;
                return None;
            }
            (_, Some(&LF)) => eol + 2,
            (_, Some(_)) => eol + 1,
        };

        self.scanned = 0;
        Some((eol, consumed))
    }
}

impl SseFrameParser {
    /// Appends body bytes, for [`Self::next_frame`] to parse.
    pub fn feed(&mut self, bytes: &[u8]) {
        if self.start > 0 {
            self.buf.drain(..self.start);
            self.start = 0;
        }

        self.buf.extend_from_slice(bytes);
    }

    /// The next event the bytes fed so far hold, `None` until more come.
    ///
    /// A line or an event over its limit fails, again at each call: the
    /// stream cannot go on past it.
    pub fn next_frame(&mut self) -> Result<Option<SseFrame>, SseFrameParserError> {
        if !self.bom_checked {
            let head = &self.buf[self.start..];
            let n = head.len().min(BOM.len());

            if head[..n] != BOM[..n] {
                self.bom_checked = true;
            } else if n == BOM.len() {
                self.start += n;
                self.bom_checked = true;
            } else {
                return Ok(None);
            }
        }

        loop {
            let Some((len, consumed)) = self.next_line() else {
                if self.scanned > self.max_line_len {
                    let err = SseFrameParserError::LineTooLarge(self.max_line_len);
                    return Err(err);
                }

                return Ok(None);
            };

            if len > self.max_line_len {
                let err = SseFrameParserError::LineTooLarge(self.max_line_len);
                return Err(err);
            }

            let line = &self.buf[self.start..self.start + len];
            self.start += consumed;

            if line.is_empty() {
                if self.data.is_empty() && self.event.is_none() {
                    continue;
                }

                if self.data.ends_with('\n') {
                    self.data.pop();
                }

                let frame = SseFrame {
                    event: self.event.take(),
                    data: mem::take(&mut self.data),
                    id: self.last_event_id.clone(),
                    retry: self.retry.take(),
                };
                return Ok(Some(frame));
            }

            if line[0] == b':' {
                continue;
            }

            let (name, value) = split_field(line);
            let Ok(name) = str::from_utf8(name) else {
                trace!("ignore field with non-utf8 name");
                continue;
            };
            let Ok(value) = str::from_utf8(value) else {
                trace!("ignore field with non-utf8 value");
                continue;
            };

            match name {
                "event" => self.event = Some(value.to_string()),
                "data" => {
                    if self.data.len() + value.len() > self.max_event_len {
                        self.start -= consumed;

                        let err = SseFrameParserError::EventTooLarge(self.max_event_len);
                        return Err(err);
                    }

                    self.data.push_str(value);
                    self.data.push('\n');
                }
                "id" => {
                    if !value.contains('\0') {
                        self.last_event_id = Some(value.to_string());
                    }
                }
                "retry" => {
                    if let Ok(n) = value.parse::<u64>() {
                        self.retry = Some(n);
                    }
                }
                _ => trace!("ignore unknown field `{name}`"),
            }
        }
    }
}

impl Default for SseFrameParser {
    fn default() -> Self {
        Self {
            max_line_len: SSE_DEFAULT_MAX_LINE_LEN,
            max_event_len: SSE_DEFAULT_MAX_EVENT_LEN,
            buf: Vec::new(),
            start: 0,
            scanned: 0,
            bom_checked: false,
            event: None,
            data: String::new(),
            last_event_id: None,
            retry: None,
        }
    }
}

/// Splits a non-empty SSE line on the first `:`; a single leading SP
/// in the value is stripped per spec.
fn split_field(line: &[u8]) -> (&[u8], &[u8]) {
    match memchr(b':', line) {
        None => (line, &[]),
        Some(colon) => {
            let name = &line[..colon];
            let mut value = &line[colon + 1..];
            if value.first() == Some(&b' ') {
                value = &value[1..];
            }
            (name, value)
        }
    }
}
