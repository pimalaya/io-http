//! # Server-Sent Events
//!
//! The event stream parser fed piece by piece, and the std client's
//! [`SseStream`] against a loopback server that replays a pre-crafted
//! response, then closes the connection.
//!
//! [`SseStream`]: io_http::client::std::SseStream

#![cfg(feature = "client")]

extern crate alloc;

use alloc::vec;

use io_http::sse::frame::*;

/// Feeds `arg`, when some, then parses the next event.
fn step(
    parser: &mut SseFrameParser,
    arg: Option<&[u8]>,
) -> Result<Option<SseFrame>, SseFrameParserError> {
    if let Some(bytes) = arg {
        parser.feed(bytes);
    }

    parser.next_frame()
}

fn collect(stream: &[u8]) -> Vec<SseFrame> {
    collect_slices(&[stream])
}

fn collect_slices(slices: &[&[u8]]) -> Vec<SseFrame> {
    let mut parser = SseFrameParser::default();
    let mut frames = Vec::new();

    for slice in slices {
        let mut arg = Some(*slice);

        loop {
            match step(&mut parser, arg.take()) {
                Ok(Some(frame)) => frames.push(frame),
                Ok(None) => break,
                Err(err) => panic!("{err}"),
            }
        }
    }

    frames
}

/// The error a step completed with, `None` when it wants bytes.
fn end(state: Result<Option<SseFrame>, SseFrameParserError>) -> Option<SseFrameParserError> {
    match state {
        Ok(None) => None,
        Ok(Some(frame)) => {
            panic!("got {frame:?}")
        }
        Err(err) => Some(err),
    }
}

#[test]
fn single_data_event() {
    let frames = collect(b"data: hello\n\n");
    assert_eq!(
        frames,
        vec![SseFrame {
            event: None,
            data: "hello".into(),
            id: None,
            retry: None,
        }]
    );
}

#[test]
fn multi_line_data_joined_by_newline() {
    let frames = collect(b"data: hello\ndata: world\n\n");
    assert_eq!(frames[0].data, "hello\nworld");
}

#[test]
fn event_and_id_fields() {
    let frames = collect(b"event: state\ndata: x\nid: 42\n\n");
    assert_eq!(frames[0].event.as_deref(), Some("state"));
    assert_eq!(frames[0].data, "x");
    assert_eq!(frames[0].id.as_deref(), Some("42"));
}

#[test]
fn retry_parsed_when_integer() {
    let frames = collect(b"retry: 5000\ndata: x\n\n");
    assert_eq!(frames[0].retry, Some(5000));
}

#[test]
fn retry_ignored_when_non_integer() {
    let frames = collect(b"retry: hello\ndata: x\n\n");
    assert_eq!(frames[0].retry, None);
}

#[test]
fn comment_lines_ignored() {
    let frames = collect(b": keep-alive\ndata: x\n\n");
    assert_eq!(frames[0].data, "x");
}

#[test]
fn empty_event_no_dispatch() {
    let frames = collect(b"\n\n\n");
    assert!(frames.is_empty());
}

#[test]
fn id_persists_across_events() {
    let mut parser = SseFrameParser::default();
    let mut arg: Option<&[u8]> = Some(b"id: 1\ndata: a\n\ndata: b\n\n");
    let mut frames = Vec::new();

    loop {
        match step(&mut parser, arg.take()) {
            Ok(Some(frame)) => frames.push(frame),
            Ok(None) => break,
            Err(err) => panic!("{err}"),
        }
    }

    assert_eq!(frames[0].id.as_deref(), Some("1"));
    assert_eq!(frames[1].id.as_deref(), Some("1"));
    assert_eq!(parser.last_event_id(), Some("1"));
}

#[test]
fn id_with_null_is_ignored() {
    let mut parser = SseFrameParser::default();
    let stream = b"id: bad\0\ndata: x\n\n";
    let arg: Option<&[u8]> = Some(stream);

    match step(&mut parser, arg) {
        Ok(Some(_)) => {}
        Ok(None) => {
            unreachable!("wants bytes");
        }
        Err(err) => panic!("{err}"),
    }

    assert_eq!(parser.last_event_id(), None);
}

#[test]
fn crlf_line_separator() {
    let frames = collect(b"data: hello\r\n\r\n");
    assert_eq!(frames[0].data, "hello");
}

#[test]
fn bare_cr_line_separator() {
    let frames = collect(b"data: hello\r\rTAIL");
    assert_eq!(frames[0].data, "hello");
}

#[test]
fn bom_stripped_at_stream_start() {
    let frames = collect(b"\xEF\xBB\xBFdata: hello\n\n");
    assert_eq!(frames[0].data, "hello");
}

#[test]
fn bom_split_across_resumes_stripped() {
    let frames = collect_slices(&[b"\xEF\xBB", b"\xBFdata: hello\n\n"]);
    assert_eq!(frames[0].data, "hello");
}

#[test]
fn bom_after_first_line_kept() {
    let frames = collect_slices(&[b"\n", b"\xEF\xBB\xBFdata: hello\n\n"]);
    assert!(frames.is_empty());
}

#[test]
fn field_value_leading_space_stripped() {
    let frames = collect(b"data:  hello\n\n");
    assert_eq!(frames[0].data, " hello");
}

#[test]
fn field_no_value() {
    let frames = collect(b"data\n\n");
    assert_eq!(frames[0].data, "");
}

#[test]
fn incomplete_then_resumed() {
    let mut parser = SseFrameParser::default();
    let mut arg: Option<&[u8]> = Some(b"data: hel");
    let mut frames = Vec::new();

    loop {
        match step(&mut parser, arg.take()) {
            Ok(Some(frame)) => {
                frames.push(frame);
                break;
            }
            Ok(None) => {
                if arg.is_none() {
                    arg = Some(b"lo\n\n");
                } else {
                    break;
                }
            }
            Err(err) => panic!("{err}"),
        }
    }

    assert_eq!(frames[0].data, "hello");
}

#[test]
fn byte_by_byte_matches_whole() {
    let stream = b"event: a\r\ndata: x\r\rdata: y\n: c\r\n\r\nid: 2\rdata: z\r\n\n";
    let bytes: Vec<&[u8]> = stream.chunks(1).collect();
    let frames = collect_slices(&bytes);

    assert_eq!(frames.len(), 3);
    assert_eq!(frames, collect(stream));
}

#[test]
fn partial_line_over_default_limit_errors() {
    let mut parser = SseFrameParser::default();
    let line = vec![b'a'; SSE_DEFAULT_MAX_LINE_LEN + 1];
    let err = SseFrameParserError::LineTooLarge(SSE_DEFAULT_MAX_LINE_LEN);

    let state = step(&mut parser, Some(&line));
    assert_eq!(end(state), Some(err));
}

#[test]
fn unfinished_event_over_default_limit_errors() {
    let mut parser = SseFrameParser::default();
    let lines = b"data: 0123456789abcdef\n".repeat(64 * 1024 + 1);
    let err = SseFrameParserError::EventTooLarge(SSE_DEFAULT_MAX_EVENT_LEN);

    let state = step(&mut parser, Some(&lines));
    assert_eq!(end(state), Some(err));
}

#[test]
fn line_at_limit_passes() {
    let mut parser = SseFrameParser::default();
    parser.max_line_len = 8;

    let state = step(&mut parser, Some(b"data: ab\r"));
    assert_eq!(end(state), None);

    let state = step(&mut parser, Some(b"\n\n"));
    let Ok(Some(frame)) = state else {
        panic!("got {state:?}");
    };
    assert_eq!(frame.data, "ab");
}

#[test]
fn line_over_limit_errors_whole_or_split() {
    let stream = b"data: abc\n\n";
    let err = Some(SseFrameParserError::LineTooLarge(8));

    let mut parser = SseFrameParser::default();
    parser.max_line_len = 8;
    assert_eq!(end(step(&mut parser, Some(stream))), err);

    let mut parser = SseFrameParser::default();
    parser.max_line_len = 8;
    assert_eq!(end(step(&mut parser, Some(&stream[..8]))), None);
    assert_eq!(end(step(&mut parser, Some(&stream[8..9]))), err);
}

#[test]
fn event_at_limit_passes() {
    let mut parser = SseFrameParser::default();
    parser.max_event_len = 5;

    let state = step(&mut parser, Some(b"data: ab\ndata: cd\n\n"));
    let Ok(Some(frame)) = state else {
        panic!("got {state:?}");
    };
    assert_eq!(frame.data, "ab\ncd");
}

#[test]
fn event_over_limit_errors_again_on_resume() {
    let mut parser = SseFrameParser::default();
    parser.max_event_len = 5;

    let state = step(&mut parser, Some(b"data: ab\ndata: cde\n\n"));
    assert_eq!(end(state), Some(SseFrameParserError::EventTooLarge(5)));

    let state = step(&mut parser, Some(b"data: f\n\n"));
    assert_eq!(end(state), Some(SseFrameParserError::EventTooLarge(5)));
}

#[test]
fn empty_data_lines_over_limit_errors() {
    let mut parser = SseFrameParser::default();
    parser.max_event_len = 2;

    let state = step(&mut parser, Some(b"data\ndata\ndata\ndata\n"));
    assert_eq!(end(state), Some(SseFrameParserError::EventTooLarge(2)));
}

#[test]
fn unknown_field_ignored() {
    let frames = collect(b"foobar: x\ndata: y\n\n");
    assert_eq!(frames[0].data, "y");
}

#[test]
fn event_resets_after_dispatch() {
    let frames = collect(b"event: a\ndata: x\n\ndata: y\n\n");
    assert_eq!(frames[0].event.as_deref(), Some("a"));
    assert_eq!(frames[1].event, None);
}

/// The std client's event stream, over a loopback server.
#[cfg(feature = "std")]
mod client {
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        str::from_utf8,
        thread::{self, JoinHandle},
    };

    use io_http::{
        client::{
            error::HttpClientError,
            std::{HttpClientStd, SseStream},
        },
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
            Err(HttpClientError::Send(HttpSendError::Send(Http11SendError::InvalidRequest(_)))) => {
            }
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
}
