//! # The HTTP layer
//!
//! The layer answering the `Http` vocabulary over the network requests:
//! scripted hosts for the connections it keeps, reuses, resends and closes.

#![cfg(feature = "client")]

extern crate alloc;

mod scripted;

use core::{error::Error, fmt, pin::pin, time::Duration};

use io_free::io::Io;
use io_http::{
    coroutine::{
        Http, HttpRedirectDecideParams, HttpRedirectDecision, HttpSendError, HttpSendParams,
        http_redirect_decide, http_redirect_follow, http_send,
    },
    layer::*,
    rfc9110::{request::HttpRequest, response::HttpResponse, status::HttpStatusCode},
    rfc9112::send::Http11SendError,
};
use io_net::{Net, NetError, connect::NetEndpoint};
use url::Url;

use crate::scripted::{HANDLE, Step, script};

const HTTP: Io<Http> = Io::new();
const NET: Io<Net> = Io::new();
const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";

fn params(url: &str) -> HttpSendParams {
    HttpSendParams::new(HttpRequest::get(Url::parse(url).unwrap()))
}

fn tcp(host: &str) -> Step<'static> {
    let host = host.into();
    Step::Connect(NetEndpoint::Tcp { host, port: 80 })
}

fn alive() -> Step<'static> {
    Step::TimedOut(Some(Duration::ZERO))
}

type Sent = Result<HttpResponse, HttpSendError>;

/// Sends a GET to each URL in turn through one layer.
fn send_all(urls: &[&str], steps: &[Step<'_>]) -> Vec<Sent> {
    let inner = pin!(async {
        let mut sent = Vec::new();

        for url in urls {
            sent.push(http_send(HTTP, params(url)).await);
        }

        sent
    });

    let mut layer = HttpLayer::default();
    script(http_layer(NET, inner, &mut layer), steps).output
}

fn body(sent: &Sent) -> &[u8] {
    &sent.as_ref().unwrap().body
}

#[test]
fn redirect_comes_back_as_its_response() {
    let found =
        b"HTTP/1.1 302 Found\r\nLocation: http://other.example/\r\nContent-Length: 0\r\n\r\n";
    let steps = [tcp("example.com"), Step::AnyWrite, Step::Read(found)];

    let sent = send_all(&["http://example.com/"], &steps);
    assert_eq!(*sent[0].as_ref().unwrap().status, 302);
}

#[test]
fn invalid_request_opens_no_connection() {
    let inner = pin!(async {
        let mut params = params("http://example.com/");
        params.request = params.request.header("X-A", "1\r\nX-Injected: 2");
        http_send(HTTP, params).await
    });

    let mut layer = HttpLayer::default();
    let sent = script(http_layer(NET, inner, &mut layer), &[]).output;

    assert!(
        matches!(
            sent,
            Err(HttpSendError::Send(Http11SendError::InvalidRequest(_)))
        ),
        "{sent:?}"
    );
}

/// The probe costs no timer tick: it reads only what already came.
#[test]
fn reuse_probe_asks_a_zero_timeout() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
        Step::TimedOut(Some(Duration::ZERO)),
        Step::AnyWrite,
        Step::Read(OK),
    ];

    let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
    assert_eq!(body(&sent[1]), b"ok");
}

/// The server closed a kept-alive connection as the next request went
/// (the keep-alive race): a GET is sent again on a new connection.
#[test]
fn reused_connection_lost_before_the_response_is_retried() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
        alive(),
        Step::AnyWrite,
        Step::Read(b""),
        Step::Close(HANDLE),
        tcp("example.com"),
        Step::Write(b"GET /b HTTP/1.1\r\nhost: example.com\r\ncontent-length: 0\r\n\r\n"),
        Step::Read(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nyes"),
    ];

    let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
    assert_eq!(body(&sent[1]), b"yes");
}

/// Without the probe, a connection the server closed is found by the
/// request sent on it, sent again on a new connection.
#[test]
fn without_the_probe_a_closed_connection_is_found_by_its_request() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
        Step::AnyWrite,
        Step::Read(b""),
        Step::Close(HANDLE),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
        Step::AnyWrite,
        Step::Read(OK),
    ];

    let inner = pin!(async {
        let mut sent = Vec::new();

        for _ in 0..3 {
            sent.push(http_send(HTTP, params("http://example.com/")).await);
        }

        sent
    });

    let mut layer = HttpLayer::default();
    layer.probe = false;

    let sent = script(http_layer(NET, inner, &mut layer), &steps).output;
    assert!(sent.iter().all(|sent| body(sent) == b"ok"), "{sent:?}");
}

#[derive(Debug)]
struct Reset;

impl fmt::Display for Reset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("connection reset by peer")
    }
}

impl Error for Reset {}

fn reset() -> NetError {
    NetError::failed(Reset)
}

/// A connection refused fails before any byte of the request went,
/// told apart from a connection lost mid-exchange.
#[test]
fn refused_connection_fails_with_connect() {
    let sent = send_all(&["http://example.com/"], &[Step::Fail(reset())]);
    assert!(
        matches!(sent[0], Err(HttpSendError::Connect(NetError::Failed(_)))),
        "{sent:?}"
    );
}

/// A redirect to decide gets what its coroutine proposed, no network
/// request asked.
#[test]
fn redirect_decide_answered_with_the_proposal() {
    let decisions = [
        HttpRedirectDecision::Stop,
        HttpRedirectDecision::FollowWithoutAuth,
        HttpRedirectDecision::FollowWithAuth,
    ];

    let inner = pin!(async {
        let mut decided = Vec::new();

        for proposed in decisions {
            let params = HttpRedirectDecideParams {
                status: HttpStatusCode(302),
                method: "GET".into(),
                from: Url::parse("http://example.com/").unwrap(),
                to: Url::parse("http://other.example/").unwrap(),
                same_origin: false,
                proposed,
            };

            decided.push(http_redirect_decide(HTTP, params).await);
        }

        decided
    });

    let mut layer = HttpLayer::default();
    let decided = script(http_layer(NET, inner, &mut layer), &[]).output;
    assert_eq!(decided, decisions);
}

/// A coroutine proposing to follow a redirect, its host leaving the
/// decision to the layer, follows it with its credentials on the
/// connection of its origin.
#[test]
fn redirect_followed_as_proposed_through_the_layer() {
    let moved = b"HTTP/1.1 301 Moved Permanently\r\nLocation: /b\r\nContent-Length: 0\r\n\r\n";
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(moved),
        alive(),
        Step::AnyWrite,
        Step::Read(OK),
    ];

    let inner = pin!(async {
        let mut sent = params("http://example.com/a");
        sent.request = sent.request.header("Authorization", "Bearer s3cr3t");

        let response = http_send(HTTP, sent.clone()).await.unwrap();
        let follow = |_: &_| HttpRedirectDecision::FollowWithAuth;
        let next = http_redirect_follow(HTTP, &sent, &response, follow).await;
        http_send(HTTP, next.expect("the layer replied the proposal")).await
    });

    let mut layer = HttpLayer::default();
    let run = script(http_layer(NET, inner, &mut layer), &steps);
    let written = String::from_utf8(run.written).unwrap();

    assert_eq!(body(&run.output), b"ok");
    let (_, next) = written.split_once("GET /b ").unwrap();
    assert!(next.contains("Authorization: Bearer s3cr3t"), "{next}");
}
