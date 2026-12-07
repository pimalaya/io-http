//! # HTTP/1.1 request head
//!
//! HTTP/1.1 request serialisation onto the wire ([RFC 9112 §3]).
//!
//! [RFC 9112 §3]: https://www.rfc-editor.org/rfc/rfc9112#section-3

use alloc::{format, vec::Vec};

use crate::{
    rfc9110::{
        chars::{CRLF, CRLF_CRLF, SP},
        headers::{HTTP_CONTENT_LENGTH, HTTP_HOST},
        request::{HttpRequest, HttpRequestError},
    },
    rfc9112::version::HTTP_11,
};

impl HttpRequest {
    /// Serialises this request as an HTTP/1.1 message; `Content-Length`
    /// is regenerated from the body and any existing copy is dropped,
    /// and a `Host` is generated from the URL (RFC 9112 §3.2) when the
    /// caller did not set one. Fails on a method, a header name or a
    /// header value that would add a line to the message.
    pub fn to_http_11_vec(&self) -> Result<Vec<u8>, HttpRequestError> {
        let mut bytes = self.to_http_11_head()?;
        bytes.reserve_exact(self.body.len());
        bytes.extend(&self.body);
        Ok(bytes)
    }

    /// Serialises the head of this request as an HTTP/1.1 message, up to
    /// the empty line the body follows, as [`Self::to_http_11_vec`] does.
    pub(crate) fn to_http_11_head(&self) -> Result<Vec<u8>, HttpRequestError> {
        self.validate()?;

        let mut bytes = Vec::new();

        bytes.extend(self.method.as_bytes());
        bytes.push(SP);
        bytes.extend(self.url.path().as_bytes());

        if let Some(q) = self.url.query() {
            bytes.extend(b"?");
            bytes.extend(q.as_bytes());
        }

        bytes.push(SP);
        bytes.extend(HTTP_11.as_bytes());
        bytes.extend(CRLF);

        let has_host = self
            .headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case(HTTP_HOST));
        if !has_host && let Some(host) = self.url.host_str() {
            bytes.extend(HTTP_HOST.as_bytes());
            bytes.extend(b": ");
            bytes.extend(host.as_bytes());
            if let Some(port) = self.url.port() {
                bytes.extend(format!(":{port}").as_bytes());
            }
            bytes.extend(CRLF);
        }

        for (key, val) in &self.headers {
            if key.eq_ignore_ascii_case(HTTP_CONTENT_LENGTH) {
                continue;
            }

            bytes.extend(key.as_bytes());
            bytes.extend(b": ");
            bytes.extend(val.as_bytes());
            bytes.extend(CRLF);
        }

        let body_len = format!("{}", self.body.len());
        bytes.extend(HTTP_CONTENT_LENGTH.as_bytes());
        bytes.extend(b": ");
        bytes.extend(body_len.as_bytes());
        bytes.extend(CRLF_CRLF);

        Ok(bytes)
    }
}
