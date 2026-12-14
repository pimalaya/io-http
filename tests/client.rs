//! # Commands
//!
//! `HttpRunAsync` on a test catalogue over a scripted net module: a command
//! run as a future is `Send`.
//!
//! The scripted net module stands in for a host inside the catalogue, a
//! fake under GUIDELINES tests-002. It stays, declared here only, until the
//! owner rules how the `Send` check is kept without it (question Q3 of
//! cairn/changes/two-level-tests).

#![cfg(feature = "client")]

mod scripted;

#[path = "scripted/net.rs"]
mod net;

use std::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

use io_http::{client::HttpRunAsync, layer::HttpLayer, rfc9110::request::HttpRequest};
use io_net::connect::NetEndpoint;
use url::Url;

use crate::scripted::Step;

const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";

mod futures {
    use io_free::app_async;

    app_async! {
        net: crate::net;
    }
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

/// A command run as a future is `Send`, so that it moves onto a spawned
/// task, and gives what the blocking one gives.
#[test]
fn send_runs_as_a_send_future() {
    fn send<T: Send>(future: T) -> T {
        future
    }

    let mut app = futures::App::new(&());
    let mut layer = HttpLayer::default();
    let host = "example.com".into();

    app.modules.net.script([
        Step::Connect(NetEndpoint::Tcp { host, port: 80 }),
        Step::AnyWrite,
        Step::Read(OK),
    ]);

    let url = Url::parse("http://example.com/").unwrap();
    let future = send(app.http_send(&mut layer, HttpRequest::get(url)));
    let response = block_on(future).unwrap();

    assert_eq!(response.body, b"ok");
    app.modules.net.done();
}
