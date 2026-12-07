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
