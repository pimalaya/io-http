//! # Commands
//!
//! The commands of `HttpRun` and `HttpRunAsync` on test catalogues over a
//! scripted net module: the layer lent from command to command, HTTP/1.0
//! on a connection of its own, connections closed on demand, and an idle
//! connection a dropped run left out of step.

#![cfg(feature = "client")]

mod scripted;

use std::{
    future::Future,
    panic::{self, AssertUnwindSafe},
    pin::pin,
    task::{Context, Poll, Waker},
};

use io_free::{
    net::{
        Handle, NetError,
        connect::{NetEndpoint, NetProfile},
    },
    run::Run,
};
use io_http::{
    client::{HttpRun, HttpRunAsync, error::HttpClientError},
    coroutine::{HttpSendError, HttpSendParams},
    layer::HttpLayer,
    rfc9110::request::HttpRequest,
};
use url::Url;

use crate::scripted::Step;

const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";

mod blocking {
    io_free::app! {
        net: crate::scripted::net;
    }
}

mod futures {
    io_free::app_async! {
        net: crate::scripted::net;
    }
}

fn get(url: &str) -> HttpRequest {
    HttpRequest::get(Url::parse(url).unwrap())
}

fn tcp(host: &str) -> Step<'static> {
    let host = host.into();
    Step::Connect(NetEndpoint::Tcp { host, port: 80 })
}

fn alive() -> Step<'static> {
    Step::TimedOut(Some(core::time::Duration::ZERO))
}

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut cx = Context::from_waker(Waker::noop());

    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
            return output;
        }
    }
}

/// Two commands lent one layer share its connection, the second checking
/// it alive first; an `https` connection offers `http/1.1` through ALPN.
#[test]
fn send_keeps_the_connection_from_command_to_command() {
    let mut app = blocking::App::new(&());
    let mut layer = HttpLayer::default();

    app.modules.net.script([
        Step::Connect(NetEndpoint::Tls {
            host: "example.com".into(),
            port: 443,
            alpn: vec!["http/1.1".into()],
        }),
        Step::AnyWrite,
        Step::Read(OK),
        alive(),
        Step::AnyWrite,
        Step::Read(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nyes"),
    ]);

    let one = app.http_send(&mut layer, get("https://example.com/a"));
    let two = app.http_send(&mut layer, get("https://example.com/b"));

    assert_eq!(one.unwrap().body, b"ok");
    assert_eq!(two.unwrap().body, b"yes");
    assert_eq!(app.modules.net.connects.len(), 1);
    app.modules.net.done();
}

/// HTTP/1.0 opens a connection of its own with the profile of its params,
/// beside the idle one of the layer, and closes it after the response,
/// kept alive or not.
#[test]
fn http10_send_opens_and_closes_a_connection_of_its_own() {
    let mut app = blocking::App::new(&());
    let mut layer = HttpLayer::default();

    app.modules.net.script([
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
        tcp("example.com"),
        Step::Write(b"GET / HTTP/1.0\r\ncontent-length: 0\r\n\r\n"),
        Step::Read(b"HTTP/1.0 200 OK\r\nConnection: keep-alive\r\nContent-Length: 2\r\n\r\nok"),
        Step::Close(Handle(1)),
    ]);

    app.http_send(&mut layer, get("http://example.com/a"))
        .unwrap();

    let mut params = HttpSendParams::new(get("http://example.com/"));
    params.profile = NetProfile(1);
    let response = app.http10_send(params).unwrap();

    assert_eq!(response.body, b"ok");
    assert_eq!(app.modules.net.connects[1].profile, NetProfile(1));
    app.modules.net.done();
}

/// A connection refused fails before any byte of the request went, a
/// connection lost after it went fails mid-exchange: the caller tells them
/// apart.
#[test]
fn refused_and_lost_connections_differ() {
    let mut app = blocking::App::new(&());
    let mut layer = HttpLayer::default();

    app.modules.net.script([
        Step::Fail(NetError::Eof),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Fail(NetError::Eof),
        Step::Close(Handle(0)),
    ]);

    let refused = app.http_send(&mut layer, get("http://example.com/"));
    let lost = app.http_send(&mut layer, get("http://example.com/"));

    assert!(
        matches!(refused, Err(HttpSendError::Connect(_))),
        "{refused:?}"
    );
    assert!(matches!(lost, Err(HttpSendError::Net(_))), "{lost:?}");
    app.modules.net.done();
}

/// Closing the connections makes the next command open a fresh one, the
/// server keeping the first alive.
#[test]
fn connections_close_opens_a_fresh_connection_next() {
    let mut app = blocking::App::new(&());
    let mut layer = HttpLayer::default();

    app.modules.net.script([
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
        Step::Close(Handle(0)),
        tcp("example.com"),
        Step::AnyWrite,
        Step::Read(OK),
    ]);

    app.http_send(&mut layer, get("http://example.com/"))
        .unwrap();
    app.http_connections_close(&mut layer).unwrap();
    app.http_send(&mut layer, get("http://example.com/"))
        .unwrap();

    assert_eq!(app.modules.net.connects.len(), 2);
    app.modules.net.done();
}

/// A run dropped mid-exchange on a second origin leaves the idle
/// connection of the first out of step: a POST on it, the probe off,
/// goes on a new connection instead of failing with the refusal, since
/// nothing of it was written.
#[test]
fn idle_connection_a_dropped_run_left_out_of_step_is_reopened() {
    let mut app = blocking::App::new(&());
    let mut layer = HttpLayer::default();
    layer.probe = false;

    app.modules
        .net
        .script([tcp("a.example"), Step::AnyWrite, Step::Read(OK)]);

    app.http_send(&mut layer, get("http://a.example/")).unwrap();

    app.modules.net.script([
        Step::AnyWrite,
        Step::Read(OK),
        tcp("b.example"),
        Step::AnyWrite,
    ]);

    let dropped = panic::catch_unwind(AssertUnwindSafe(|| {
        let lent = &mut layer;

        app.run(|io| async move {
            let a = HttpSendParams::new(get("http://a.example/"));
            lent.send(io, a).await.unwrap();
            let b = HttpSendParams::new(get("http://b.example/"));
            lent.send(io, b).await
        })
    }));

    assert!(dropped.is_err(), "the run was not dropped");

    app.modules.net.script([
        Step::Close(Handle(1)),
        Step::Close(Handle(0)),
        tcp("a.example"),
        Step::AnyWrite,
        Step::Read(OK),
    ]);

    let post = HttpRequest {
        method: "POST".into(),
        ..get("http://a.example/")
    };

    let sent = app.http_send(&mut layer, post);

    assert_eq!(sent.unwrap().body, b"ok");
    app.modules.net.done();
}

/// A command run as a future is `Send`, so that it moves onto a spawned
/// task, and gives what the blocking one gives.
#[test]
fn send_runs_as_a_send_future() {
    fn send<T: Send>(future: T) -> T {
        future
    }

    let mut app = futures::App::new(&());
    let mut layer = HttpLayer::default();

    app.modules
        .net
        .script([tcp("example.com"), Step::AnyWrite, Step::Read(OK)]);

    let future = send(app.http_send(&mut layer, get("http://example.com/")));
    let response = block_on(future).unwrap();

    assert_eq!(response.body, b"ok");
    app.modules.net.done();
}

/// HTTP/1.0 refuses a scheme other than `http` and `https` before any
/// connection, its exchange error wrapped in the client error.
#[test]
fn http10_send_refuses_another_scheme_before_connecting() {
    let mut app = blocking::App::new(&());
    let params = HttpSendParams::new(get("ftp://example.com/"));

    match app.http10_send(params) {
        Err(HttpClientError::Send(HttpSendError::UrlUnsupportedScheme(scheme))) => {
            assert_eq!(scheme, "ftp")
        }
        other => panic!("expected UrlUnsupportedScheme, got {other:?}"),
    }

    assert!(app.modules.net.connects.is_empty());
}
