//! # HTTP/1.0 exchange
//!
//! Tests for RFC 1945: HTTP/1.0 message syntax.
//!
//! All tests drive [`http10_send`] against a pre-crafted in-memory
//! response buffer. No network connection is made.

#![cfg(feature = "client")]

mod scripted;

use io_free::io::Io;
use io_http::{
    rfc1945::send::{Http10SendError, http10_send},
    rfc9110::{request::HttpRequest, send::*},
};
use io_net::Net;
use url::Url;

use crate::scripted::{HANDLE, exchange};

const IO: Io<Net> = Io::new();

type Sent = Result<HttpSendOutput, Http10SendError>;

fn url() -> Url {
    Url::parse("http://example.com/").unwrap()
}

/// Sends a GET, the server answering `response`, then the end of the
/// stream so that a read-to-EOF body can terminate.
fn test(response: &'static [u8]) -> Sent {
    let request = HttpRequest::get(url()).header("Host", "example.com");
    test_once(request, HttpSendOptions::default(), response)
}

/// The redirect `sent` points to, with its response.
fn redirect(sent: Sent) -> Option<(HttpRedirect, HttpSendOutput)> {
    let out = sent.ok()?;
    let redirect = HttpRedirect::from_response(&url(), &out.response)?;
    Some((redirect, out))
}

#[test]
fn http10_200_ok() {
    let response = b"HTTP/1.0 200 OK\r\nContent-Length: 5\r\n\r\nhello";

    match test(response) {
        Ok(out) => assert_eq!(*out.response.status, 200),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn http10_version() {
    let response = b"HTTP/1.0 200 OK\r\nContent-Length: 0\r\n\r\n";

    match test(response) {
        Ok(out) => assert_eq!(out.response.version, "HTTP/1.0"),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn body_content_length() {
    let response = b"HTTP/1.0 200 OK\r\nContent-Length: 11\r\n\r\nhello world";

    match test(response) {
        Ok(out) => assert_eq!(out.response.body, b"hello world"),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn body_read_to_eof() {
    let response = b"HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\n\r\nhello world";

    match test(response) {
        Ok(out) => assert_eq!(out.response.body, b"hello world"),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn body_empty_on_204() {
    let response = b"HTTP/1.0 204 No Content\r\n\r\n";

    match test(response) {
        Ok(out) => {
            assert_eq!(*out.response.status, 204);
            assert!(out.response.body.is_empty());
        }
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn body_empty_on_304() {
    let response = b"HTTP/1.0 304 Not Modified\r\n\r\n";

    match test(response) {
        Ok(out) => {
            assert_eq!(*out.response.status, 304);
            assert!(out.response.body.is_empty());
        }
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn keep_alive_false_by_default() {
    let response = b"HTTP/1.0 200 OK\r\nContent-Length: 0\r\n\r\n";

    match test(response) {
        Ok(out) => assert!(!out.keep_alive),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn keep_alive_true_on_connection_keep_alive() {
    let response = b"HTTP/1.0 200 OK\r\nConnection: keep-alive\r\nContent-Length: 0\r\n\r\n";

    match test(response) {
        Ok(out) => assert!(out.keep_alive),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn redirect_301_emits_redirect_yield() {
    let response =
        b"HTTP/1.0 301 Moved Permanently\r\nLocation: http://example.com/new\r\nContent-Length: 0\r\n\r\n";

    match redirect(test(response)) {
        Some((redirect, out)) => {
            assert_eq!(redirect.url.as_str(), "http://example.com/new");
            assert_eq!(*out.response.status, 301);
        }
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn redirect_same_origin() {
    let response =
        b"HTTP/1.0 302 Found\r\nLocation: http://example.com/other\r\nContent-Length: 0\r\n\r\n";

    match redirect(test(response)) {
        Some((redirect, _)) => assert!(redirect.same_origin),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn redirect_cross_origin_different_host() {
    let response =
        b"HTTP/1.0 302 Found\r\nLocation: http://other.com/\r\nContent-Length: 0\r\n\r\n";

    match redirect(test(response)) {
        Some((redirect, _)) => assert!(!redirect.same_origin),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn redirect_without_location_falls_through_to_ok() {
    let response = b"HTTP/1.0 301 Moved Permanently\r\nContent-Length: 0\r\n\r\n";
    let sent = test(response);

    match sent {
        Ok(ref out) => {
            assert_eq!(*out.response.status, 301);
            assert!(HttpRedirect::from_response(&url(), &out.response).is_none());
        }
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn err_on_malformed_headers() {
    let response = b"NOT HTTP AT ALL\r\n\r\n";

    match test(response) {
        Err(_) => {}
        other => panic!("expected Err, got: {other:?}"),
    }
}

/// Drives a send of `request` bounded by `opts` against `response` once,
/// then reports EOF.
fn test_once(request: HttpRequest, opts: HttpSendOptions, response: &[u8]) -> Sent {
    exchange(http10_send(IO, HANDLE, &request, opts), &[response]).output
}

fn new_request() -> HttpRequest {
    HttpRequest::get(url()).header("Host", "example.com")
}

#[test]
fn err_on_headers_over_limit() {
    let response = b"HTTP/1.0 200 OK\r\nX-Filler: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n";
    let opts = HttpSendOptions {
        max_headers_len: 64,
        ..HttpSendOptions::default()
    };

    match test_once(new_request(), opts, response) {
        Err(Http10SendError::HeadersTooLarge(64)) => {}
        other => panic!("expected HeadersTooLarge, got: {other:?}"),
    }
}

#[test]
fn err_on_content_length_over_limit() {
    let response = b"HTTP/1.0 200 OK\r\nContent-Length: 11\r\n\r\nhello world";
    let opts = HttpSendOptions {
        max_body_len: 5,
        ..HttpSendOptions::default()
    };

    match test_once(new_request(), opts, response) {
        Err(Http10SendError::BodyTooLarge(5)) => {}
        other => panic!("expected BodyTooLarge, got: {other:?}"),
    }
}

#[test]
fn err_on_read_to_eof_body_over_limit() {
    let response = b"HTTP/1.0 200 OK\r\n\r\nhello world";
    let opts = HttpSendOptions {
        max_body_len: 5,
        ..HttpSendOptions::default()
    };

    match test_once(new_request(), opts, response) {
        Err(Http10SendError::BodyTooLarge(5)) => {}
        other => panic!("expected BodyTooLarge, got: {other:?}"),
    }
}

#[test]
fn err_on_eof_before_content_length() {
    let response = b"HTTP/1.0 200 OK\r\nContent-Length: 11\r\n\r\nhello";

    match test_once(new_request(), HttpSendOptions::default(), response) {
        Err(Http10SendError::Eof) => {}
        other => panic!("expected Eof, got: {other:?}"),
    }
}

#[test]
fn body_empty_on_head() {
    let mut request = new_request();
    request.method = "HEAD".into();

    let response = b"HTTP/1.0 200 OK\r\nContent-Length: 1234\r\n\r\n";

    match test_once(request, HttpSendOptions::default(), response) {
        Ok(out) => assert!(out.response.body.is_empty()),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn keep_alive_false_after_read_to_eof() {
    let response = b"HTTP/1.0 200 OK\r\nConnection: keep-alive\r\n\r\nhello";

    match test_once(new_request(), HttpSendOptions::default(), response) {
        Ok(out) => {
            assert_eq!(out.response.body, b"hello");
            assert!(!out.keep_alive);
        }
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn err_on_conflicting_content_length() {
    let response = b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\nContent-Length: 5\r\n\r\nhello";

    match test_once(new_request(), HttpSendOptions::default(), response) {
        Err(Http10SendError::InvalidContentLength(len)) => assert_eq!(len, "2, 5"),
        other => panic!("expected InvalidContentLength, got: {other:?}"),
    }
}

#[test]
fn err_on_endless_interim_responses() {
    let mut reads = 0;
    let request = new_request();
    let send = http10_send(IO, HANDLE, &request, HttpSendOptions::default());

    let sent = scripted::run(send, || {
        reads += 1;
        assert!(reads <= 1000, "still reading after 1000 interim responses");
        b"HTTP/1.1 102 Processing\r\n\r\n"
    });

    match sent.output {
        Err(Http10SendError::TooManyInterimResponses(_)) => {}
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn err_on_request_head_not_valid() {
    let mut method = HttpRequest::get(url());
    method.method = "GET /x HTTP/1.0\r\n\r\nGET".into();
    let name = HttpRequest::get(url()).header("X-A\r\nX-Injected", "1");
    let value = HttpRequest::get(url()).header("X-A", "1\r\nX-Injected: 2");

    for request in [method, name, value] {
        let send = http10_send(IO, HANDLE, &request, HttpSendOptions::default());
        let run = exchange(send, &[]);
        assert!(run.written.is_empty(), "wrote {:?}", run.written);

        match run.output {
            Err(Http10SendError::InvalidRequest(_)) => {}
            other => panic!("expected InvalidRequest, got: {other:?}"),
        }
    }
}

/// A 101 hands the connection to another protocol: it never serves
/// another HTTP exchange.
#[test]
fn switching_protocols_never_reusable() {
    let response = b"HTTP/1.0 101 Switching Protocols\r\nConnection: keep-alive, Upgrade\r\nUpgrade: other\r\n\r\n";

    match test(response) {
        Ok(out) => {
            assert_eq!(*out.response.status, 101);
            assert!(!out.keep_alive, "a switched connection is reusable");
        }
        other => panic!("unexpected result: {other:?}"),
    }
}

/// RFC 9112 §6.1: an HTTP/1.0 message carrying Transfer-Encoding has a
/// faulty framing, its connection closed after it.
#[test]
fn transfer_encoding_never_reusable() {
    let response = b"HTTP/1.0 200 OK\r\nConnection: keep-alive\r\nTransfer-Encoding: chunked\r\nContent-Length: 5\r\n\r\nhello";

    match test(response) {
        Ok(out) => assert!(!out.keep_alive, "HTTP/1.0 with Transfer-Encoding reusable"),
        other => panic!("unexpected result: {other:?}"),
    }
}

mod send {
    use io_free::io::Io;
    use io_http::{
        rfc1945::send::*,
        rfc9110::{
            request::HttpRequest,
            send::{HttpSendOptions, HttpSendOutput},
        },
    };
    use io_net::Net;

    use crate::scripted::{HANDLE, Run, exchange};

    fn send(reads: &[&[u8]]) -> Run<Result<HttpSendOutput, Http10SendError>> {
        let request = HttpRequest::get("http://example.com".try_into().unwrap());
        let opts = HttpSendOptions::default();
        exchange(http10_send(Io::<Net>::new(), HANDLE, &request, opts), reads)
    }

    #[test]
    fn body_length_completes() {
        let run = send(&[b"HTTP/1.0 200 OK\r\nContent-Length: 5\r\n\r\nhello"]);
        assert_eq!(run.written, b"GET / HTTP/1.0\r\ncontent-length: 0\r\n\r\n");

        let out = run.output.unwrap();
        assert_eq!(out.response.version, "HTTP/1.0");
        assert_eq!(*out.response.status, 200);
        assert_eq!(out.response.body, b"hello");
        assert!(!out.keep_alive);
    }

    #[test]
    fn body_eof_completes() {
        let out = send(&[b"HTTP/1.0 200 OK\r\n\r\nhello ", b"world"])
            .output
            .unwrap();
        assert_eq!(out.response.body, b"hello world");
        assert!(!out.keep_alive);
    }

    #[test]
    fn keep_alive_when_server_says_so() {
        let reply = b"HTTP/1.0 200 OK\r\nConnection: keep-alive\r\nContent-Length: 0\r\n\r\n";
        assert!(send(&[reply]).output.unwrap().keep_alive);
    }

    #[test]
    fn invalid_content_length_errors() {
        let reply = b"HTTP/1.0 200 OK\r\nContent-Length: notanumber\r\n\r\n";
        let err = send(&[reply]).output.unwrap_err();
        let Http10SendError::InvalidContentLength(s) = err else {
            panic!("expected InvalidContentLength, got {err:?}");
        };
        assert_eq!(s, "notanumber");
    }
}
