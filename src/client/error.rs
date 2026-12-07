//! # HTTP client error
//!
//! [`HttpClientError`], the error of every client surface.

use core::{error::Error, fmt};

use alloc::boxed::Box;

use crate::{
    coroutine::{HttpSendError, http_send_error},
    rfc1945::send::Http10SendError,
    rfc9112::send::Http11SendError,
    sse::frame::SseFrameParserError,
};

/// Errors returned by the client surfaces.
///
/// Every variant but [`Self::StreamingNotChunked`] is transparent: it
/// shows its inner error's message and hands on its inner error's
/// source.
#[derive(Debug)]
pub enum HttpClientError {
    /// An HTTP/1.0 exchange failed.
    Http10Send(Http10SendError),
    /// An HTTP/1.1 exchange failed.
    Http11Send(Http11SendError),
    /// An exchange of the [`Http`] vocabulary failed.
    ///
    /// [`Http`]: crate::coroutine::Http
    Send(HttpSendError),
    /// The streaming response did not use chunked transfer coding.
    StreamingNotChunked(u16),
    /// The Server-Sent Events frame parser failed.
    SseFrameParser(SseFrameParserError),
    /// The implementor's own transport failed.
    ///
    /// [`HttpClientStd`] answers its network failures to the coroutine,
    /// so they come back in its error; this variant is for failures
    /// outside any coroutine, such as a JNI upcall or a runtime-specific
    /// socket error.
    ///
    /// [`HttpClientStd`]: crate::client::std::HttpClientStd
    Transport(Box<dyn Error + Send + Sync>),
}

impl HttpClientError {
    /// The [`HttpSendError`] of the exchange that failed, if any, a
    /// refusal apart ([`http_send_error`]): the one of [`Self::Send`], or
    /// the one the source chain of [`Self::Transport`] holds.
    pub fn http_send_error(&self) -> Option<&HttpSendError> {
        match self {
            Self::Send(err) => http_send_error(err),
            Self::Transport(err) => http_send_error(err.as_ref()),
            _ => None,
        }
    }
}

impl fmt::Display for HttpClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Http10Send(err) => fmt::Display::fmt(err, f),
            Self::Http11Send(err) => fmt::Display::fmt(err, f),
            Self::Send(err) => fmt::Display::fmt(err, f),
            Self::StreamingNotChunked(status) => write!(
                f,
                "HTTP streaming requires `Transfer-Encoding: chunked` (got status `{status}`)"
            ),
            Self::SseFrameParser(err) => fmt::Display::fmt(err, f),
            Self::Transport(err) => fmt::Display::fmt(err, f),
        }
    }
}

impl Error for HttpClientError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Http10Send(err) => err.source(),
            Self::Http11Send(err) => err.source(),
            Self::Send(err) => err.source(),
            Self::StreamingNotChunked(_) => None,
            Self::SseFrameParser(err) => err.source(),
            Self::Transport(err) => err.source(),
        }
    }
}

impl From<Http10SendError> for HttpClientError {
    fn from(err: Http10SendError) -> Self {
        Self::Http10Send(err)
    }
}

impl From<Http11SendError> for HttpClientError {
    fn from(err: Http11SendError) -> Self {
        Self::Http11Send(err)
    }
}

impl From<HttpSendError> for HttpClientError {
    fn from(err: HttpSendError) -> Self {
        Self::Send(err)
    }
}

impl From<SseFrameParserError> for HttpClientError {
    fn from(err: SseFrameParserError) -> Self {
        Self::SseFrameParser(err)
    }
}
