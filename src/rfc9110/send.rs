//! # Exchange options and output
//!
//! Shared options and output of the HTTP/1.0 and HTTP/1.1 exchanges.
//!
//! Both [`http10_send`] and [`http11_send`] take [`HttpSendOptions`] and
//! complete with [`HttpSendOutput`]. A 3xx response is an output like any
//! other: [`HttpRedirect::from_response`] tells where it points, and the
//! caller decides whether to go there.
//!
//! [`http10_send`]: crate::rfc1945::send::http10_send
//! [`http11_send`]: crate::rfc9112::send::http11_send

use core::fmt;

use url::Url;

use crate::{
    rfc3986::redact::UrlDebug,
    rfc9110::{headers::HTTP_LOCATION, response::HttpResponse},
    rfc9112::read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN,
};

/// Default maximum size in bytes of a buffered response body: 256 MiB.
///
/// Generous enough for large attachments and exports, small enough
/// that a hostile or broken server cannot exhaust memory. Callers
/// expecting bigger bodies raise the `max_body_len` of the exchange
/// they run, or stream the body.
pub const HTTP_DEFAULT_MAX_BODY_LEN: usize = 256 * 1024 * 1024;

/// The limits of one exchange.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HttpSendOptions {
    /// Maximum size in bytes of the response head, and of the trailer
    /// section of a chunked body. Defaults to
    /// [`HTTP_DEFAULT_MAX_HEADERS_LEN`].
    pub max_headers_len: usize,
    /// Maximum size in bytes of the response body, whatever its framing
    /// (fixed-length, chunked or read-to-EOF). Defaults to
    /// [`HTTP_DEFAULT_MAX_BODY_LEN`].
    pub max_body_len: usize,
}

impl Default for HttpSendOptions {
    fn default() -> Self {
        Self {
            max_headers_len: HTTP_DEFAULT_MAX_HEADERS_LEN,
            max_body_len: HTTP_DEFAULT_MAX_BODY_LEN,
        }
    }
}

/// Terminal output of a successful HTTP request-response exchange.
///
/// The bytes past the response stay in the host's read buffer.
#[derive(Clone, Debug)]
pub struct HttpSendOutput {
    /// The parsed response, body included.
    pub response: HttpResponse,
    /// Whether the server signalled the connection can be reused.
    pub keep_alive: bool,
}

/// Where a 3xx response points, resolved against the request URL.
///
/// Its [`Debug`](fmt::Debug) redacts the target's userinfo and query
/// values, which a server may fill with credentials or tokens.
#[derive(Clone, Eq, PartialEq)]
pub struct HttpRedirect {
    /// The redirect target.
    pub url: Url,
    /// `false` when the target crosses scheme, host or port: do not
    /// forward credentials without user consent (RFC 9110 §15.4).
    pub same_origin: bool,
}

impl HttpRedirect {
    /// The redirect `response` asks, `None` unless its status redirects
    /// (301, 302, 303, 307 or 308, RFC 9110 §15.4) and it carries a
    /// location that resolves against `request_url`.
    ///
    /// A 300 leaves the choice to the user, a 304 points to the cached
    /// response and a 305 is deprecated: none of them redirects, whatever
    /// location it carries.
    pub fn from_response(request_url: &Url, response: &HttpResponse) -> Option<Self> {
        if !matches!(*response.status, 301 | 302 | 303 | 307 | 308) {
            return None;
        }

        let url = request_url.join(response.header(HTTP_LOCATION)?).ok()?;

        Some(Self {
            same_origin: http_same_origin(request_url, &url),
            url,
        })
    }
}

impl fmt::Debug for HttpRedirect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRedirect")
            .field("url", &UrlDebug(&self.url))
            .field("same_origin", &self.same_origin)
            .finish()
    }
}

/// Whether `a` and `b` share their scheme, host and port.
pub(crate) fn http_same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme() && a.host() == b.host() && a.port() == b.port()
}

#[cfg(all(test, feature = "client"))]
mod tests {
    use alloc::{format, vec, vec::Vec};

    use url::Url;

    use crate::rfc9110::{response::HttpResponse, send::*, status::HttpStatusCode};

    /// A redirect to a URL holding a password and a token prints neither.
    #[test]
    fn debug_redacts_the_redirect_userinfo_and_query() {
        let location = "https://alice:hunter2@other.example.com/x?token=s3cr3t";
        let response = HttpResponse {
            status: HttpStatusCode(302),
            version: "HTTP/1.1".into(),
            headers: vec![("Location".into(), location.into())],
            body: Vec::new(),
        };

        let request_url = Url::parse("https://example.com/").unwrap();
        let redirect = HttpRedirect::from_response(&request_url, &response).unwrap();
        assert_eq!(redirect.url.as_str(), location);

        let debug = format!("{redirect:?}");
        assert!(!debug.contains("hunter2"), "{debug}");
        assert!(!debug.contains("s3cr3t"), "{debug}");
        assert!(debug.contains("other.example.com/x"), "{debug}");
    }

    fn url() -> Url {
        Url::parse("http://example.com/").unwrap()
    }

    fn response(status: u16, location: Option<&str>) -> HttpResponse {
        HttpResponse {
            status: HttpStatusCode(status),
            version: "HTTP/1.1".into(),
            headers: location
                .map(|l| vec![("Location".into(), l.into())])
                .unwrap_or_default(),
            body: Vec::new(),
        }
    }

    #[test]
    fn redirect_points_to_its_location() {
        let response = response(301, Some("http://example.com/new"));
        let redirect = HttpRedirect::from_response(&url(), &response).unwrap();
        assert_eq!(redirect.url.as_str(), "http://example.com/new");
    }

    #[test]
    fn redirect_same_origin() {
        let response = response(302, Some("http://example.com/other"));
        let redirect = HttpRedirect::from_response(&url(), &response).unwrap();
        assert!(redirect.same_origin);
    }

    #[test]
    fn redirect_cross_origin_different_host() {
        let response = response(302, Some("http://other.com/"));
        let redirect = HttpRedirect::from_response(&url(), &response).unwrap();
        assert!(!redirect.same_origin);
    }

    #[test]
    fn redirect_cross_origin_different_scheme() {
        let response = response(302, Some("https://example.com/"));
        let redirect = HttpRedirect::from_response(&url(), &response).unwrap();
        assert!(!redirect.same_origin);
    }

    #[test]
    fn redirect_without_location_is_none() {
        let response = response(301, None);
        assert!(HttpRedirect::from_response(&url(), &response).is_none());
    }

    /// Only 301, 302, 303, 307 and 308 redirect: a 300, 304 or 305 carrying
    /// a location does not.
    #[test]
    fn redirect_only_from_redirect_statuses() {
        for status in [300, 301, 302, 303, 304, 305, 306, 307, 308] {
            let response = response(status, Some("/x"));
            let redirect = HttpRedirect::from_response(&url(), &response);
            let expected = matches!(status, 301 | 302 | 303 | 307 | 308);
            assert_eq!(redirect.is_some(), expected, "status {status}");
        }
    }
}
