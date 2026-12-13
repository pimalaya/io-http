#![no_main]

//! Coverage-guided fuzz target for the response parsers. The oracle:
//! whatever a server sends, the HTTP/1.0 and HTTP/1.1 exchanges, the
//! streaming chunk decoder and the event stream parser answer or fail,
//! never panic, never spin on EOF, never return more than the limits they
//! were given, and return the same thing whether the bytes come split or
//! whole (the chunk decoder the same bytes, its pieces following the
//! reads, a failing body handing over a prefix of the other). The
//! challenge parser never panics and never returns a nameless scheme or
//! parameter.

use std::{fmt::Display, future::Future, pin::pin};

use arbitrary::Arbitrary;
use io_free::{
    buffer::{Handle, HostBuffers, ReadBuffer},
    io::Io,
    pump::{Pump, PumpState},
};
use io_http::{
    rfc1945::send::http10_send,
    rfc9110::{challenge::HttpChallenge, request::HttpRequest, send::*},
    rfc9112::{chunk_stream::Http11ChunksReadStream, send::http11_send},
    sse::frame::*,
};
use io_net::{Net, NetAnswer, NetOutput, NetReadParams, NetYield};
use libfuzzer_sys::fuzz_target;
use url::Url;

/// How many reads a coroutine may still ask for once EOF was reported.
const MAX_READS_AFTER_EOF: usize = 2;

/// The handle every exchange runs on.
const HANDLE: Handle = Handle(0);

/// An exchange as its caller sees it, the bytes left past it excluded.
#[derive(Debug, PartialEq)]
enum Exchange {
    Response {
        redirect: Option<Url>,
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        keep_alive: bool,
    },
    Err(String),
}

#[derive(Arbitrary, Debug)]
struct Input {
    max_headers_len: u16,
    max_body_len: u16,
    reads: Vec<Vec<u8>>,
}

fuzz_target!(|input: Input| {
    let opts = HttpSendOptions {
        max_headers_len: usize::from(input.max_headers_len),
        max_body_len: usize::from(input.max_body_len),
    };

    let whole = input.reads.concat();
    let whole: Vec<&[u8]> = [whole.as_slice()].into_iter().collect();
    let split: Vec<&[u8]> = input.reads.iter().map(Vec::as_slice).collect();

    let url = Url::parse("http://example.com/").unwrap();
    let request = HttpRequest::get(url.clone()).header("Host", "example.com");

    let exchange = |reads: &[&[u8]]| {
        let sent = run(http11_send(Io::<Net>::new(), HANDLE, &request, opts), reads);
        check_send(&url, sent, opts.max_body_len)
    };

    assert_eq!(exchange(&split), exchange(&whole));

    let exchange = |reads: &[&[u8]]| {
        let sent = run(http10_send(Io::<Net>::new(), HANDLE, &request, opts), reads);
        check_send(&url, sent, opts.max_body_len)
    };

    assert_eq!(exchange(&split), exchange(&whole));

    let chunks = |reads: &[&[u8]]| run(check_chunk_stream(opts.max_body_len), reads);
    let ((split_body, split_end), (whole_body, whole_end)) = (chunks(&split), chunks(&whole));
    assert_eq!(split_end, whole_end);

    match split_end {
        None => assert_eq!(split_body, whole_body),
        Some(_) => {
            assert!(split_body.starts_with(&whole_body) || whole_body.starts_with(&split_body))
        }
    }

    let events = |reads: &[&[u8]]| parse_events(reads, opts.max_headers_len, opts.max_body_len);
    assert_eq!(events(&split), events(&whole));

    for read in &split {
        for challenge in HttpChallenge::parse_all(&String::from_utf8_lossy(read)) {
            let is_token_end = |c: char| c.is_ascii_whitespace() || c == '=';

            assert!(!challenge.scheme.is_empty());
            assert!(!challenge.scheme.contains(is_token_end));
            assert!(challenge.params.iter().all(|(name, _)| !name.is_empty()));
        }
    }
});

/// Runs `coroutine`, taking every write and handing `reads` in order,
/// the empty ones skipped, then the end of the stream a few times at
/// most.
fn run<F: Future>(coroutine: F, reads: &[&[u8]]) -> F::Output {
    let coroutine = pin!(coroutine);
    let mut pump = Pump::<Net, _, _>::new(coroutine, ReadBuffer::new(64, 1 << 20));
    let mut reads = reads.iter().filter(|r| !r.is_empty());
    let mut reads_after_eof = 0;

    loop {
        match pump.resume() {
            PumpState::Yielded {
                request: NetYield::Write(_),
                answer,
            } => answer.reply(NetOutput::Write(Ok(()))),
            PumpState::Yielded {
                request: NetYield::Read(NetReadParams { handle, .. }),
                mut answer,
            } => {
                let mut rest: &[u8] = match reads.next() {
                    Some(read) => read,
                    None => {
                        reads_after_eof += 1;
                        assert!(reads_after_eof <= MAX_READS_AFTER_EOF, "spins on EOF");
                        b""
                    }
                };

                loop {
                    let spare = answer.spare(handle).expect("read buffer full");
                    let n = spare.len().min(rest.len());
                    spare[..n].copy_from_slice(&rest[..n]);
                    rest = &rest[n..];

                    if rest.is_empty() {
                        answer.filled(handle, n);
                        break;
                    }

                    answer.buffers().filled(handle, n);
                }
            }
            PumpState::Yielded { .. } => panic!("an exchange only reads and writes"),
            PumpState::Complete(output) => break output,
        }
    }
}

fn check_send<E: Display>(
    url: &Url,
    sent: Result<HttpSendOutput, E>,
    max_body_len: usize,
) -> Exchange {
    let out = match sent {
        Ok(out) => out,
        Err(err) => return Exchange::Err(err.to_string()),
    };

    assert!(out.response.body.len() <= max_body_len);
    let redirect = HttpRedirect::from_response(url, &out.response).map(|r| r.url);

    Exchange::Response {
        redirect,
        status: *out.response.status,
        headers: out.response.headers,
        body: out.response.body,
        keep_alive: out.keep_alive,
    }
}

/// Reads every piece of a chunked body, bounded per chunk by `max_len`;
/// gives the pieces concatenated and how the stream ended.
async fn check_chunk_stream(max_len: usize) -> (Vec<u8>, Option<String>) {
    let mut chunks = Http11ChunksReadStream::default();
    chunks.max_chunk_len = max_len;

    let mut body = Vec::new();

    loop {
        match chunks.next(Io::<Net>::new(), HANDLE).await {
            Ok(Some(piece)) => {
                assert!(!piece.is_empty() && piece.len() <= max_len);
                body.extend(piece);
            }
            Ok(None) => return (body, None),
            Err(err) => return (body, Some(err.to_string())),
        }
    }
}

fn parse_events(
    reads: &[&[u8]],
    max_line_len: usize,
    max_event_len: usize,
) -> (Vec<SseFrame>, Option<SseFrameParserError>) {
    let mut parser = SseFrameParser::default();
    parser.max_line_len = max_line_len;
    parser.max_event_len = max_event_len;

    let mut frames = Vec::new();

    for read in reads {
        parser.feed(read);

        loop {
            match parser.next_frame() {
                Ok(Some(frame)) => {
                    assert!(frame.data.len() <= max_event_len);
                    assert!(frame.event.as_ref().is_none_or(|e| e.len() <= max_line_len));
                    assert!(frame.id.as_ref().is_none_or(|id| id.len() <= max_line_len));
                    frames.push(frame);
                }
                Ok(None) => break,
                Err(err) => return (frames, Some(err)),
            }
        }
    }

    (frames, None)
}
