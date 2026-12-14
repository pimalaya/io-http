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

#[cfg(all(test, feature = "url"))]
mod tests {
    use alloc::{format, string::String};

    use url::Url;

    use crate::rfc9110::request::HttpRequest;

    fn serialize(req: &HttpRequest) -> String {
        String::from_utf8(req.to_http_11_vec().unwrap()).unwrap()
    }

    #[test]
    fn host_generated_from_url() {
        let req = HttpRequest::get(Url::parse("https://example.com/x").unwrap());
        assert!(serialize(&req).contains("host: example.com\r\n"));
    }

    #[test]
    fn host_keeps_non_default_port() {
        let req = HttpRequest::get(Url::parse("https://example.com:8843/").unwrap());
        assert!(serialize(&req).contains("host: example.com:8843\r\n"));
    }

    #[test]
    fn host_omits_default_port() {
        let req = HttpRequest::get(Url::parse("https://example.com:443/").unwrap());
        assert!(serialize(&req).contains("host: example.com\r\n"));
    }

    #[test]
    fn host_not_duplicated_when_set_by_caller() {
        let req = HttpRequest::get(Url::parse("https://example.com/").unwrap())
            .header("Host", "override.example");
        let message = serialize(&req);
        assert!(message.contains("Host: override.example\r\n"));
        assert!(!message.contains("host: example.com\r\n"));
    }

    #[test]
    fn no_char_adds_a_line_to_the_head() {
        let request = || {
            let url = Url::parse("https://example.com/").unwrap();
            HttpRequest::get(url).header("X-A", "1")
        };

        let line_ends = |bytes: &[u8]| bytes.iter().filter(|b| b"\r\n".contains(b)).count();
        let expected = line_ends(&request().to_http_11_vec().unwrap());

        for c in (0..=0xFFu8).map(char::from) {
            let mut method = request();
            method.method = format!("GE{c}T");
            let name = request().header(format!("X-{c}B"), "1");
            let value = request().header("X-B", format!("1{c}"));

            for (request, added) in [(method, 0), (name, 2), (value, 2)] {
                if let Ok(bytes) = request.to_http_11_vec() {
                    assert_eq!(line_ends(&bytes), expected + added, "{c:?}");
                }
            }
        }
    }

    #[test]
    fn request_head_of_tokens_is_written() {
        let mut req = HttpRequest::get(Url::parse("http://example.com/").unwrap());
        req.method = "M-SEARCH".into();
        let req = req
            .header("X-!#$%&'*+-.^_`|~9", "a\tb \u{e9}")
            .header("Empty", "");
        let head = serialize(&req);

        assert!(head.starts_with("M-SEARCH / HTTP/1.1\r\n"));
        assert!(head.contains("\r\nX-!#$%&'*+-.^_`|~9: a\tb \u{e9}\r\nEmpty: \r\n"));
    }
}
