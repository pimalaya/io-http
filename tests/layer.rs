//! # The HTTP layer
//!
//! The layer answering the `Http` vocabulary over the network requests:
//! scripted hosts for the connections it keeps, reuses, resends and closes,
//! and a real host, pimalaya-stream's `NetHost`, against a loopback server.

#![cfg(feature = "client")]

extern crate alloc;

mod scripted;

use core::{pin::pin, time::Duration};

use io_free::{
    io::Io,
    net::{
        Handle, Net, NetError, NetOutput, NetYield,
        connect::{NetEndpoint, NetProfile},
    },
    pump::{Pump, PumpState},
};
use io_http::{
    coroutine::{
        Http, HttpRedirectDecideParams, HttpRedirectDecision, HttpSendError, HttpSendParams,
        http_redirect_decide, http_redirect_follow, http_send, http_send_error, http_stream_close,
        http_stream_open, http_stream_read,
    },
    layer::*,
    rfc9110::{request::HttpRequest, response::HttpResponse, status::HttpStatusCode},
    rfc9112::send::Http11SendError,
};
use url::Url;

use crate::scripted::{HANDLE, Run, Step, script};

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
fn send_reuses_the_connection_of_its_origin() {
    let request = b"GET /a HTTP/1.1\r\nhost: example.com\r\ncontent-length: 0\r\n\r\n";
    let steps = [
        tcp("example.com"),
        Step::Write(request),
        Step::Read(OK),
        alive(),
        Step::AnyWrite,
        Step::Read(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nyes"),
    ];

    let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
    assert_eq!(body(&sent[0]), b"ok");
    assert_eq!(body(&sent[1]), b"yes");
}

#[test]
fn send_reopens_a_connection_the_server_closed() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
        Step::Read(b""),
        Step::Close(HANDLE),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
    ];

    let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
    assert_eq!(body(&sent[1]), b"ok");
}

#[test]
fn send_reopens_a_connection_the_server_refused_to_keep() {
    let close = b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 2\r\n\r\nok";
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(close),
        Step::Close(HANDLE),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
    ];

    let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
    assert_eq!(body(&sent[0]), b"ok");
    assert_eq!(body(&sent[1]), b"ok");
}

/// Bytes past a response never answer the next exchange: the
/// connection holding them is closed, not reused.
#[test]
fn send_never_reads_bytes_left_past_a_response() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nokHTTP/1.1 500 Late\r\n\r\n"),
        Step::Close(HANDLE),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nyes"),
    ];

    let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
    assert_eq!(body(&sent[1]), b"yes");
}

#[test]
fn send_keeps_one_connection_per_origin_and_profile() {
    let tls = Step::Connect(NetEndpoint::Tls {
        host: "example.com".into(),
        port: 443,
        alpn: vec!["http/1.1".into()],
    });

    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
        tls,
        Step::AnyWrite,
        Step::Read(OK),
        Step::Connect(NetEndpoint::Tcp {
            host: "::1".into(),
            port: 8080,
        }),
        Step::AnyWrite,
        Step::Read(OK),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
    ];

    let inner = pin!(async {
        let mut other = params("http://example.com/");
        other.profile = NetProfile(1);

        let sent = [
            http_send(HTTP, params("http://example.com/")).await,
            http_send(HTTP, params("https://example.com/")).await,
            http_send(HTTP, params("http://[::1]:8080/")).await,
            http_send(HTTP, other).await,
        ];

        sent.iter().all(|sent| sent.is_ok())
    });

    let mut layer = HttpLayer::default();
    assert!(script(http_layer(NET, inner, &mut layer), &steps).output);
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

#[test]
fn url_scheme_is_checked_before_connecting() {
    let sent = send_all(&["ftp://example.com/", "unix:/run/socket"], &[]);
    assert!(matches!(&sent[0], Err(HttpSendError::UrlUnsupportedScheme(s)) if s == "ftp"));
    assert!(matches!(
        &sent[1],
        Err(HttpSendError::UrlUnsupportedScheme(_))
    ));
}

#[test]
fn failed_exchange_closes_its_connection() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(b"NOT HTTP AT ALL\r\n\r\n"),
        Step::Close(HANDLE),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
    ];

    let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
    assert!(matches!(sent[0], Err(HttpSendError::Send(_))), "{sent:?}");
    assert_eq!(body(&sent[1]), b"ok");
}

/// An interrupted exchange asks nothing more: its connection is
/// closed at the next one.
#[test]
fn interrupted_exchange_closes_its_connection_at_the_next() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Fail(NetError::Interrupted),
        Step::Close(HANDLE),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
    ];

    let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
    assert!(matches!(
        sent[0],
        Err(HttpSendError::Net(NetError::Interrupted))
    ));
    assert_eq!(body(&sent[1]), b"ok");
}

#[test]
fn stream_reads_the_body_in_pieces_then_keeps_the_connection() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhel"),
        Step::Read(b"lo\r\n6\r\n world\r\n0\r\n\r\n"),
        alive(),
        Step::AnyWrite,
        Step::Read(OK),
    ];

    let inner = pin!(async {
        let head = http_stream_open(HTTP, params("http://example.com/")).await?;
        let mut pieces = Vec::new();

        while let Some(piece) = http_stream_read(HTTP, head.stream).await? {
            pieces.push(piece);
        }

        let unknown = http_stream_read(HTTP, head.stream).await;
        let sent = http_send(HTTP, params("http://example.com/")).await?;
        Ok::<_, HttpSendError>((head.response, pieces, unknown, sent))
    });

    let mut layer = HttpLayer::default();
    let run = script(http_layer(NET, inner, &mut layer), &steps);
    let (head, pieces, unknown, sent) = run.output.unwrap();

    assert_eq!(*head.status, 200);
    assert!(head.body.is_empty());
    assert_eq!(pieces, [&b"hel"[..], b"lo", b" world"]);
    assert!(matches!(unknown, Err(HttpSendError::UnknownStream(_))));
    assert_eq!(sent.body, b"ok");
}

#[test]
fn stream_closed_early_closes_its_connection() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n01234"),
        Step::Close(HANDLE),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
    ];

    let inner = pin!(async {
        let head = http_stream_open(HTTP, params("http://example.com/")).await?;
        let piece = http_stream_read(HTTP, head.stream).await?;
        http_stream_close(HTTP, head.stream).await?;
        let sent = http_send(HTTP, params("http://example.com/")).await?;
        Ok::<_, HttpSendError>((piece, sent))
    });

    let mut layer = HttpLayer::default();
    let (piece, sent) = script(http_layer(NET, inner, &mut layer), &steps)
        .output
        .unwrap();

    assert_eq!(piece.as_deref(), Some(&b"01234"[..]));
    assert_eq!(sent.body, b"ok");
}

#[derive(Debug)]
struct Reset;

impl core::fmt::Display for Reset {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("connection reset by peer")
    }
}

impl core::error::Error for Reset {}

fn reset() -> NetError {
    NetError::Failed(alloc::sync::Arc::new(Reset))
}

fn post(url: &str) -> HttpSendParams {
    let request = HttpRequest {
        method: "POST".into(),
        ..HttpRequest::get(Url::parse(url).unwrap())
    };

    HttpSendParams::new(request)
}

/// A request of `method` to `url`, carrying a small XML body.
fn webdav(method: &str, url: &str) -> HttpSendParams {
    let request = HttpRequest {
        method: method.into(),
        ..HttpRequest::get(Url::parse(url).unwrap())
    };

    HttpSendParams::new(request.body(b"<x/>".to_vec()))
}

/// Sends `method` twice to one origin, the server closing the
/// connection as the second goes; gives the second response.
fn send_twice_lost(method: &str, retry: &[Step<'_>]) -> Sent {
    let lost = [Step::AnyWrite, Step::Read(b"")];
    send_twice_lost_by(method, &lost, retry).output
}

/// Sends `method` twice to one origin, the connection reused by the
/// second lost as `lost` tells (its write and first read); gives the
/// second response and what was written.
fn send_twice_lost_by(method: &str, lost: &[Step<'_>], retry: &[Step<'_>]) -> Run<Sent> {
    let mut steps = alloc::vec![tcp("example.com"), Step::AnyWrite, Step::Read(OK), alive()];
    steps.extend_from_slice(lost);
    steps.push(Step::Close(HANDLE));
    steps.extend_from_slice(retry);

    let inner = pin!(async {
        http_send(HTTP, webdav(method, "http://example.com/dav/")).await?;
        http_send(HTTP, webdav(method, "http://example.com/dav/")).await
    });

    let mut layer = HttpLayer::default();
    script(http_layer(NET, inner, &mut layer), &steps)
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

/// Runs a GET through `layer` until its first read, then drops the
/// whole run, as a `select!` or a timeout dropping its future would.
fn send_dropped_at_its_read(layer: &mut HttpLayer) {
    let inner = pin!(http_send(HTTP, params("http://example.com/")));
    let coroutine = pin!(http_layer(NET, inner, layer));
    let mut buffers = io_free::buffer::ReadBuffers::new(64, 1024);
    let mut pump = Pump::<Net, _, _>::new(coroutine, &mut buffers);

    loop {
        match pump.resume() {
            PumpState::Yielded { request, answer } => match request {
                NetYield::Connect(_) => answer.reply(NetOutput::Connect(Ok(HANDLE))),
                NetYield::Write(_) => answer.reply(NetOutput::Write(Ok(()))),
                NetYield::Read(_) => break,
                _ => panic!("unexpected request"),
            },
            PumpState::Complete(_) => panic!("the send completed"),
        }
    }
}

/// A send dropped mid-exchange leaves its connection to the layer,
/// which closes it at the next call.
#[test]
fn dropped_send_closes_its_connection_at_the_next() {
    let mut layer = HttpLayer::default();
    send_dropped_at_its_read(&mut layer);

    let steps = [
        Step::Close(HANDLE),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
    ];

    let inner = pin!(http_send(HTTP, params("http://example.com/")));
    let sent = script(http_layer(NET, inner, &mut layer), &steps).output;
    assert_eq!(body(&sent), b"ok");
}

#[test]
fn dropped_send_closes_its_connection_at_close() {
    let mut layer = HttpLayer::default();
    send_dropped_at_its_read(&mut layer);

    let closed = script(layer.close(NET), &[Step::Close(HANDLE)]).output;
    assert!(closed.is_ok(), "{closed:?}");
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

#[test]
fn reused_connection_reset_before_the_response_is_retried() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
        alive(),
        Step::AnyWrite,
        Step::Fail(reset()),
        Step::Close(HANDLE),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
    ];

    let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
    assert_eq!(body(&sent[1]), b"ok");
}

#[test]
fn reused_connection_failing_the_write_is_retried() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
        alive(),
        Step::Fail(reset()),
        Step::Close(HANDLE),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
    ];

    let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
    assert_eq!(body(&sent[1]), b"ok");
}

#[test]
fn stream_on_a_lost_reused_connection_is_retried() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
        alive(),
        Step::AnyWrite,
        Step::Read(b""),
        Step::Close(HANDLE),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n"),
    ];

    let inner = pin!(async {
        http_send(HTTP, params("http://example.com/")).await?;
        http_stream_open(HTTP, params("http://example.com/")).await
    });

    let mut layer = HttpLayer::default();
    let head = script(http_layer(NET, inner, &mut layer), &steps).output;
    assert_eq!(*head.unwrap().response.status, 200);
}

/// A POST may have reached the server: it is never sent twice.
#[test]
fn post_on_a_lost_reused_connection_is_not_retried() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
        alive(),
        Step::AnyWrite,
        Step::Read(b""),
        Step::Close(HANDLE),
    ];

    let inner = pin!(async {
        http_send(HTTP, post("http://example.com/")).await?;
        http_send(HTTP, post("http://example.com/")).await
    });

    let mut layer = HttpLayer::default();
    let sent = script(http_layer(NET, inner, &mut layer), &steps).output;
    assert!(
        matches!(sent, Err(HttpSendError::Send(Http11SendError::Eof))),
        "{sent:?}"
    );
}

/// A WebDAV discovery or listing lost in the keep-alive race goes
/// again, its body with it.
#[test]
fn propfind_on_a_lost_reused_connection_is_retried() {
    let retry = [
        tcp("example.com"),
        Step::Write(
            b"PROPFIND /dav/ HTTP/1.1\r\nhost: example.com\r\ncontent-length: 4\r\n\r\n<x/>",
        ),
        Step::Read(OK),
    ];

    let sent = send_twice_lost("PROPFIND", &retry);
    assert_eq!(body(&sent), b"ok");
}

/// The safe WebDAV methods go again.
#[test]
fn webdav_safe_methods_on_a_lost_reused_connection_are_retried() {
    for method in ["PROPFIND", "REPORT"] {
        let retry = [tcp("example.com"), Step::AnyWrite, Step::Read(OK)];
        let sent = send_twice_lost(method, &retry);
        assert_eq!(body(&sent), b"ok", "{method}");
    }
}

/// Every safe method goes again, the methods of RFC 9110 and the
/// WebDAV ones. The responses carry no body, a response to a HEAD
/// having none whatever its head says.
#[test]
fn every_safe_method_on_a_lost_reused_connection_is_retried() {
    let no_content = b"HTTP/1.1 204 No Content\r\n\r\n";

    for method in ["GET", "HEAD", "OPTIONS", "TRACE", "PROPFIND", "REPORT"] {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(no_content),
            alive(),
            Step::AnyWrite,
            Step::Read(b""),
            Step::Close(HANDLE),
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(no_content),
        ];

        let inner = pin!(async {
            http_send(HTTP, webdav(method, "http://example.com/dav/")).await?;
            http_send(HTTP, webdav(method, "http://example.com/dav/")).await
        });

        let mut layer = HttpLayer::default();
        let sent = script(http_layer(NET, inner, &mut layer), &steps).output;
        assert!(
            matches!(&sent, Ok(response) if *response.status == 204),
            "{method}: {sent:?}"
        );
    }
}

/// A PUT or a DELETE whose first attempt may have landed is never
/// sent again: it fails with the error that lost it, which
/// `http_send_error` finds, its request written once.
#[test]
fn put_and_delete_on_a_lost_reused_connection_fail_with_the_network_error() {
    let eof = Step::Read(b"");
    let reset = Step::Fail(reset());

    let losses = [
        (
            "end of the stream",
            alloc::vec![Step::AnyWrite, eof],
            true,
            2,
        ),
        (
            "reset at the read",
            alloc::vec![Step::AnyWrite, reset.clone()],
            false,
            2,
        ),
        ("reset at the write", alloc::vec![reset], false, 1),
    ];

    for method in ["PUT", "DELETE"] {
        let line = alloc::format!("{method} /dav/ HTTP/1.1\r\n");
        let line = line.as_bytes();

        for (loss, lost, eof, written) in &losses {
            let run = send_twice_lost_by(method, lost, &[]);
            let err = run.output.as_ref().unwrap_err();

            let found = match err {
                HttpSendError::Send(Http11SendError::Eof) => *eof,
                HttpSendError::Net(NetError::Failed(_)) => !eof,
                _ => false,
            };
            assert!(found, "{method}, {loss}: {err:?}");
            assert!(http_send_error(err).is_some(), "{method}, {loss}");

            let writes = run.written.windows(line.len()).filter(|w| *w == line);
            assert_eq!(writes.count(), *written, "{method}, {loss}");
        }
    }
}

/// The WebDAV writes, idempotent or not, are writes; LOCK and PATCH
/// are not idempotent; methods are case-sensitive. None is sent twice.
#[test]
fn methods_left_out_on_a_lost_reused_connection_are_not_retried() {
    let left_out = [
        "PROPPATCH",
        "MKCOL",
        "COPY",
        "MOVE",
        "LOCK",
        "UNLOCK",
        "MKCALENDAR",
        "PATCH",
        "propfind",
    ];

    for method in left_out {
        let sent = send_twice_lost(method, &[]);
        assert!(
            matches!(sent, Err(HttpSendError::Send(Http11SendError::Eof))),
            "{method}: {sent:?}"
        );
    }
}

/// Once a byte of the response came, the server took the request: it
/// is never sent again.
#[test]
fn reused_connection_lost_after_the_first_response_byte_is_not_retried() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
        alive(),
        Step::AnyWrite,
        Step::Read(b"HTTP/1.1 2"),
        Step::Read(b""),
        Step::Close(HANDLE),
    ];

    let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
    assert!(
        matches!(sent[1], Err(HttpSendError::Send(Http11SendError::Eof))),
        "{sent:?}"
    );
}

#[test]
fn fresh_connection_lost_is_not_retried() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(b""),
        Step::Close(HANDLE),
    ];

    let sent = send_all(&["http://example.com/a"], &steps);
    assert!(
        matches!(sent[0], Err(HttpSendError::Send(Http11SendError::Eof))),
        "{sent:?}"
    );
}

/// A retry lost too fails: a request goes twice at most.
#[test]
fn retry_lost_too_is_not_retried_again() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
        alive(),
        Step::AnyWrite,
        Step::Read(b""),
        Step::Close(HANDLE),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(b""),
        Step::Close(Handle(1)),
    ];

    let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
    assert!(
        matches!(sent[1], Err(HttpSendError::Send(Http11SendError::Eof))),
        "{sent:?}"
    );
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

#[test]
fn reconnect_after_the_probe_fails_with_connect() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
        Step::Read(b""),
        Step::Close(HANDLE),
        Step::Fail(reset()),
    ];

    let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
    assert!(
        matches!(sent[1], Err(HttpSendError::Connect(_))),
        "{sent:?}"
    );
}

#[test]
fn retry_failing_to_connect_fails_with_connect() {
    let steps = [
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
        alive(),
        Step::AnyWrite,
        Step::Read(b""),
        Step::Close(HANDLE),
        Step::Fail(reset()),
    ];

    let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
    assert!(
        matches!(sent[1], Err(HttpSendError::Connect(_))),
        "{sent:?}"
    );
}

/// A request the layer refuses before opening anything reads as
/// refused; a connect failing, a connection lost mid-exchange and a
/// response that cannot be read do not.
#[test]
fn a_refusal_is_told_from_a_failure_of_the_exchange() {
    let inner = pin!(async {
        let mut injected = params("http://example.com/");
        injected.request = injected.request.header("X-A", "1\r\nX-Injected: 2");

        [
            http_send(HTTP, params("ftp://example.com/")).await,
            http_send(HTTP, injected).await,
            http_send(HTTP, params("http://example.com/a")).await,
            http_send(HTTP, params("http://example.com/b")).await,
            http_send(HTTP, params("http://example.com/c")).await,
        ]
    });

    let steps = [
        Step::Fail(reset()),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Fail(reset()),
        Step::Close(HANDLE),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(b"NOT HTTP AT ALL\r\n\r\n"),
        Step::Close(Handle(1)),
    ];

    let mut layer = HttpLayer::default();
    let sent = script(http_layer(NET, inner, &mut layer), &steps).output;
    let refused: Vec<_> = sent
        .iter()
        .map(|sent| sent.as_ref().unwrap_err().is_refused())
        .collect();

    assert_eq!(refused, [true, true, false, false, false], "{sent:?}");
    assert!(matches!(sent[2], Err(HttpSendError::Connect(_))));
    assert!(matches!(sent[3], Err(HttpSendError::Net(_))));
    assert!(matches!(sent[4], Err(HttpSendError::Send(_))));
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

/// An application vocabulary holding only io-free's network group,
/// answered by pimalaya-stream's `NetHost` against a loopback server.
#[cfg(feature = "std")]
mod net_host {
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        pin::pin,
        sync::mpsc,
        thread,
        time::Duration,
    };

    use io_free::{
        buffer::ReadBuffers,
        io::Io,
        pump::{Pump, PumpState},
        vocab,
    };
    use io_http::{
        coroutine::{Http, HttpSendParams, http_send},
        layer::{HttpLayer, http_layer},
        rfc9110::{request::HttpRequest, response::HttpResponse},
    };
    use pimalaya_stream::{net::NetHost, proxy::Proxy, tls::Tls};
    use url::Url;

    vocab! {
        App, AppYield, AppOutput {
            Net(group io_free::net_group),
        }
    }

    /// Reads up to the end of a request head, `None` once the client closed.
    fn read_head(stream: &mut TcpStream) -> Option<Vec<u8>> {
        let mut request = Vec::new();
        let mut byte = [0];

        while !request.ends_with(b"\r\n\r\n") {
            match stream.read(&mut byte).unwrap() {
                1 => request.push(byte[0]),
                _ => return None,
            }
        }

        Some(request)
    }

    /// Sends a GET to `url` through `layer`, the application's host
    /// answering the network requests.
    fn send(
        host: &mut NetHost,
        buffers: &mut ReadBuffers,
        layer: &mut HttpLayer,
        url: &Url,
    ) -> HttpResponse {
        let request = HttpRequest::get(url.clone());
        let inner = pin!(http_send(Io::<Http>::new(), HttpSendParams::new(request)));
        let coroutine = pin!(http_layer(Io::<App>::new(), inner, layer));
        let mut pump = Pump::<App, _, _>::new(coroutine, buffers);

        let sent = loop {
            match pump.resume() {
                PumpState::Yielded {
                    request: AppYield::Net(ask),
                    answer,
                } => host.answer(ask, answer),
                PumpState::Complete(output) => break output,
            }
        };

        sent.unwrap()
    }

    #[test]
    fn an_application_with_only_the_network_group_keeps_one_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let (closed, wait_closed) = mpsc::channel();

        let server = thread::spawn(move || {
            let (mut first, _) = listener.accept().unwrap();

            for body in ["one", "two"] {
                read_head(&mut first).unwrap();
                let response = format!("HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n{body}");
                first.write_all(response.as_bytes()).unwrap();
            }

            drop(first);
            closed.send(()).unwrap();

            let (mut second, _) = listener.accept().unwrap();
            read_head(&mut second).unwrap();
            second
                .write_all(
                    b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 5\r\n\r\nthree",
                )
                .unwrap();
            read_head(&mut second)
        });

        let mut host = NetHost::new(Tls::default(), Proxy::None);
        let mut buffers = ReadBuffers::new(4096, 1024 * 1024);
        let mut layer = HttpLayer::default();

        let one = send(&mut host, &mut buffers, &mut layer, &url);
        let two = send(&mut host, &mut buffers, &mut layer, &url);

        wait_closed.recv().unwrap();
        thread::sleep(Duration::from_millis(50));

        let three = send(&mut host, &mut buffers, &mut layer, &url);

        assert_eq!(one.body, b"one");
        assert_eq!(two.body, b"two");
        assert_eq!(three.body, b"three");
        assert_eq!(
            server.join().unwrap(),
            None,
            "the layer kept a closed connection"
        );
    }
}
