//! I/O-free coroutine for `.well-known` URI discovery ([RFC 8615]).
//! Asks [`HttpSend`] and surfaces the resolved redirect URL as part of
//! the terminal output.
//!
//! [RFC 8615]: https://www.rfc-editor.org/rfc/rfc8615

use core::fmt;

use alloc::{format, string::String};

use io_free::{io::Io, vocab::Yields};
use thiserror::Error;
use url::{ParseError, Url};

use crate::{
    coroutine::{HttpSend, HttpSendError, HttpSendParams, http_send},
    rfc3986::redact::UrlDebug,
    rfc9110::{request::HttpRequest, response::HttpResponse, send::HttpRedirect},
};

/// Failure causes during the HTTP well-known discovery flow.
#[derive(Debug, Error)]
pub enum HttpWellKnownError {
    /// The base URL could not be parsed.
    #[error("HTTP well-known failed: invalid base URL `{1}`")]
    InvalidBaseUrl(#[source] ParseError, String),
    /// The exchange failed.
    #[error("HTTP well-known failed: {0}")]
    Send(#[from] HttpSendError),
}

/// Terminal output of [`http_well_known`]; `redirect_url` is `Some` only
/// on 3xx with a parseable `Location`.
///
/// Its [`Debug`](fmt::Debug) redacts the redirect URL's userinfo and
/// query values.
pub struct HttpWellKnownOutput {
    /// The response to the well-known probe.
    pub response: HttpResponse,
    /// `false` when the redirect crosses scheme/host/port; do not
    /// forward credentials without user consent.
    pub same_origin: bool,
    /// The resolved redirect target, when the probe was redirected.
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
pub async fn http_well_known<V: Yields<HttpSend>>(
    io: Io<V>,
    params: HttpSendParams,
) -> Result<HttpWellKnownOutput, HttpWellKnownError> {
    let url = params.request.url.clone();
    let response = http_send(io, params).await?;

    let output = match HttpRedirect::from_response(&url, &response) {
        Some(HttpRedirect { url, same_origin }) => HttpWellKnownOutput {
            response,
            same_origin,
            redirect_url: Some(url),
        },
        None => HttpWellKnownOutput {
            response,
            same_origin: true,
            redirect_url: None,
        },
    };

    Ok(output)
}

#[cfg(test)]
mod tests {
    use core::pin::pin;

    use io_free::net::{Net, NetEndpoint};

    use crate::{
        coroutine::Http,
        layer::{HttpLayer, http_layer},
        rfc8615::well_known::*,
        rfc9112::send::Http11SendError,
        script::{HANDLE, Step, script},
    };

    /// Probes the CalDAV well-known URI of `http://example.com` through
    /// the layer, the server answering `reply`.
    fn probe(reply: &[u8], closed: bool) -> Result<HttpWellKnownOutput, HttpWellKnownError> {
        let request = http_well_known_request("http://example.com", "caldav").unwrap();
        let io = Io::<Http>::new();
        let inner = pin!(http_well_known(io, HttpSendParams::new(request)));
        let mut layer = HttpLayer::default();

        let connect = NetEndpoint::Tcp {
            host: "example.com".into(),
            port: 80,
        };

        let mut steps = alloc::vec![Step::Connect(connect), Step::AnyWrite, Step::Read(reply)];

        if closed {
            steps.push(Step::Close(HANDLE));
        }

        script(http_layer(Io::<Net>::new(), inner, &mut layer), &steps).output
    }

    #[test]
    fn prepare_request_sets_well_known_path() {
        let req = http_well_known_request("http://example.com", "caldav").unwrap();
        assert_eq!(req.url.path(), "/.well-known/caldav");
    }

    #[test]
    fn prepare_request_preserves_scheme_and_host() {
        let req = http_well_known_request("https://example.com", "carddav").unwrap();
        assert_eq!(req.url.scheme(), "https");
        assert_eq!(req.url.host_str(), Some("example.com"));
    }

    #[test]
    fn prepare_request_preserves_port() {
        let req = http_well_known_request("http://example.com:8080", "oauth").unwrap();
        assert_eq!(req.url.port(), Some(8080));
    }

    #[test]
    fn prepare_request_rejects_invalid_url() {
        let err = http_well_known_request("not a url", "caldav").unwrap_err();
        let HttpWellKnownError::InvalidBaseUrl(_, base) = err else {
            panic!("expected InvalidBaseUrl, got {err:?}");
        };
        assert_eq!(base, "not a url");
    }

    #[test]
    fn redirect_surfaces_redirect_url() {
        let reply =
            b"HTTP/1.1 301 Moved Permanently\r\nLocation: /caldav\r\nContent-Length: 0\r\n\r\n";
        let out = probe(reply, false).unwrap();
        let url = out.redirect_url.expect("redirect URL should be set");
        assert_eq!(url.path(), "/caldav");
        assert!(out.same_origin);
    }

    #[test]
    fn non_redirect_completes_without_redirect_url() {
        let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";
        let out = probe(reply, false).unwrap();
        assert!(out.redirect_url.is_none());
        assert_eq!(*out.response.status, 200);
    }

    #[test]
    fn parse_error_propagates_as_send_failure() {
        let reply = b"HTTP/1.1 200 OK\r\nContent-Length: notanumber\r\n\r\n";
        let err = probe(reply, true).unwrap_err();
        assert!(
            matches!(
                err,
                HttpWellKnownError::Send(HttpSendError::Send(
                    Http11SendError::InvalidContentLength(_)
                ))
            ),
            "expected Send(InvalidContentLength), got {err:?}",
        );
    }

    /// A probe redirected to a URL holding a password and a token prints
    /// neither.
    #[test]
    fn debug_redacts_the_redirect_userinfo_and_query() {
        let reply = b"HTTP/1.1 302 Found\r\n\
                      Location: https://alice:hunter2@other.example.com/x?token=s3cr3t\r\n\
                      Content-Length: 0\r\n\r\n";
        let out = probe(reply, false).unwrap();
        assert_eq!(
            out.redirect_url.as_ref().unwrap().password(),
            Some("hunter2")
        );

        let debug = alloc::format!("{out:?}");
        assert!(!debug.contains("hunter2"), "{debug}");
        assert!(!debug.contains("s3cr3t"), "{debug}");
        assert!(debug.contains("other.example.com/x"), "{debug}");
    }
}
