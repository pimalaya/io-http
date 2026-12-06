//! Tests for the W3C Server-Sent Events client.
//!
//! Drives [`HttpClientStd::send_streaming`] against a loopback server
//! that replays a pre-crafted response, then closes the connection.

#![cfg(feature = "std")]

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    str::from_utf8,
    thread::{self, JoinHandle},
};

use io_http::{
    client::{HttpClientError, HttpClientStd, SseStream},
    coroutine::HttpSendError,
    rfc9110::request::HttpRequest,
    rfc9112::send::Http11SendError,
    sse::frame::{SSE_DEFAULT_MAX_LINE_LEN, SseFrameParserError},
};
use pimalaya_stream::{net::NetHost, proxy::Proxy, tls::Tls};
use url::Url;

/// A server answering one connection with `response`, giving back the
/// request it read.
fn serve(response: &[u8]) -> (Url, JoinHandle<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/sse", listener.local_addr().unwrap())).unwrap();
    let response = response.to_vec();

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_head(&mut stream);
        stream.write_all(&response).unwrap();
        request
    });

    (url, server)
}

/// Reads up to the end of a request head.
fn read_head(stream: &mut TcpStream) -> Vec<u8> {
    let mut request = Vec::new();
    let mut byte = [0];

    while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
        request.push(byte[0]);
    }

    request
}

fn client() -> HttpClientStd {
    HttpClientStd::new(NetHost::new(Tls::default(), Proxy::None))
}

fn request(url: Url) -> HttpRequest {
    HttpRequest::get(url).header("Accept", "text/event-stream")
}

fn open(response: &[u8]) -> (JoinHandle<Vec<u8>>, Result<SseStream, HttpClientError>) {
    let (url, server) = serve(response);
    let result = client().send_streaming(request(url));
    (server, result)
}

#[test]
fn writes_request_and_parses_headers() {
    let response = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n";
    let (server, sse) = open(response);
    let sse = sse.expect("send_streaming");

    assert_eq!(*sse.response().status, 200);
    assert_eq!(
        sse.response().header("content-type"),
        Some("text/event-stream")
    );
    assert!(sse.keep_alive());

    let written = server.join().unwrap();
    let written = from_utf8(&written).unwrap();
    assert!(written.starts_with("GET /sse HTTP/1.1\r\n"));
    assert!(written.contains("Accept: text/event-stream"));
}

#[test]
fn skips_interim_response() {
    let response = b"HTTP/1.1 103 Early Hints\r\nLink: </s.css>\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nB\r\ndata: one\n\n\r\n0\r\n\r\n";
    let (_server, sse) = open(response);
    let mut sse = sse.expect("send_streaming");

    assert_eq!(*sse.response().status, 200);
    assert_eq!(sse.next_frame().unwrap().expect("frame").data, "one");
}

#[test]
fn rejects_invalid_request_before_writing() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/sse", listener.local_addr().unwrap())).unwrap();
    let request = request(url).header("X-A", "1\r\nX-Injected: 2");

    match client().send_streaming(request) {
        Err(HttpClientError::Send(HttpSendError::Send(Http11SendError::InvalidRequest(_)))) => {}
        Err(err) => panic!("unexpected error: {err:?}"),
        Ok(_) => panic!("expected InvalidRequest"),
    }

    listener.set_nonblocking(true).unwrap();
    assert!(listener.accept().is_err(), "the client connected");
}

#[test]
fn rejects_non_chunked_response() {
    let response =
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 0\r\n\r\n";
    let (_mock, sse) = open(response);

    match sse {
        Err(HttpClientError::StreamingNotChunked(code)) => assert_eq!(code, 200),
        Err(err) => panic!("unexpected error: {err:?}"),
        Ok(_) => panic!("expected StreamingNotChunked"),
    }
}

/// The layer streams a `gzip, chunked` body, still compressed: the
/// event parser cannot read it.
#[test]
fn rejects_compressed_chunked_response() {
    let response = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: gzip, chunked\r\n\r\n0\r\n\r\n";
    let (_mock, sse) = open(response);

    match sse {
        Err(HttpClientError::StreamingNotChunked(code)) => assert_eq!(code, 200),
        Err(err) => panic!("unexpected error: {err:?}"),
        Ok(_) => panic!("expected StreamingNotChunked"),
    }
}

#[test]
fn single_event_frame() {
    let body = "13\r\ndata: hello world\n\n\r\n0\r\n\r\n";
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n{body}"
    );
    let (_mock, sse) = open(response.as_bytes());
    let mut sse = sse.unwrap();

    let frame = sse.next_frame().unwrap().expect("frame");
    assert_eq!(frame.data, "hello world");

    assert!(sse.next_frame().unwrap().is_none());
}

#[test]
fn multiple_events_across_chunks() {
    let body = "B\r\ndata: one\n\n\r\nB\r\ndata: two\n\n\r\n0\r\n\r\n";
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n{body}"
    );
    let (_mock, sse) = open(response.as_bytes());
    let sse = sse.unwrap();

    let frames: Vec<_> = sse.collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].data, "one");
    assert_eq!(frames[1].data, "two");
}

#[test]
fn one_event_split_across_two_chunks() {
    let body = "7\r\ndata: h\r\nC\r\nello world\n\n\r\n0\r\n\r\n";
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n{body}"
    );
    let (_mock, sse) = open(response.as_bytes());
    let mut sse = sse.unwrap();

    let frame = sse.next_frame().unwrap().expect("frame");
    assert_eq!(frame.data, "hello world");
}

#[test]
fn event_with_id_and_type() {
    let body = "1E\r\nevent: state\nid: 42\ndata: ok\n\n\r\n0\r\n\r\n";
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n{body}"
    );
    let (_mock, sse) = open(response.as_bytes());
    let mut sse = sse.unwrap();

    let frame = sse.next_frame().unwrap().expect("frame");
    assert_eq!(frame.event.as_deref(), Some("state"));
    assert_eq!(frame.id.as_deref(), Some("42"));
    assert_eq!(frame.data, "ok");
    assert_eq!(sse.last_event_id(), Some("42"));
}

#[test]
fn comment_lines_are_skipped() {
    let body = "E\r\n: keep-alive\n\n\r\nA\r\ndata: hi\n\n\r\n0\r\n\r\n";
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n{body}"
    );
    let (_mock, sse) = open(response.as_bytes());
    let mut sse = sse.unwrap();

    let frame = sse.next_frame().unwrap().expect("frame");
    assert_eq!(frame.data, "hi");
}

#[test]
fn err_on_line_over_limit() {
    let line = "a".repeat(SSE_DEFAULT_MAX_LINE_LEN + 1);
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n{:X}\r\n{line}\r\n0\r\n\r\n",
        line.len()
    );
    let (_mock, sse) = open(response.as_bytes());
    let mut sse = sse.unwrap();

    match sse.next_frame() {
        Err(HttpClientError::SseFrameParser(SseFrameParserError::LineTooLarge(len))) => {
            assert_eq!(len, SSE_DEFAULT_MAX_LINE_LEN)
        }
        other => panic!("expected LineTooLarge, got {other:?}"),
    }

    assert!(sse.next_frame().unwrap().is_none());
}
