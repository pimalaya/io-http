//! # HTTP client error
//!
//! [`HttpClientError`], the error of the commands that run more than one
//! exchange or read events.

use core::{error::Error, fmt};

use crate::{
    coroutine::{HttpSendError, http_send_error},
    rfc1945::send::Http10SendError,
    sse::frame::SseFrameParserError,
};

/// Errors returned by the commands of [`HttpRun`] and [`HttpRunAsync`]
/// beyond one exchange of the layer.
///
/// Every variant but [`Self::StreamingNotChunked`] is transparent: it
/// shows its inner error's message and hands on its inner error's
/// source.
///
/// [`HttpRun`]: crate::client::HttpRun
/// [`HttpRunAsync`]: crate::client::HttpRunAsync
#[derive(Debug)]
pub enum HttpClientError {
    /// An HTTP/1.0 exchange failed.
    Http10Send(Http10SendError),
    /// An exchange of the layer failed.
    Send(HttpSendError),
    /// The streaming response did not use chunked transfer coding.
    StreamingNotChunked(u16),
    /// The Server-Sent Events frame parser failed.
    SseFrameParser(SseFrameParserError),
}

impl HttpClientError {
    /// The [`HttpSendError`] of the exchange that failed, if any, a
    /// refusal apart ([`http_send_error`]): the one of [`Self::Send`].
    pub fn http_send_error(&self) -> Option<&HttpSendError> {
        match self {
            Self::Send(err) => http_send_error(err),
            _ => None,
        }
    }
}

impl fmt::Display for HttpClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Http10Send(err) => fmt::Display::fmt(err, f),
            Self::Send(err) => fmt::Display::fmt(err, f),
            Self::StreamingNotChunked(status) => write!(
                f,
                "HTTP streaming requires `Transfer-Encoding: chunked` (got status `{status}`)"
            ),
            Self::SseFrameParser(err) => fmt::Display::fmt(err, f),
        }
    }
}

impl Error for HttpClientError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Http10Send(err) => err.source(),
            Self::Send(err) => err.source(),
            Self::StreamingNotChunked(_) => None,
            Self::SseFrameParser(err) => err.source(),
        }
    }
}

impl From<Http10SendError> for HttpClientError {
    fn from(err: Http10SendError) -> Self {
        Self::Http10Send(err)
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
