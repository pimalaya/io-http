//! # Header names
//!
//! Common HTTP header name constants ([RFC 9110 §5]), lowercase.
//!
//! [RFC 9110 §5]: https://www.rfc-editor.org/rfc/rfc9110#section-5

use core::fmt;

use alloc::string::String;

use crate::rfc3986::redact::HttpUrlLog;

/// Header names whose values are redacted in [`core::fmt::Debug`] output.
pub const HTTP_SENSITIVE_HEADERS: &[&str] = &[
    HTTP_AUTHORIZATION,
    HTTP_PROXY_AUTHORIZATION,
    HTTP_COOKIE,
    HTTP_SET_COOKIE,
    HTTP_WWW_AUTHENTICATE,
    HTTP_PROXY_AUTHENTICATE,
];

/// The authorization request header name.
pub const HTTP_AUTHORIZATION: &str = "authorization";
/// The connection header name.
pub const HTTP_CONNECTION: &str = "connection";
/// The content length header name.
pub const HTTP_CONTENT_LENGTH: &str = "content-length";
/// The cookie request header name.
pub const HTTP_COOKIE: &str = "cookie";
/// The host request header name.
pub const HTTP_HOST: &str = "host";
/// The location response header name.
pub const HTTP_LOCATION: &str = "location";
/// The proxy authenticate response header name.
pub const HTTP_PROXY_AUTHENTICATE: &str = "proxy-authenticate";
/// The proxy authorization request header name.
pub const HTTP_PROXY_AUTHORIZATION: &str = "proxy-authorization";
/// The set-cookie response header name.
pub const HTTP_SET_COOKIE: &str = "set-cookie";
/// The transfer encoding header name.
pub const HTTP_TRANSFER_ENCODING: &str = "transfer-encoding";
/// The authenticate response header name.
pub const HTTP_WWW_AUTHENTICATE: &str = "www-authenticate";

/// Debug view of a header list, the values of
/// [`HTTP_SENSITIVE_HEADERS`] redacted, and the userinfo and query values
/// of a [`HTTP_LOCATION`].
pub(crate) struct HttpHeadersDebug<'a>(pub(crate) &'a [(String, String)]);

impl fmt::Debug for HttpHeadersDebug<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let headers = self.0.iter().map(|(name, value)| {
            let sensitive = HTTP_SENSITIVE_HEADERS
                .iter()
                .any(|s| name.eq_ignore_ascii_case(s));

            let value = if sensitive {
                HeaderValueDebug::Redacted
            } else if name.eq_ignore_ascii_case(HTTP_LOCATION) {
                HeaderValueDebug::Location(value)
            } else {
                HeaderValueDebug::Plain(value)
            };

            (name.as_str(), value)
        });

        f.debug_list().entries(headers).finish()
    }
}

/// Debug view of one header value.
enum HeaderValueDebug<'a> {
    /// A value shown as it is.
    Plain(&'a str),
    /// A URL reference, its userinfo and query values redacted.
    Location(&'a str),
    /// A sensitive value, redacted whole.
    Redacted,
}

impl fmt::Debug for HeaderValueDebug<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Plain(value) => fmt::Debug::fmt(value, f),
            Self::Location(value) => fmt::Debug::fmt(&HttpUrlLog(value), f),
            Self::Redacted => fmt::Debug::fmt("[REDACTED]", f),
        }
    }
}
