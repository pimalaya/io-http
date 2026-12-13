//! # Allocations
//!
//! Tests for what an exchange allocates, as counted by the allocator.
//!
//! The counters are per thread, so that tests running side by side do
//! not see each other, and a reallocation counts as a new block next to
//! the old one, the worst case of a buffer that grows.

#![cfg(feature = "client")]

mod scripted;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    future::Future,
    pin::pin,
};

use io_free::io::Io;
use io_http::{
    coroutine::{
        Http, HttpSendError, HttpSendParams, http_send, http_stream_open, http_stream_read,
    },
    layer::{HttpLayer, http_layer},
    rfc9110::{request::HttpRequest, send::HttpSendOptions},
    rfc9112::send::http11_send,
};
use io_net::{NET_WRITE_CHUNK, Net};
use url::Url;

use crate::scripted::{HANDLE, HostOptions, exchange, exchange_with};

const BODY_LEN: usize = 4 * 1024 * 1024;

#[global_allocator]
static ALLOCATOR: Counting = Counting;

thread_local! {
    static LIVE: Cell<usize> = const { Cell::new(0) };
    static PEAK: Cell<usize> = const { Cell::new(0) };
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

// SAFETY: every block comes from and returns to the system allocator
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = LIVE.try_with(|live| {
            live.set(live.get().wrapping_add(layout.size()));
            let _ = PEAK.try_with(|peak| peak.set(peak.get().max(live.get())));
        });
        let _ = ALLOCS.try_with(|allocs| allocs.set(allocs.get() + 1));

        // SAFETY: the caller upholds the contract of `alloc`
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let _ = LIVE.try_with(|live| live.set(live.get().wrapping_sub(layout.size())));

        // SAFETY: the caller upholds the contract of `dealloc`
        unsafe { System.dealloc(ptr, layout) }
    }
}

/// Runs `work`; returns its value, the peak of live bytes above what
/// was live at the start, and the number of allocations.
fn measure<T>(work: impl FnOnce() -> T) -> (T, usize, usize) {
    let live = LIVE.get();
    let allocs = ALLOCS.get();
    PEAK.set(live);

    let value = work();

    (value, PEAK.get() - live, ALLOCS.get() - allocs)
}

/// Receives `response` in reads of `read_len` bytes, returns the body.
fn receive(response: &[u8], read_len: usize) -> Vec<u8> {
    let url = Url::parse("http://example.com/").unwrap();
    let request = HttpRequest::get(url);
    let send = http11_send(
        Io::<Net>::new(),
        HANDLE,
        &request,
        HttpSendOptions::default(),
    );
    let reads: Vec<&[u8]> = response.chunks(read_len).collect();

    match exchange(send, &reads).output {
        Ok(out) => out.response.body,
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn content_length_body_held_once() {
    let mut response =
        format!("HTTP/1.1 200 OK\r\nContent-Length: {BODY_LEN}\r\n\r\n").into_bytes();
    response.resize(response.len() + BODY_LEN, b'x');

    let (body, peak, _) = measure(|| receive(&response, 16 * 1024));

    assert_eq!(body.len(), BODY_LEN);
    assert!(peak < BODY_LEN + BODY_LEN / 8, "peak of {peak} bytes");
}

#[test]
fn one_chunk_body_held_once() {
    let head = format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{BODY_LEN:x}\r\n");
    let mut response = head.into_bytes();
    response.resize(response.len() + BODY_LEN, b'x');
    response.extend(b"\r\n0\r\n\r\n");

    let (body, peak, _) = measure(|| receive(&response, 16 * 1024));

    assert_eq!(body.len(), BODY_LEN);
    assert!(peak < BODY_LEN + BODY_LEN / 8, "peak of {peak} bytes");
}

#[test]
fn request_body_copied_once() {
    let url = Url::parse("http://example.com/").unwrap();
    let request = HttpRequest::get(url)
        .header("Content-Type", "application/octet-stream")
        .body(vec![b'x'; BODY_LEN]);

    let (bytes, peak, _) = measure(|| request.to_http_11_vec().unwrap());

    assert!(bytes.len() > BODY_LEN);
    assert!(peak < BODY_LEN + BODY_LEN / 8, "peak of {peak} bytes");
}

#[test]
fn head_read_byte_by_byte_not_parsed_at_each_read() {
    let mut response = b"HTTP/1.1 200 OK\r\n".to_vec();
    for n in 0..20 {
        response.extend(format!("X-Header-{n}: {}\r\n", "v".repeat(400)).bytes());
    }
    response.extend(b"Content-Length: 2\r\n\r\nok");

    let (body, _, allocs) = measure(|| receive(&response, 1));

    assert_eq!(body, b"ok");
    assert!(
        allocs < 200,
        "{allocs} allocations for {} reads",
        response.len()
    );
}

/// A response of [`BODY_LEN`] bytes in one chunk when `chunked`, else
/// with its length.
fn large_response(chunked: bool) -> Vec<u8> {
    let head = match chunked {
        true => format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{BODY_LEN:x}\r\n"),
        false => format!("HTTP/1.1 200 OK\r\nContent-Length: {BODY_LEN}\r\n\r\n"),
    };

    let mut response = head.into_bytes();
    response.resize(response.len() + BODY_LEN, b'x');

    if chunked {
        response.extend(b"\r\n0\r\n\r\n");
    }

    response
}

/// Runs `inner`, a coroutine over the HTTP requests, through the layer,
/// the server sending `response` in reads of 16 KiB.
fn through_layer<F: Future>(inner: F, response: &[u8]) -> F::Output {
    let inner = pin!(inner);
    let mut layer = HttpLayer::default();
    let reads: Vec<&[u8]> = response.chunks(16 * 1024).collect();
    exchange(http_layer(Io::<Net>::new(), inner, &mut layer), &reads).output
}

fn params() -> HttpSendParams {
    HttpSendParams::new(HttpRequest::get(Url::parse("http://example.com/").unwrap()))
}

#[test]
fn layer_body_held_once() {
    for chunked in [false, true] {
        let response = large_response(chunked);
        let send = http_send(Io::<Http>::new(), params());

        let (sent, peak, _) = measure(|| through_layer(send, &response));

        assert_eq!(sent.unwrap().body.len(), BODY_LEN);
        assert!(peak < BODY_LEN + BODY_LEN / 8, "peak of {peak} bytes");
    }
}

#[test]
fn streamed_body_never_held_whole() {
    for chunked in [false, true] {
        let response = large_response(chunked);

        let stream = async {
            let io = Io::<Http>::new();
            let head = http_stream_open(io, params()).await?;
            let mut len = 0;

            while let Some(piece) = http_stream_read(io, head.stream).await? {
                len += piece.len();
            }

            Ok::<_, HttpSendError>(len)
        };

        let (len, peak, _) = measure(|| through_layer(stream, &response));

        assert_eq!(len.unwrap(), BODY_LEN);
        assert!(peak < BODY_LEN / 16, "peak of {peak} bytes");
    }
}

/// A request of [`BODY_LEN`] bytes goes in writes of at most
/// [`NET_WRITE_CHUNK`], its body never copied whole beside it: the host drops
/// each write once measured.
#[test]
fn request_written_in_chunks_never_copied_whole() {
    let url = Url::parse("http://example.com/").unwrap();
    let request = HttpRequest {
        method: "PUT".into(),
        ..HttpRequest::get(url)
    };
    let request = request.body(vec![b'x'; BODY_LEN]);
    let response: &[u8] = b"HTTP/1.1 204 No Content\r\n\r\n";
    let opts = HostOptions {
        keep_written: false,
        ..HostOptions::default()
    };

    let (run, peak, _) = measure(|| {
        let send = http11_send(
            Io::<Net>::new(),
            HANDLE,
            &request,
            HttpSendOptions::default(),
        );
        exchange_with(send, &[response], opts)
    });

    assert_eq!(*run.output.unwrap().response.status, 204);
    assert!(
        run.largest_write <= NET_WRITE_CHUNK,
        "write of {}",
        run.largest_write
    );
    assert!(peak < BODY_LEN / 16, "peak of {peak} bytes");
}
