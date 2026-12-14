//! # HTTP request
//!
//! HTTP request type ([RFC 9110 §9]).
//!
//! [RFC 9110 §9]: https://www.rfc-editor.org/rfc/rfc9110#section-9

use core::{error::Error, fmt};

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use url::Url;

use crate::{
    rfc3986::redact::UrlDebug,
    rfc9110::headers::{HTTP_TRANSFER_ENCODING, HttpHeadersDebug},
};

/// Failure causes when serialising an [`HttpRequest`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HttpRequestError {
    /// The method is not a token.
    InvalidMethod(String),
    /// A header name is not a token.
    InvalidHeaderName(String),
    /// The value of the named header holds a CR, a LF or a NUL.
    InvalidHeaderValue(String),
    /// The request sets a transfer encoding, when its body is always
    /// sent with its content length.
    UnsupportedTransferEncoding,
}

impl fmt::Display for HttpRequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMethod(method) => {
                write!(
                    f,
                    "HTTP serialize request failed: invalid method {method:?}"
                )
            }
            Self::InvalidHeaderName(name) => {
                write!(
                    f,
                    "HTTP serialize request failed: invalid header name {name:?}"
                )
            }
            Self::InvalidHeaderValue(name) => {
                write!(
                    f,
                    "HTTP serialize request failed: invalid value for header `{name}`"
                )
            }
            Self::UnsupportedTransferEncoding => {
                f.write_str("HTTP serialize request failed: transfer encoding not supported")
            }
        }
    }
}

impl Error for HttpRequestError {}

/// An outgoing HTTP request.
#[derive(Clone)]
pub struct HttpRequest {
    /// The request method, uppercase.
    pub method: String,
    /// The request URL; scheme, host and port drive the connection,
    /// path and query go on the request line.
    pub url: Url,
    /// The request headers, in order, case preserved.
    pub headers: Vec<(String, String)>,
    /// The request body; its length drives the generated content
    /// length header.
    pub body: Vec<u8>,
}

impl HttpRequest {
    /// Builds a new GET request to the given URL.
    pub fn get(url: Url) -> Self {
        Self {
            method: "GET".into(),
            url,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// Appends a header.
    pub fn header(mut self, name: impl ToString, value: impl ToString) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    /// Sets the request body.
    pub fn body(mut self, body: Vec<u8>) -> Self {
        self.body = body;
        self
    }

    /// Checks that nothing in the head can add a line to the message:
    /// method and header names are tokens, values hold no line break.
    ///
    /// Refs: <https://www.rfc-editor.org/rfc/rfc9110#section-5.5>
    pub(crate) fn validate(&self) -> Result<(), HttpRequestError> {
        if !is_token(&self.method) {
            return Err(HttpRequestError::InvalidMethod(self.method.clone()));
        }

        for (name, value) in &self.headers {
            if !is_token(name) {
                return Err(HttpRequestError::InvalidHeaderName(name.clone()));
            }

            if value
                .bytes()
                .any(|b| (b == b'\r') | (b == b'\n') | (b == 0))
            {
                return Err(HttpRequestError::InvalidHeaderValue(name.clone()));
            }

            if name.eq_ignore_ascii_case(HTTP_TRANSFER_ENCODING) {
                return Err(HttpRequestError::UnsupportedTransferEncoding);
            }
        }

        Ok(())
    }
}

impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("url", &UrlDebug(&self.url))
            .field("headers", &HttpHeadersDebug(&self.headers))
            .field("body", &format_args!("[{} bytes]", self.body.len()))
            .finish()
    }
}

/// Whether `s` is a token.
///
/// Refs: <https://www.rfc-editor.org/rfc/rfc9110#section-5.6.2>
fn is_token(s: &str) -> bool {
    let is_tchar = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
    !s.is_empty() && s.bytes().all(is_tchar)
}

#[cfg(all(test, feature = "url"))]
mod tests {
    use alloc::format;

    use url::Url;

    use crate::rfc9110::request::*;

    #[test]
    fn get_method_and_empty_body() {
        let url = Url::parse("http://example.com/path").unwrap();
        let req = HttpRequest::get(url);
        assert_eq!(req.method, "GET");
        assert!(req.body.is_empty());
        assert!(req.headers.is_empty());
    }

    #[test]
    fn header_appended() {
        let url = Url::parse("http://example.com/").unwrap();
        let req = HttpRequest::get(url)
            .header("Host", "example.com")
            .header("Accept", "text/html");
        assert_eq!(req.headers.len(), 2);
        assert_eq!(req.headers[0], ("Host".into(), "example.com".into()));
        assert_eq!(req.headers[1], ("Accept".into(), "text/html".into()));
    }

    #[test]
    fn body_replaces() {
        let url = Url::parse("http://example.com/").unwrap();
        let req = HttpRequest::get(url).body(b"hello".to_vec());
        assert_eq!(req.body, b"hello");
    }

    #[test]
    fn debug_redacts_sensitive_headers() {
        let url = Url::parse("http://example.com/").unwrap();
        let req = HttpRequest::get(url)
            .header("Host", "example.com")
            .header("Authorization", "Bearer secret-token")
            .header("Cookie", "session=abc123");
        let debug = format!("{req:?}");
        assert!(debug.contains("[REDACTED]"), "expected redaction marker");
        assert!(
            !debug.contains("secret-token"),
            "token must not appear in debug"
        );
        assert!(
            !debug.contains("abc123"),
            "cookie value must not appear in debug"
        );
        assert!(
            debug.contains("example.com"),
            "non-sensitive header value must appear"
        );
    }

    #[test]
    fn debug_redacts_url_userinfo_and_query_values() {
        let url = "https://user:pw@example.com:8443/a/b?token=abc123&page=2&bare#frag";
        let req = HttpRequest::get(Url::parse(url).unwrap());
        let debug = format!("{req:?}");

        let url = "https://[REDACTED]@example.com:8443/a/b\
                   ?token=[REDACTED]&page=[REDACTED]&[REDACTED]";
        assert!(debug.contains(&format!("url: \"{url}\",")), "got {debug}");
    }

    #[test]
    fn debug_keeps_url_without_secrets() {
        let req = HttpRequest::get(Url::parse("http://example.com/a/b").unwrap());
        let debug = format!("{req:?}");

        assert!(
            debug.contains("url: \"http://example.com/a/b\","),
            "got {debug}"
        );
    }

    fn with(method: &str, headers: &[(&str, &str)]) -> HttpRequest {
        let mut request = HttpRequest::get(Url::parse("http://example.com/").unwrap());
        request.method = method.into();

        for (name, value) in headers {
            request = request.header(name, value);
        }

        request
    }

    #[test]
    fn validate_refuses_a_header_name_not_token() {
        for name in ["", "X A", "X-A:", "X-A\r\nX-Injected", "X-\u{e9}"] {
            match with("GET", &[(name, "1")]).validate() {
                Err(HttpRequestError::InvalidHeaderName(got)) => assert_eq!(got, name),
                other => panic!("expected InvalidHeaderName for {name:?}, got: {other:?}"),
            }
        }
    }

    #[test]
    fn validate_refuses_a_method_not_token() {
        for method in ["", "GET /x HTTP/1.1\r\nX-Injected: 2\r\n\r\nGET", "G ET"] {
            match with(method, &[]).validate() {
                Err(HttpRequestError::InvalidMethod(got)) => assert_eq!(got, method),
                other => panic!("expected InvalidMethod for {method:?}, got: {other:?}"),
            }
        }
    }

    #[test]
    fn validate_refuses_a_request_transfer_encoding() {
        let request = with("POST", &[("Transfer-Encoding", "chunked")]);

        match request.validate() {
            Err(HttpRequestError::UnsupportedTransferEncoding) => {}
            other => panic!("expected UnsupportedTransferEncoding, got: {other:?}"),
        }
    }
}
