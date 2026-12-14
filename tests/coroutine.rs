//! # Coroutine requests
//!
//! The `Http` vocabulary as an API coroutine and its host see it: the
//! requests forwarded by a layer, a host failing an exchange, the redirects
//! a coroutine asks to decide, the well-known probe, and the error chains.

#![cfg(feature = "client")]

extern crate alloc;

mod scripted;

use core::{
    error::Error,
    fmt,
    pin::{Pin, pin},
};

use alloc::{sync::Arc, vec};

use io_free::{
    buffer::ReadBufferNone,
    io::Io,
    pump::{Pump, PumpState},
    vocab,
};
use io_http::{
    coroutine::*,
    rfc9110::{request::HttpRequest, response::HttpResponse, status::HttpStatusCode},
};
use io_net::{NetError, connect::NetProfile};
use url::Url;

#[derive(Debug)]
struct PlatformError;

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("platform failure")
    }
}

impl Error for PlatformError {}

vocab! {
    Outer, OuterYield, OuterOutput {
        Send(HttpSend),
        StreamOpen(HttpStreamOpen),
        StreamRead(HttpStreamRead),
        StreamClose(HttpStreamClose),
        RedirectDecide(HttpRedirectDecide),
    }
}

fn params() -> HttpSendParams {
    HttpSendParams::new(HttpRequest::get(Url::parse("http://example.com/").unwrap()))
}

fn ok() -> HttpResponse {
    HttpResponse {
        status: HttpStatusCode(204),
        version: "HTTP/1.1".into(),
        headers: Vec::new(),
        body: Vec::new(),
    }
}

/// A redirect from `http://example.com/` to `to`, proposing
/// `proposed`.
fn decide(to: &str, proposed: HttpRedirectDecision) -> HttpRedirectDecideParams {
    HttpRedirectDecideParams {
        status: HttpStatusCode(302),
        method: "GET".into(),
        from: Url::parse("http://example.com/").unwrap(),
        to: Url::parse(to).unwrap(),
        same_origin: false,
        proposed,
    }
}

/// A layer passing every request of `inner` down to [`Outer`].
async fn relay<F: Future + ?Sized>(inner: Pin<&mut F>) -> F::Output {
    let mut pump = Pump::<Http, _, _>::new(inner, ReadBufferNone::default());

    loop {
        match pump.resume() {
            PumpState::Yielded { request, answer } => {
                request.forward(Io::<Outer>::new(), answer).await
            }
            PumpState::Complete(output) => break output,
        }
    }
}

#[test]
fn a_layer_forwards_the_http_requests_as_they_are() {
    let inner = pin!(async {
        let io = Io::<Http>::new();
        let sent = http_send(io, params()).await;
        let head = http_stream_open(io, params()).await;
        let piece = http_stream_read(io, HttpStream(7)).await;
        let closed = http_stream_close(io, HttpStream(7)).await;
        let proposed = HttpRedirectDecision::Stop;
        let decided = http_redirect_decide(io, decide("http://other.example/", proposed));
        (sent, head, piece, closed, decided.await)
    });

    let coroutine = pin!(relay(inner));
    let mut pump = Pump::<Outer, _, _>::new(coroutine, ReadBufferNone::default());

    let (sent, head, piece, closed, decided) = loop {
        match pump.resume() {
            PumpState::Yielded { request, answer } => match request {
                OuterYield::Send(params) => {
                    assert_eq!(params.request.url.as_str(), "http://example.com/");
                    answer.reply(OuterOutput::Send(Ok(ok())))
                }
                OuterYield::StreamOpen(_) => {
                    let stream = HttpStream(7);
                    let head = HttpStreamHead {
                        stream,
                        response: ok(),
                    };
                    answer.reply(OuterOutput::StreamOpen(Ok(head)))
                }
                OuterYield::StreamRead(stream) => {
                    assert_eq!(stream, HttpStream(7));
                    answer.reply(OuterOutput::StreamRead(Ok(Some(b"piece".to_vec()))))
                }
                OuterYield::StreamClose(_) => answer.reply(OuterOutput::StreamClose(Ok(()))),
                OuterYield::RedirectDecide(params) => {
                    assert_eq!(params.to.as_str(), "http://other.example/");
                    let decision = HttpRedirectDecision::FollowWithAuth;
                    answer.reply(OuterOutput::RedirectDecide(decision))
                }
            },
            PumpState::Complete(output) => break output,
        }
    };

    assert_eq!(*sent.unwrap().status, 204);
    assert_eq!(head.unwrap().stream, HttpStream(7));
    assert_eq!(piece.unwrap().as_deref(), Some(&b"piece"[..]));
    closed.unwrap();
    assert_eq!(decided, HttpRedirectDecision::FollowWithAuth);
}

#[test]
fn a_host_fails_an_exchange_with_its_own_error() {
    let coroutine = pin!(http_send(Io::<Http>::new(), params()));
    let mut pump = Pump::<Http, _, _>::new(coroutine, ReadBufferNone::default());

    let sent = loop {
        match pump.resume() {
            PumpState::Yielded { answer, .. } => {
                answer.fail::<HttpSend>(NetError::Failed(Arc::new(PlatformError)))
            }
            PumpState::Complete(output) => break output,
        }
    };

    let Err(HttpSendError::Net(NetError::Failed(err))) = sent else {
        panic!("expected the host's failure, got {sent:?}");
    };

    assert!(err.downcast_ref::<PlatformError>().is_some());
}
/// A request to `url` with `method`, carrying credentials and a `Host`
/// of its own.
fn sent(method: &str, url: &str) -> HttpSendParams {
    let mut request = HttpRequest::get(Url::parse(url).unwrap())
        .header("Host", "example.com")
        .header("Authorization", "Bearer s3cr3t")
        .header("cookie", "sid=abc123")
        .header("Accept", "*/*");

    request.method = method.into();

    let mut params = HttpSendParams::new(request);
    params.profile = NetProfile(2);
    params.max_body_len = 7;
    params
}

fn redirect(status: u16, location: &str) -> HttpResponse {
    HttpResponse {
        status: HttpStatusCode(status),
        version: "HTTP/1.1".into(),
        headers: vec![("location".into(), location.into())],
        body: Vec::new(),
    }
}

/// Runs [`http_redirect_follow`] for `sent` and `response`, proposing
/// `proposed`, the host deciding with `decision`; gives the next
/// exchange and what the host was asked.
fn follow(
    sent: &HttpSendParams,
    response: &HttpResponse,
    proposed: HttpRedirectDecision,
    decision: HttpRedirectDecision,
) -> (Option<HttpSendParams>, Vec<HttpRedirectDecideParams>) {
    let io = Io::<Http>::new();
    let coroutine = pin!(http_redirect_follow(io, sent, response, |_| proposed));
    let mut pump = Pump::<Http, _, _>::new(coroutine, ReadBufferNone::default());
    let mut asked = Vec::new();

    loop {
        match pump.resume() {
            PumpState::Yielded {
                request: HttpYield::RedirectDecide(params),
                answer,
            } => {
                asked.push(params);
                answer.reply(HttpOutput::RedirectDecide(decision));
            }
            PumpState::Yielded { .. } => panic!("only a redirect to decide is asked"),
            PumpState::Complete(next) => break (next, asked),
        }
    }
}

fn header<'a>(params: &'a HttpSendParams, name: &str) -> Option<&'a str> {
    let headers = &params.request.headers;
    let mut found = headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name));
    found.next().map(|(_, value)| value.as_str())
}

#[test]
fn redirect_follow_asks_then_keeps_the_credentials_with_auth() {
    let sent = sent("GET", "http://example.com/a?x=1");
    let response = redirect(307, "http://other.example/b");
    let proposed = HttpRedirectDecision::Stop;
    let decision = HttpRedirectDecision::FollowWithAuth;
    let (next, asked) = follow(&sent, &response, proposed, decision);

    assert_eq!(asked.len(), 1);
    assert_eq!(*asked[0].status, 307);
    assert_eq!(asked[0].method, "GET");
    assert_eq!(asked[0].from.as_str(), "http://example.com/a?x=1");
    assert_eq!(asked[0].to.as_str(), "http://other.example/b");
    assert!(!asked[0].same_origin);
    assert_eq!(asked[0].proposed, proposed);

    let next = next.expect("the host decided to follow");
    assert_eq!(next.request.method, "GET");
    assert_eq!(next.request.url.as_str(), "http://other.example/b");
    assert_eq!(next.profile, NetProfile(2));
    assert_eq!(next.max_body_len, 7);
    assert_eq!(header(&next, "authorization"), Some("Bearer s3cr3t"));
    assert_eq!(header(&next, "cookie"), Some("sid=abc123"));
    assert_eq!(header(&next, "accept"), Some("*/*"));
    assert_eq!(header(&next, "host"), None);
}

#[test]
fn redirect_follow_without_auth_drops_only_the_credentials() {
    let sent = sent("HEAD", "http://example.com/a");
    let response = redirect(301, "/b");
    let proposed = HttpRedirectDecision::FollowWithAuth;
    let decision = HttpRedirectDecision::FollowWithoutAuth;
    let (next, asked) = follow(&sent, &response, proposed, decision);

    assert!(asked[0].same_origin);
    assert_eq!(asked[0].proposed, proposed);

    let next = next.expect("the host decided to follow");
    assert_eq!(next.request.method, "HEAD");
    assert_eq!(next.request.url.as_str(), "http://example.com/b");
    assert_eq!(header(&next, "authorization"), None);
    assert_eq!(header(&next, "cookie"), None);
    assert_eq!(header(&next, "accept"), Some("*/*"));
}

/// A host stopping overrides a coroutine proposing to follow.
#[test]
fn redirect_follow_stopped_by_the_host_gives_nothing() {
    let sent = sent("GET", "http://example.com/a");
    let response = redirect(302, "/b");
    let proposed = HttpRedirectDecision::FollowWithAuth;
    let (next, asked) = follow(&sent, &response, proposed, HttpRedirectDecision::Stop);

    assert_eq!(asked.len(), 1);
    assert!(next.is_none());
}

/// A WebDAV discovery is a PROPFIND: its redirect asks, and the next
/// exchange keeps its method, body and headers.
#[test]
fn redirect_follow_on_a_propfind_asks_and_keeps_its_body() {
    let mut sent = sent("PROPFIND", "https://example.com/.well-known/caldav");
    sent.request.body = b"<propfind/>".to_vec();
    let response = redirect(301, "https://dav.example.com/");
    let proposed = HttpRedirectDecision::Stop;
    let decision = HttpRedirectDecision::FollowWithoutAuth;
    let (next, asked) = follow(&sent, &response, proposed, decision);

    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].method, "PROPFIND");
    assert!(!asked[0].same_origin);

    let next = next.expect("the host decided to follow");
    assert_eq!(next.request.method, "PROPFIND");
    assert_eq!(next.request.url.as_str(), "https://dav.example.com/");
    assert_eq!(next.request.body, b"<propfind/>");
    assert_eq!(header(&next, "accept"), Some("*/*"));
    assert_eq!(header(&next, "authorization"), None);
}

/// Every safe method asks, whatever the redirect status: RFC 9110's
/// four and the WebDAV PROPFIND and REPORT.
#[test]
fn redirect_follow_on_every_safe_method_asks() {
    let safe = ["GET", "HEAD", "OPTIONS", "TRACE", "PROPFIND", "REPORT"];

    for method in safe {
        for status in [301, 302, 303, 307, 308] {
            let sent = sent(method, "http://example.com/a");
            let response = redirect(status, "/b");
            let follow_all = HttpRedirectDecision::FollowWithAuth;
            let (next, asked) = follow(&sent, &response, follow_all, follow_all);

            assert_eq!(asked.len(), 1, "{method} {status} did not ask");
            assert_eq!(asked[0].method, method);
            let next = next.expect("the host decided to follow");
            assert_eq!(next.request.method, method);
        }
    }
}

/// A method that is not safe never asks, idempotent or not, so that
/// a request changing the server's state is never sent again
/// elsewhere. Methods are case-sensitive: a lowercase `propfind` is
/// another method.
#[test]
fn redirect_follow_on_an_unsafe_method_never_asks() {
    let unsafe_methods = [
        "PUT",
        "DELETE",
        "PATCH",
        "PROPPATCH",
        "MKCOL",
        "COPY",
        "MOVE",
        "LOCK",
        "UNLOCK",
        "MKCALENDAR",
        "propfind",
    ];

    for method in unsafe_methods {
        for status in [301, 302, 303, 307, 308] {
            let sent = sent(method, "http://example.com/a");
            let response = redirect(status, "/b");
            let follow_all = HttpRedirectDecision::FollowWithAuth;
            let (next, asked) = follow(&sent, &response, follow_all, follow_all);

            assert!(asked.is_empty(), "{method} {status} asked");
            assert!(next.is_none(), "{method} {status} followed");
        }
    }
}

/// A redirect leaving `https` never asks and never follows, whatever
/// the host would decide, its status and the method being safe.
#[test]
fn redirect_follow_leaving_https_never_asks() {
    let targets = [
        "http://example.com/b",
        "http://other.example/b",
        "ws://example.com/b",
        "ftp://example.com/b",
    ];

    for to in targets {
        for status in [301, 302, 303, 307, 308] {
            let sent = sent("GET", "https://example.com/a");
            let response = redirect(status, to);
            let follow_all = HttpRedirectDecision::FollowWithAuth;
            let (next, asked) = follow(&sent, &response, follow_all, follow_all);

            assert!(asked.is_empty(), "{status} to {to} asked");
            assert!(next.is_none(), "{status} to {to} followed");
        }
    }
}

/// A redirect staying on `https`, or rising from `http` to `https`,
/// still asks and follows as the host decides.
#[test]
fn redirect_follow_onto_https_asks() {
    let hops = [
        ("https://example.com/a", "https://other.example/b"),
        ("http://example.com/a", "https://example.com/b"),
        ("http://example.com/a", "http://other.example/b"),
    ];

    for (from, to) in hops {
        let sent = sent("GET", from);
        let response = redirect(302, to);
        let follow_all = HttpRedirectDecision::FollowWithAuth;
        let (next, asked) = follow(&sent, &response, follow_all, follow_all);

        assert_eq!(asked.len(), 1, "{from} to {to} did not ask");
        let next = next.expect("the host decided to follow");
        assert_eq!(next.request.url.as_str(), to);
    }
}

/// A POST never asks, so that it is never sent again elsewhere,
/// whatever its redirect.
#[test]
fn redirect_follow_on_a_post_never_asks() {
    for status in [301, 302, 303, 307, 308] {
        let sent = sent("POST", "http://example.com/a");
        let response = redirect(status, "/b");
        let follow_all = HttpRedirectDecision::FollowWithAuth;
        let (next, asked) = follow(&sent, &response, follow_all, follow_all);

        assert!(asked.is_empty(), "{status} asked");
        assert!(next.is_none(), "{status} followed");
    }
}

/// A response that is no redirect never asks, a 300 or a 304 carrying
/// a location included.
#[test]
fn redirect_follow_on_another_response_never_asks() {
    for status in [200, 300, 304, 404] {
        let sent = sent("GET", "http://example.com/a");
        let response = redirect(status, "/b");
        let follow_all = HttpRedirectDecision::FollowWithAuth;
        let (next, asked) = follow(&sent, &response, follow_all, follow_all);

        assert!(asked.is_empty(), "{status} asked");
        assert!(next.is_none(), "{status} followed");
    }
}

mod well_known {
    use core::{
        pin::{Pin, pin},
        time::Duration,
    };

    use alloc::{vec, vec::Vec};

    use io_free::{
        buffer::ReadBufferNone,
        io::Io,
        pump::{Pump, PumpState},
    };
    use io_http::{
        coroutine::{
            Http, HttpOutput, HttpRedirectDecideParams, HttpRedirectDecision, HttpSendError,
            HttpSendParams, HttpYield,
        },
        layer::{HttpLayer, http_layer},
        rfc8615::well_known::*,
        rfc9112::send::Http11SendError,
    };
    use io_net::{Net, connect::NetEndpoint};

    use crate::scripted::{HANDLE, Step, script};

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

        let mut steps = vec![Step::Connect(connect), Step::AnyWrite, Step::Read(reply)];

        if closed {
            steps.push(Step::Close(HANDLE));
        }

        script(http_layer(Io::<Net>::new(), inner, &mut layer), &steps).output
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
    const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";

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
