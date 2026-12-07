//! # Well-known probe
//!
//! I/O-free coroutine for `.well-known` URI discovery ([RFC 8615]).
//! Asks [`HttpSend`] and surfaces the resolved redirect URL as part of
//! the terminal output, following a redirect only when its host decides
//! to ([`HttpRedirectDecide`]).
//!
//! [RFC 8615]: https://www.rfc-editor.org/rfc/rfc8615

use core::{error::Error, fmt};

use alloc::{format, string::String};

use io_free::{io::Io, vocab::Yields};
use url::{ParseError, Url};

use crate::{
    coroutine::{
        HttpRedirectDecide, HttpRedirectDecision, HttpSend, HttpSendError, HttpSendParams,
        http_redirect_follow, http_send,
    },
    rfc3986::redact::{HttpUrlLog, UrlDebug},
    rfc9110::{
        request::HttpRequest,
        response::HttpResponse,
        send::{HttpRedirect, http_same_origin},
    },
};

/// How many redirects [`http_well_known`] follows at most, whatever its
/// host decides.
pub const HTTP_WELL_KNOWN_MAX_REDIRECTS: usize = 5;

/// Failure causes during the HTTP well-known discovery flow.
///
/// Its [`Display`](fmt::Display) and [`Debug`](fmt::Debug) show an
/// invalid base URL as [`HttpUrlLog`] does, redacted whole unless it is a
/// path: the base may hold a password.
pub enum HttpWellKnownError {
    /// The base URL could not be parsed.
    InvalidBaseUrl(ParseError, String),
    /// The exchange failed.
    Send(HttpSendError),
}

impl fmt::Display for HttpWellKnownError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBaseUrl(_, base) => {
                write!(
                    f,
                    "HTTP well-known failed: invalid base URL `{}`",
                    HttpUrlLog(base)
                )
            }
            Self::Send(_) => f.write_str("HTTP well-known failed"),
        }
    }
}

impl Error for HttpWellKnownError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::InvalidBaseUrl(err, _) => Some(err),
            Self::Send(err) => Some(err),
        }
    }
}

impl From<HttpSendError> for HttpWellKnownError {
    fn from(err: HttpSendError) -> Self {
        Self::Send(err)
    }
}

impl fmt::Debug for HttpWellKnownError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBaseUrl(err, base) => f
                .debug_tuple("InvalidBaseUrl")
                .field(err)
                .field(&HttpUrlLog(base))
                .finish(),
            Self::Send(err) => f.debug_tuple("Send").field(err).finish(),
        }
    }
}

/// Terminal output of [`http_well_known`]: the last response, and where
/// the probe was redirected, if it was.
///
/// Its [`Debug`](fmt::Debug) redacts the redirect URL's userinfo and
/// query values.
pub struct HttpWellKnownOutput {
    /// The last response: a redirect not followed, or the response of
    /// the last redirect target.
    pub response: HttpResponse,
    /// `false` when the redirect URL crosses the scheme, host or port of
    /// the probe; do not forward credentials without user consent.
    pub same_origin: bool,
    /// The target of the last redirect, followed or not, when the probe
    /// was redirected with a parseable `Location`.
    pub redirect_url: Option<Url>,
}

impl fmt::Debug for HttpWellKnownOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redirect_url = self.redirect_url.as_ref().map(UrlDebug);

        f.debug_struct("HttpWellKnownOutput")
            .field("response", &self.response)
            .field("same_origin", &self.same_origin)
            .field("redirect_url", &redirect_url)
            .finish()
    }
}

/// Builds a GET on `/.well-known/{service}` against `base_url`; the base
/// scheme, host, and port are preserved.
pub fn http_well_known_request(
    base_url: impl AsRef<str>,
    service: impl AsRef<str>,
) -> Result<HttpRequest, HttpWellKnownError> {
    let base = base_url.as_ref();
    let mut url =
        Url::parse(base).map_err(|e| HttpWellKnownError::InvalidBaseUrl(e, base.into()))?;
    url.set_path(&format!("/.well-known/{}", service.as_ref()));
    Ok(HttpRequest::get(url))
}

/// Sends the well-known probe `params` holds, prepared by
/// [`http_well_known_request`], and tells where it was redirected.
///
/// A redirect asks [`HttpRedirectDecide`], proposing
/// [`HttpRedirectDecision::Stop`]: the probe surfaces its redirect, and a
/// host left to the layer sees the 3xx as the response. A host deciding
/// to follow makes the probe send it to the target, its credentials kept
/// only on [`HttpRedirectDecision::FollowWithAuth`]
/// ([`http_redirect_follow`]), [`HTTP_WELL_KNOWN_MAX_REDIRECTS`] times at
/// most: past them, the last redirect comes back unasked.
pub async fn http_well_known<V>(
    io: Io<V>,
    mut params: HttpSendParams,
) -> Result<HttpWellKnownOutput, HttpWellKnownError>
where
    V: Yields<HttpSend> + Yields<HttpRedirectDecide>,
{
    let probe = params.request.url.clone();
    let mut redirects = 0;

    loop {
        let response = http_send(io, params.clone()).await?;

        if redirects < HTTP_WELL_KNOWN_MAX_REDIRECTS {
            let stop = |_: &HttpRedirect| HttpRedirectDecision::Stop;

            if let Some(next) = http_redirect_follow(io, &params, &response, stop).await {
                redirects += 1;
                params = next;
                continue;
            }
        }

        let url = params.request.url;

        let redirect_url = match HttpRedirect::from_response(&url, &response) {
            Some(redirect) => Some(redirect.url),
            None if redirects > 0 => Some(url),
            None => None,
        };

        let same_origin = match &redirect_url {
            Some(url) => http_same_origin(&probe, url),
            None => true,
        };

        return Ok(HttpWellKnownOutput {
            response,
            same_origin,
            redirect_url,
        });
    }
}
