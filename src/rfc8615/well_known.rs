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

#[cfg(test)]
mod tests {
    use core::{
        pin::{Pin, pin},
        time::Duration,
    };

    use alloc::{vec, vec::Vec};

    use io_free::{
        buffer::ReadBufferNone,
        net::{Net, NetEndpoint},
        pump::{Pump, PumpState},
    };

    use crate::{
        coroutine::{Http, HttpOutput, HttpRedirectDecideParams, HttpYield},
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

    /// A base URL that does not parse may still hold a password: its error
    /// prints it redacted.
    #[test]
    fn invalid_base_url_error_hides_its_password() {
        let base = "https://alice:hunter2@exa mple.com/";
        let err = http_well_known_request(base, "caldav").unwrap_err();

        let display = alloc::format!("{err}");
        let debug = alloc::format!("{err:?}");

        assert!(!display.contains("hunter2"), "{display}");
        assert!(!debug.contains("hunter2"), "{debug}");
        assert!(matches!(err, HttpWellKnownError::InvalidBaseUrl(_, b) if b == base));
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

    fn tcp(host: &str) -> Step<'static> {
        let host = host.into();
        Step::Connect(NetEndpoint::Tcp { host, port: 80 })
    }

    /// The layer finding an idle connection alive before reusing it.
    fn alive() -> Step<'static> {
        Step::TimedOut(Some(Duration::ZERO))
    }

    /// A host answering every request of `inner` with `layer` but the
    /// redirects to decide, which it decides itself with `decision`,
    /// keeping them in `asked`.
    async fn deciding<F: Future + ?Sized>(
        inner: Pin<&mut F>,
        layer: &mut HttpLayer,
        decision: HttpRedirectDecision,
        asked: &mut Vec<HttpRedirectDecideParams>,
    ) -> F::Output {
        let mut pump = Pump::<Http, _, _>::new(inner, ReadBufferNone::default());

        loop {
            match pump.resume() {
                PumpState::Yielded {
                    request: HttpYield::RedirectDecide(params),
                    answer,
                } => {
                    asked.push(params);
                    answer.reply(HttpOutput::RedirectDecide(decision));
                }
                PumpState::Yielded { request, answer } => {
                    let reply = layer.answer(Io::<Net>::new(), request).await;
                    answer.reply(reply);
                }
                PumpState::Complete(output) => break output,
            }
        }
    }

    /// What a probe of `http://example.com` carrying credentials gave,
    /// its host deciding every redirect with `decision`.
    struct Decided {
        output: Result<HttpWellKnownOutput, HttpWellKnownError>,
        asked: Vec<HttpRedirectDecideParams>,
        written: String,
    }

    fn probe_deciding(decision: HttpRedirectDecision, steps: &[Step<'_>]) -> Decided {
        let request = http_well_known_request("http://example.com", "caldav")
            .unwrap()
            .header("Authorization", "Bearer s3cr3t")
            .header("Cookie", "sid=abc123")
            .header("Accept", "*/*");

        let mut layer = HttpLayer::default();
        let mut asked = Vec::new();

        let inner = pin!(http_well_known(
            Io::<Http>::new(),
            HttpSendParams::new(request)
        ));
        let host = deciding(inner, &mut layer, decision, &mut asked);
        let run = script(host, steps);

        Decided {
            output: run.output,
            asked,
            written: String::from_utf8(run.written).unwrap(),
        }
    }

    const FOUND_SAME: &[u8] = b"HTTP/1.1 301 Moved Permanently\r\n\
                                Location: /dav/\r\nContent-Length: 0\r\n\r\n";
    const FOUND_OTHER: &[u8] = b"HTTP/1.1 302 Found\r\n\
                                 Location: http://other.example/dav/\r\n\
                                 Content-Length: 0\r\n\r\n";
    const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";

    /// Left to the layer, a probe proposing to stop surfaces its redirect
    /// as it always did: the proposal is the decision.
    #[test]
    fn layer_answers_the_probe_with_its_proposal() {
        let steps = [tcp("example.com"), Step::AnyWrite, Step::Read(FOUND_SAME)];
        let request = http_well_known_request("http://example.com", "caldav").unwrap();
        let inner = pin!(http_well_known(
            Io::<Http>::new(),
            HttpSendParams::new(request)
        ));
        let mut layer = HttpLayer::default();
        let run = script(http_layer(Io::<Net>::new(), inner, &mut layer), &steps);

        let out = run.output.unwrap();
        assert_eq!(*out.response.status, 301);
        assert_eq!(out.redirect_url.unwrap().path(), "/dav/");
    }

    /// A host deciding to follow with the credentials makes the probe send
    /// them to the target, its `Host` taken from the target.
    #[test]
    fn host_following_with_auth_sends_the_credentials() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(FOUND_SAME),
            alive(),
            Step::AnyWrite,
            Step::Read(OK),
        ];

        let run = probe_deciding(HttpRedirectDecision::FollowWithAuth, &steps);
        let out = run.output.unwrap();

        assert_eq!(*out.response.status, 200);
        assert_eq!(out.redirect_url.unwrap().path(), "/dav/");
        assert!(out.same_origin);

        assert_eq!(run.asked.len(), 1);
        assert_eq!(run.asked[0].proposed, HttpRedirectDecision::Stop);
        assert_eq!(run.asked[0].method, "GET");
        assert_eq!(run.asked[0].to.as_str(), "http://example.com/dav/");
        assert!(run.asked[0].same_origin);

        let (first, next) = run.written.split_once("GET /dav/ ").unwrap();
        assert!(first.contains("Authorization: Bearer s3cr3t"), "{first}");
        assert!(next.contains("Authorization: Bearer s3cr3t"), "{next}");
        assert!(next.contains("Cookie: sid=abc123"), "{next}");
        assert!(next.contains("Accept: */*"), "{next}");
    }

    /// A host deciding to follow without the credentials makes the probe
    /// drop them, and only them, from the next request.
    #[test]
    fn host_following_without_auth_drops_the_credentials() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(FOUND_OTHER),
            tcp("other.example"),
            Step::AnyWrite,
            Step::Read(OK),
        ];

        let run = probe_deciding(HttpRedirectDecision::FollowWithoutAuth, &steps);
        let out = run.output.unwrap();

        assert_eq!(*out.response.status, 200);
        assert_eq!(
            out.redirect_url.unwrap().as_str(),
            "http://other.example/dav/"
        );
        assert!(!out.same_origin);
        assert!(!run.asked[0].same_origin);

        let (first, next) = run.written.split_once("GET /dav/ ").unwrap();
        assert!(first.contains("Authorization: Bearer s3cr3t"), "{first}");
        assert!(!next.contains("Authorization"), "{next}");
        assert!(!next.contains("Cookie"), "{next}");
        assert!(next.contains("Accept: */*"), "{next}");
        assert!(next.contains("host: other.example"), "{next}");
    }

    /// The probe follows five redirects at most, its host deciding to
    /// follow every one: the sixth comes back unasked.
    #[test]
    fn redirects_bounded_whatever_the_host_decides() {
        let mut steps = vec![tcp("example.com"), Step::AnyWrite, Step::Read(FOUND_SAME)];

        for _ in 0..HTTP_WELL_KNOWN_MAX_REDIRECTS {
            steps.extend([alive(), Step::AnyWrite, Step::Read(FOUND_SAME)]);
        }

        let run = probe_deciding(HttpRedirectDecision::FollowWithAuth, &steps);
        let out = run.output.unwrap();

        assert_eq!(run.asked.len(), HTTP_WELL_KNOWN_MAX_REDIRECTS);
        assert_eq!(*out.response.status, 301);
        assert_eq!(out.redirect_url.unwrap().path(), "/dav/");
    }
}
