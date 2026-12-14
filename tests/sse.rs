//! # Server-Sent Events
//!
//! [`SseStream`] opened and read through an [`HttpLayer`], driven by hand:
//! each network request answered in process by the scripted host.

#![cfg(feature = "client")]

extern crate alloc;

mod scripted;

use core::{future::Future, str::from_utf8};

use alloc::{format, vec::Vec};

use io_free::io::Io;
use io_http::{
    client::{error::HttpClientError, sse::SseStream},
    layer::HttpLayer,
    rfc9110::request::HttpRequest,
    sse::frame::{SSE_DEFAULT_MAX_LINE_LEN, SseFrame, SseFrameParserError},
};
use io_net::{Net, connect::NetEndpoint};
use url::Url;

use crate::scripted::{HANDLE, Run, Step, script};

const NET: Io<Net> = Io::new();

const HEAD: &str =
    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";

fn request() -> HttpRequest {
    let url = Url::parse("http://example.com/sse").unwrap();
    HttpRequest::get(url).header("Accept", "text/event-stream")
}

fn connect() -> Step<'static> {
    let host = "example.com".into();
    Step::Connect(NetEndpoint::Tcp { host, port: 80 })
}

/// Opens the stream of `response` through a new layer, then runs `then`
/// on it, the network requests answered by `steps`.
fn open_then<T, F>(
    response: &[u8],
    close: bool,
    then: impl FnOnce(SseStream, HttpLayer) -> F,
) -> Run<Result<T, HttpClientError>>
where
    F: Future<Output = Result<T, HttpClientError>>,
{
    let mut steps = Vec::from([connect(), Step::AnyWrite, Step::Read(response)]);

    if close {
        steps.push(Step::Close(HANDLE));
    }

    let coroutine = async {
        let mut layer = HttpLayer::default();
        let sse = SseStream::open(NET, &mut layer, request()).await?;
        then(sse, layer).await
    };

    script(coroutine, &steps)
}

/// Opens the stream of `body`, a chunked body after [`HEAD`], and reads
/// it `reads` times.
fn read(body: &str, reads: usize) -> Vec<Result<Option<SseFrame>, HttpClientError>> {
    let response = format!("{HEAD}{body}");

    let run = open_then(
        response.as_bytes(),
        false,
        |mut sse, mut layer| async move {
            let mut read = Vec::new();

            for _ in 0..reads {
                read.push(sse.read(NET, &mut layer).await);
            }

            Ok(read)
        },
    );

    run.output.unwrap()
}

fn data(read: &Result<Option<SseFrame>, HttpClientError>) -> &str {
    &read.as_ref().unwrap().as_ref().expect("frame").data
}

#[test]
fn opening_writes_the_request_and_keeps_the_head() {
    let response = format!("{HEAD}0\r\n\r\n");
    let run = open_then(response.as_bytes(), false, |sse, _| async { Ok(sse) });
    let sse = run.output.unwrap();

    assert_eq!(*sse.response().status, 200);
    assert_eq!(
        sse.response().header("content-type"),
        Some("text/event-stream")
    );
    assert!(sse.keep_alive());

    let written = from_utf8(&run.written).unwrap();
    assert!(written.starts_with("GET /sse HTTP/1.1\r\n"));
    assert!(written.contains("Accept: text/event-stream"));
}

/// A sized body is no event stream; read whole, its connection is kept.
#[test]
fn opening_refuses_a_sized_response() {
    let response =
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 0\r\n\r\n";
    let run = open_then(response, false, |sse, _| async { Ok(sse) });

    match run.output {
        Err(HttpClientError::StreamingNotChunked(code)) => assert_eq!(code, 200),
        Err(err) => panic!("unexpected error: {err:?}"),
        Ok(_) => panic!("expected StreamingNotChunked"),
    }
}

/// The layer streams a `gzip, chunked` body still compressed: the event
/// parser cannot read it, and its connection is closed.
#[test]
fn opening_refuses_a_compressed_chunked_response_and_closes_it() {
    let response = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: gzip, chunked\r\n\r\n0\r\n\r\n";
    let run = open_then(response, true, |sse, _| async { Ok(sse) });

    match run.output {
        Err(HttpClientError::StreamingNotChunked(code)) => assert_eq!(code, 200),
        Err(err) => panic!("unexpected error: {err:?}"),
        Ok(_) => panic!("expected StreamingNotChunked"),
    }
}

/// Once the body ended, every read gives nothing.
#[test]
fn reading_gives_the_event_then_nothing() {
    let read = read("13\r\ndata: hello world\n\n\r\n0\r\n\r\n", 3);

    assert_eq!(data(&read[0]), "hello world");
    assert!(read[1].as_ref().unwrap().is_none());
    assert!(read[2].as_ref().unwrap().is_none());
}

#[test]
fn reading_goes_on_across_body_pieces() {
    let read = read("B\r\ndata: one\n\n\r\nB\r\ndata: two\n\n\r\n0\r\n\r\n", 3);

    assert_eq!(data(&read[0]), "one");
    assert_eq!(data(&read[1]), "two");
    assert!(read[2].as_ref().unwrap().is_none());
}

/// A parser error ends the stream: the next read gives nothing.
#[test]
fn reading_a_line_over_the_limit_ends_the_stream() {
    let line = "a".repeat(SSE_DEFAULT_MAX_LINE_LEN + 1);
    let body = format!("{:X}\r\n{line}\r\n0\r\n\r\n", line.len());
    let read = read(&body, 2);

    match &read[0] {
        Err(HttpClientError::SseFrameParser(SseFrameParserError::LineTooLarge(len))) => {
            assert_eq!(*len, SSE_DEFAULT_MAX_LINE_LEN)
        }
        other => panic!("expected LineTooLarge, got {other:?}"),
    }

    assert!(read[1].as_ref().unwrap().is_none());
}
