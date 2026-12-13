//! # HTTP/1.1 exchange
//!
//! Tests for RFC 9112: HTTP/1.1 message syntax, the exchange, the head
//! reader and both chunked decoders.
//!
//! Every test drives a coroutine against scripted reads in memory. No
//! network connection is made.

#![cfg(feature = "client")]

extern crate alloc;

mod scripted;

use io_free::io::Io;
use io_http::{
    rfc9110::{
        request::{HttpRequest, HttpRequestError},
        send::*,
    },
    rfc9112::{
        chunk::{Http11ChunksReadError, Http11ChunksReadOptions, http11_chunks_read},
        chunk_stream::{Http11ChunksReadStream, Http11ChunksReadStreamError},
        read_headers::HTTP11_MAX_INTERIM_RESPONSES,
        send::{Http11SendError, http11_send},
    },
};
use io_net::Net;
use url::Url;

use crate::scripted::{HANDLE, exchange, exchange_fixed};

const IO: Io<Net> = Io::new();

type Sent = Result<HttpSendOutput, Http11SendError>;

fn url() -> Url {
    Url::parse("http://example.com/").unwrap()
}

/// Sends a GET, the server answering `response`, then the end of the
/// stream.
fn test(response: &'static [u8]) -> Sent {
    test_once(new_request(), HttpSendOptions::default(), response)
}

/// The redirect `sent` points to, with its response.
fn redirect(sent: Sent) -> Option<(HttpRedirect, HttpSendOutput)> {
    let out = sent.ok()?;
    let redirect = HttpRedirect::from_response(&url(), &out.response)?;
    Some((redirect, out))
}

#[test]
fn http10_response_version_and_connection() {
    let response = b"HTTP/1.0 200 OK\r\nContent-Length: 0\r\n\r\n";

    match test(response) {
        Ok(out) => {
            assert_eq!(out.response.version, "HTTP/1.0");
            assert!(!out.keep_alive);
        }
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn body_content_length() {
    let response = b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\nhello world";

    match test(response) {
        Ok(out) => assert_eq!(out.response.body, b"hello world"),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn body_chunked() {
    let response =
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";

    match test(response) {
        Ok(out) => assert_eq!(out.response.body, b"hello world"),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn body_read_to_eof() {
    let response = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nhello world";

    match test(response) {
        Ok(out) => assert_eq!(out.response.body, b"hello world"),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn body_empty_on_204() {
    let response = b"HTTP/1.1 204 No Content\r\n\r\n";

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
    let response = b"HTTP/1.1 304 Not Modified\r\n\r\n";

    match test(response) {
        Ok(out) => {
            assert_eq!(*out.response.status, 304);
            assert!(out.response.body.is_empty());
        }
        other => panic!("unexpected result: {other:?}"),
    }
}

/// No Content-Length, so the body falls back to read-to-EOF: it must be
/// the raw wire bytes, not the decoded chunk payload.
#[test]
fn body_chunked_ignored_on_http10_response() {
    let response = b"HTTP/1.0 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n";

    match test(response) {
        Ok(out) => assert_ne!(out.response.body, b"hello"),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn keep_alive_true_by_default_on_http11() {
    let response = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";

    match test(response) {
        Ok(out) => assert!(out.keep_alive),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn keep_alive_false_on_connection_close() {
    let response = b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";

    match test(response) {
        Ok(out) => assert!(!out.keep_alive),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn redirect_301_emits_redirect_yield() {
    let response =
        b"HTTP/1.1 301 Moved Permanently\r\nLocation: http://example.com/new\r\nContent-Length: 0\r\n\r\n";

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
        b"HTTP/1.1 302 Found\r\nLocation: http://example.com/other\r\nContent-Length: 0\r\n\r\n";

    match redirect(test(response)) {
        Some((redirect, _)) => assert!(redirect.same_origin),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn redirect_cross_origin_different_host() {
    let response =
        b"HTTP/1.1 302 Found\r\nLocation: http://other.com/\r\nContent-Length: 0\r\n\r\n";

    match redirect(test(response)) {
        Some((redirect, _)) => assert!(!redirect.same_origin),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn redirect_cross_origin_different_scheme() {
    let response =
        b"HTTP/1.1 302 Found\r\nLocation: https://example.com/\r\nContent-Length: 0\r\n\r\n";

    match redirect(test(response)) {
        Some((redirect, _)) => assert!(!redirect.same_origin),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn redirect_without_location_falls_through_to_ok() {
    let response = b"HTTP/1.1 301 Moved Permanently\r\nContent-Length: 0\r\n\r\n";

    match test(response) {
        Ok(out) => {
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

fn test_chunks(encoded: &[u8]) -> Vec<u8> {
    let read = http11_chunks_read(IO, HANDLE, Http11ChunksReadOptions::default());

    match exchange(read, &[encoded]).output {
        Ok(body) => body,
        Err(err) => panic!("unexpected error: {err}"),
    }
}

/// Test case from the Russian Wikipedia page on chunked transfer
/// encoding:
/// <https://ru.wikipedia.org/wiki/Chunked_transfer_encoding>
#[test]
fn chunks_wiki_ru() {
    let encoded = concat!(
        "9\r\n",
        "chunk 1, \r\n",
        "7\r\n",
        "chunk 2\r\n",
        "0\r\n",
        "\r\n",
    );
    assert_eq!(test_chunks(encoded.as_bytes()), b"chunk 1, chunk 2");
}

/// Test case from the French Wikipedia page on chunked transfer
/// encoding:
/// <https://fr.wikipedia.org/wiki/Chunked_transfer_encoding>
#[test]
fn chunks_wiki_fr() {
    let encoded = concat!(
        "27\r\n",
        "Voici les données du premier morceau\r\n\r\n",
        "1C\r\n",
        "et voici un second morceau\r\n\r\n",
        "20\r\n",
        "et voici deux derniers morceaux \r\n",
        "12\r\n",
        "sans saut de ligne\r\n",
        "0\r\n",
        "\r\n",
    );
    let expected = concat!(
        "Voici les données du premier morceau\r\n",
        "et voici un second morceau\r\n",
        "et voici deux derniers morceaux ",
        "sans saut de ligne",
    );
    assert_eq!(test_chunks(encoded.as_bytes()), expected.as_bytes());
}

/// Test case from the frewsxcv/rust-chunked-transfer repository:
/// <https://github.com/frewsxcv/rust-chunked-transfer/blob/main/src/decoder.rs>
#[test]
fn chunks_github_frewsxcv() {
    assert_eq!(
        test_chunks(b"3\r\nhel\r\nb\r\nlo world!!!\r\n0\r\n\r\n"),
        b"hello world!!!"
    );
}

#[test]
fn chunks_single() {
    assert_eq!(test_chunks(b"5\r\nhello\r\n0\r\n\r\n"), b"hello");
}

#[test]
fn chunks_empty_body() {
    assert_eq!(test_chunks(b"0\r\n\r\n"), b"");
}

#[test]
fn chunks_extension_ignored() {
    assert_eq!(
        test_chunks(b"5;ext=ignored\r\nhello\r\n0\r\n\r\n"),
        b"hello"
    );
}

#[test]
fn chunks_size_hex() {
    assert_eq!(test_chunks(b"a\r\n0123456789\r\n0\r\n\r\n"), b"0123456789");
}

/// Drives a send of `request` bounded by `opts` against `response` once,
/// then reports EOF.
fn test_once(request: HttpRequest, opts: HttpSendOptions, response: &[u8]) -> Sent {
    exchange(http11_send(IO, HANDLE, &request, opts), &[response]).output
}

fn new_request() -> HttpRequest {
    HttpRequest::get(url()).header("Host", "example.com")
}

fn with_body_len(max_body_len: usize) -> HttpSendOptions {
    HttpSendOptions {
        max_body_len,
        ..HttpSendOptions::default()
    }
}

#[test]
fn err_on_max_usize_chunk_size() {
    let response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nFFFFFFFFFFFFFFFF\r\n";

    match test_once(new_request(), HttpSendOptions::default(), response) {
        Err(Http11SendError::ReadChunks(Http11ChunksReadError::BodyTooLarge(_))) => {}
        other => panic!("expected BodyTooLarge, got: {other:?}"),
    }

    match test_once(new_request(), with_body_len(usize::MAX), response) {
        Err(Http11SendError::ReadChunks(Http11ChunksReadError::BodyTooLarge(_))) => {}
        other => panic!("expected BodyTooLarge, got: {other:?}"),
    }
}

#[test]
fn err_on_chunked_body_over_limit() {
    let response =
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";

    match test_once(new_request(), with_body_len(8), response) {
        Err(Http11SendError::ReadChunks(Http11ChunksReadError::BodyTooLarge(8))) => {}
        other => panic!("expected BodyTooLarge, got: {other:?}"),
    }
}

#[test]
fn err_on_headers_over_limit() {
    let response = b"HTTP/1.1 200 OK\r\nX-Filler: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n";
    let opts = HttpSendOptions {
        max_headers_len: 64,
        ..HttpSendOptions::default()
    };

    match test_once(new_request(), opts, response) {
        Err(Http11SendError::HeadersTooLarge(64)) => {}
        other => panic!("expected HeadersTooLarge, got: {other:?}"),
    }
}

#[test]
fn err_on_content_length_over_limit() {
    let response = b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\nhello world";

    match test_once(new_request(), with_body_len(5), response) {
        Err(Http11SendError::BodyTooLarge(5)) => {}
        other => panic!("expected BodyTooLarge, got: {other:?}"),
    }
}

#[test]
fn err_on_content_length_overflow() {
    let response = b"HTTP/1.1 200 OK\r\nContent-Length: 99999999999999999999999\r\n\r\n";

    match test(response) {
        Err(Http11SendError::InvalidContentLength(_)) => {}
        other => panic!("expected InvalidContentLength, got: {other:?}"),
    }
}

#[test]
fn err_on_read_to_eof_body_over_limit() {
    let response = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nhello world";

    match test_once(new_request(), with_body_len(5), response) {
        Err(Http11SendError::BodyTooLarge(5)) => {}
        other => panic!("expected BodyTooLarge, got: {other:?}"),
    }
}

#[test]
fn err_on_eof_before_content_length() {
    let response = b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\nhello";

    match test(response) {
        Err(Http11SendError::Eof) => {}
        other => panic!("expected Eof, got: {other:?}"),
    }
}

#[test]
fn err_on_eof_before_last_chunk() {
    let response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhel";

    match test(response) {
        Err(Http11SendError::ReadChunks(Http11ChunksReadError::Eof)) => {}
        other => panic!("expected Eof, got: {other:?}"),
    }
}

#[test]
fn chunks_trailers_consumed() {
    let read = http11_chunks_read(IO, HANDLE, Http11ChunksReadOptions::default());
    let run = exchange(read, &[b"5\r\nhello\r\n0\r\nX-T: 1\r\nX-U: 2\r\n\r\nNEXT"]);

    match run.output {
        Ok(body) => {
            assert_eq!(body, b"hello");
            assert_eq!(run.unread, b"NEXT");
        }
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn err_on_chunk_data_without_crlf() {
    let read = http11_chunks_read(IO, HANDLE, Http11ChunksReadOptions::default());

    match exchange(read, &[b"5\r\nhelloXX0\r\n\r\n"]).output {
        Err(Http11ChunksReadError::InvalidChunkTerminator) => {}
        other => panic!("expected InvalidChunkTerminator, got: {other:?}"),
    }
}

fn trailers_of(max_trailers_len: usize) -> Http11ChunksReadOptions {
    Http11ChunksReadOptions {
        max_trailers_len,
        ..Http11ChunksReadOptions::default()
    }
}

#[test]
fn chunks_trailers_at_limit() {
    let read = http11_chunks_read(IO, HANDLE, trailers_of(8));
    let run = exchange(read, &[b"0\r\nX-T: 1\r\nX:\r\n\r\n"]);

    match run.output {
        Ok(_) => assert!(run.unread.is_empty()),
        other => panic!("unexpected result: {other:?}"),
    }

    let mut chunks = Http11ChunksReadStream::default();
    chunks.max_trailers_len = 8;
    let run = exchange(chunks.next(IO, HANDLE), &[b"0\r\nX-T: 1\r\nX:\r\n\r\n"]);

    match run.output {
        Ok(None) => assert!(run.unread.is_empty()),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn err_on_trailers_over_limit() {
    let read = http11_chunks_read(IO, HANDLE, trailers_of(8));

    match exchange(read, &[b"0\r\nX-T: 1\r\nX:2\r\n\r\n"]).output {
        Err(Http11ChunksReadError::TrailersTooLarge(8)) => {}
        other => panic!("expected TrailersTooLarge, got: {other:?}"),
    }

    let mut chunks = Http11ChunksReadStream::default();
    chunks.max_trailers_len = 8;

    match exchange(chunks.next(IO, HANDLE), &[b"0\r\nX-T: 1\r\nX:2\r\n\r\n"]).output {
        Err(Http11ChunksReadStreamError::TrailersTooLarge(8)) => {}
        other => panic!("expected TrailersTooLarge, got: {other:?}"),
    }
}

type Pieces = (Vec<Vec<u8>>, Result<Vec<u8>, Http11ChunksReadStreamError>);

/// Feeds `encoded` once to the streaming decoder, then reports EOF;
/// gives the pieces, and how it ended with the bytes left past it.
fn test_chunk_stream(encoded: &[u8]) -> Pieces {
    let pieces = async {
        let mut chunks = Http11ChunksReadStream::default();
        let mut pieces = Vec::new();

        loop {
            match chunks.next(IO, HANDLE).await {
                Ok(Some(piece)) => pieces.push(piece),
                Ok(None) => return (pieces, Ok(())),
                Err(err) => return (pieces, Err(err)),
            }
        }
    };

    let run = exchange(pieces, &[encoded]);
    let (pieces, end) = run.output;
    (pieces, end.map(|()| run.unread))
}

#[test]
fn chunk_stream_trailers_consumed() {
    let (frames, end) = test_chunk_stream(b"5\r\nhello\r\n0\r\nX-T: 1\r\nX-U: 2\r\n\r\nNEXT");

    assert_eq!(frames, [b"hello"]);
    assert_eq!(end.unwrap(), b"NEXT");
}

#[test]
fn err_on_chunk_stream_data_without_crlf() {
    let (frames, end) = test_chunk_stream(b"5\r\nhelloXX0\r\n\r\n");

    assert!(frames.is_empty(), "got {frames:?}");
    assert!(
        matches!(
            end,
            Err(Http11ChunksReadStreamError::InvalidChunkTerminator)
        ),
        "got {end:?}"
    );
}

#[test]
fn interim_responses_skipped() {
    let response = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 Early Hints\r\nLink: </s.css>\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";

    match test(response) {
        Ok(out) => {
            assert_eq!(*out.response.status, 200);
            assert_eq!(out.response.header("link"), None);
            assert_eq!(out.response.body, b"ok");
        }
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn body_empty_on_head() {
    let mut request = new_request();
    request.method = "HEAD".into();

    let response = b"HTTP/1.1 200 OK\r\nContent-Length: 1234\r\n\r\n";

    match test_once(request, HttpSendOptions::default(), response) {
        Ok(out) => {
            assert!(out.response.body.is_empty());
            assert!(out.keep_alive);
        }
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn body_chunked_as_final_transfer_coding() {
    let response =
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip, chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n";

    match test(response) {
        Ok(out) => assert_eq!(out.response.body, b"hello"),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn body_chunked_across_transfer_encoding_lines() {
    let response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip\r\nTransfer-Encoding: Chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n";

    match test(response) {
        Ok(out) => assert_eq!(out.response.body, b"hello"),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn err_on_final_transfer_coding_not_chunked() {
    let response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked, gzip\r\n\r\nhello";

    match test(response) {
        Err(Http11SendError::UnsupportedTransferCoding(coding)) => assert_eq!(coding, "gzip"),
        other => panic!("expected UnsupportedTransferCoding, got: {other:?}"),
    }
}

#[test]
fn switching_protocols_ends_at_head() {
    let request = new_request();
    let response: &[u8] = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: other\r\n\r\nRAW";
    let send = http11_send(IO, HANDLE, &request, HttpSendOptions::default());
    let run = exchange(send, &[response]);

    match run.output {
        Ok(out) => {
            assert_eq!(*out.response.status, 101);
            assert!(out.response.body.is_empty());
            assert_eq!(run.unread, b"RAW");
        }
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn err_on_endless_interim_responses() {
    let request = new_request();
    let send = http11_send(IO, HANDLE, &request, HttpSendOptions::default());
    let mut reads = 0;

    let run = scripted::run(send, || {
        reads += 1;
        assert!(reads <= 1000, "still reading after 1000 interim responses");
        b"HTTP/1.1 102 Processing\r\n\r\n"
    });

    match run.output {
        Err(Http11SendError::TooManyInterimResponses(HTTP11_MAX_INTERIM_RESPONSES)) => {}
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn interim_responses_at_limit() {
    let mut response = b"HTTP/1.1 102 Processing\r\n\r\n".repeat(HTTP11_MAX_INTERIM_RESPONSES);
    response.extend(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");

    match test_once(new_request(), HttpSendOptions::default(), &response) {
        Ok(out) => assert_eq!(out.response.body, b"ok"),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn err_on_endless_trailers() {
    let request = new_request();
    let send = http11_send(IO, HANDLE, &request, HttpSendOptions::default());
    let mut head = Some(&b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n"[..]);
    let mut reads = 0;

    let run = scripted::run(send, || {
        reads += 1;
        assert!(reads <= 10_000, "still reading after 10000 trailer fields");
        head.take().unwrap_or(b"X-Trailer: 0123456789abcdef\r\n")
    });

    match run.output {
        Err(Http11SendError::ReadChunks(Http11ChunksReadError::TrailersTooLarge(_))) => {}
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn err_on_endless_chunk_stream_trailers() {
    let mut chunks = Http11ChunksReadStream::default();
    let mut head = Some(&b"0\r\n"[..]);
    let mut reads = 0;

    let run = scripted::run(chunks.next(IO, HANDLE), || {
        reads += 1;
        assert!(reads <= 10_000, "still reading after 10000 trailer fields");
        head.take().unwrap_or(b"X-Trailer: 0123456789abcdef\r\n")
    });

    match run.output {
        Err(Http11ChunksReadStreamError::TrailersTooLarge(_)) => {}
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn body_content_length_on_lone_identity_transfer_coding() {
    let response =
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: Identity\r\nContent-Length: 5\r\n\r\nhello";

    match test(response) {
        Ok(out) => {
            assert_eq!(out.response.body, b"hello");
            assert!(out.keep_alive);
        }
        other => panic!("unexpected result: {other:?}"),
    }
}

/// Starts the exchange of a request whose head is under test, the server
/// silent; gives how it ended and what it wrote.
fn test_request(method: &str, headers: &[(&str, &str)]) -> (Sent, Vec<u8>) {
    let mut request = HttpRequest::get(url());
    request.method = method.into();

    for (name, value) in headers {
        request = request.header(name, value);
    }

    let send = http11_send(IO, HANDLE, &request, HttpSendOptions::default());
    let run = exchange(send, &[]);
    (run.output, run.written)
}

#[test]
fn err_on_header_value_with_line_break_or_nul() {
    for value in ["1\r\nX-Injected: 2", "1\nX-Injected: 2", "1\rX", "1\0"] {
        match test_request("GET", &[("X-A", value)]) {
            (
                Err(Http11SendError::InvalidRequest(HttpRequestError::InvalidHeaderValue(name))),
                w,
            ) => {
                assert_eq!(name, "X-A");
                assert!(w.is_empty());
            }
            other => panic!("expected InvalidHeaderValue for {value:?}, got: {other:?}"),
        }
    }
}

#[test]
fn err_on_header_name_not_token() {
    for name in ["", "X A", "X-A:", "X-A\r\nX-Injected", "X-\u{e9}"] {
        match test_request("GET", &[(name, "1")]) {
            (Err(Http11SendError::InvalidRequest(HttpRequestError::InvalidHeaderName(got))), w) => {
                assert_eq!(got, name);
                assert!(w.is_empty());
            }
            other => panic!("expected InvalidHeaderName for {name:?}, got: {other:?}"),
        }
    }
}

#[test]
fn err_on_method_not_token() {
    for method in ["", "GET /x HTTP/1.1\r\nX-Injected: 2\r\n\r\nGET", "G ET"] {
        match test_request(method, &[]) {
            (Err(Http11SendError::InvalidRequest(HttpRequestError::InvalidMethod(got))), w) => {
                assert_eq!(got, method);
                assert!(w.is_empty());
            }
            other => panic!("expected InvalidMethod for {method:?}, got: {other:?}"),
        }
    }
}

#[test]
fn err_on_request_transfer_encoding() {
    match test_request("POST", &[("Transfer-Encoding", "chunked")]) {
        (
            Err(Http11SendError::InvalidRequest(HttpRequestError::UnsupportedTransferEncoding)),
            w,
        ) => {
            assert!(w.is_empty())
        }
        other => panic!("expected UnsupportedTransferEncoding, got: {other:?}"),
    }
}

#[test]
fn request_head_of_tokens_is_written() {
    let headers = [("X-!#$%&'*+-.^_`|~9", "a\tb \u{e9}"), ("Empty", "")];
    let (_, written) = test_request("M-SEARCH", &headers);
    let head = String::from_utf8(written).unwrap();

    assert!(head.starts_with("M-SEARCH / HTTP/1.1\r\n"));
    assert!(head.contains("\r\nX-!#$%&'*+-.^_`|~9: a\tb \u{e9}\r\nEmpty: \r\n"));
}

#[test]
fn err_on_final_transfer_coding_identity_after_another() {
    let response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked, identity\r\n\r\nhello";

    match test(response) {
        Err(Http11SendError::UnsupportedTransferCoding(coding)) => assert_eq!(coding, "identity"),
        other => panic!("expected UnsupportedTransferCoding, got: {other:?}"),
    }
}

#[test]
fn keep_alive_false_after_read_to_eof() {
    let response = b"HTTP/1.1 200 OK\r\n\r\nhello";

    match test(response) {
        Ok(out) => {
            assert_eq!(out.response.body, b"hello");
            assert!(!out.keep_alive);
        }
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn keep_alive_false_on_close_among_connection_options() {
    for response in [
        &b"HTTP/1.1 200 OK\r\nConnection: TE, Close\r\nContent-Length: 0\r\n\r\n"[..],
        &b"HTTP/1.1 200 OK\r\nConnection: TE\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"[..],
    ] {
        match test_once(new_request(), HttpSendOptions::default(), response) {
            Ok(out) => assert!(!out.keep_alive),
            other => panic!("unexpected result: {other:?}"),
        }
    }
}

#[test]
fn keep_alive_on_http10_needs_keep_alive_option() {
    let response = b"HTTP/1.0 200 OK\r\nConnection: TE\r\nContent-Length: 0\r\n\r\n";

    match test(response) {
        Ok(out) => assert!(!out.keep_alive),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn err_on_conflicting_content_length() {
    for response in [
        &b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 5\r\n\r\nhello"[..],
        &b"HTTP/1.1 200 OK\r\nContent-Length: 2, 5\r\n\r\nhello"[..],
    ] {
        match test_once(new_request(), HttpSendOptions::default(), response) {
            Err(Http11SendError::InvalidContentLength(len)) => assert_eq!(len, "2, 5"),
            other => panic!("expected InvalidContentLength, got: {other:?}"),
        }
    }
}

#[test]
fn body_content_length_repeated() {
    let response = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Length: 5, 5\r\n\r\nhello";

    match test(response) {
        Ok(out) => assert_eq!(out.response.body, b"hello"),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn head_with_more_than_64_headers() {
    let mut response = b"HTTP/1.1 200 OK\r\n".to_vec();
    for n in 0..200 {
        response.extend(format!("X-{n}: v\r\n").bytes());
    }
    response.extend(b"Content-Length: 2\r\n\r\nok");

    match test_once(new_request(), HttpSendOptions::default(), &response) {
        Ok(out) => {
            assert_eq!(out.response.headers.len(), 201);
            assert_eq!(out.response.body, b"ok");
        }
        other => panic!("unexpected result: {other:?}"),
    }
}

/// Runs an exchange over `reads` then EOF, returns how it ended and the
/// body. The bytes left past the response are kept out, they depend on
/// where the reads stop.
fn outcome(reads: &[&[u8]]) -> (String, Vec<u8>) {
    let request = new_request();
    let send = http11_send(IO, HANDLE, &request, HttpSendOptions::default());

    match exchange(send, reads).output {
        Ok(out) => match HttpRedirect::from_response(&url(), &out.response) {
            Some(HttpRedirect { url, same_origin }) => {
                let response = &out.response;
                let keep_alive = out.keep_alive;
                let end = format!("redirect {url} {response:?} {keep_alive} {same_origin}");
                (end, out.response.body)
            }
            None => {
                let end = format!("ok {:?} {}", out.response, out.keep_alive);
                (end, out.response.body)
            }
        },
        Err(err) => (format!("err {err}"), Vec::new()),
    }
}

fn responses() -> Vec<Vec<u8>> {
    let big = "x".repeat(70_000);

    let mut many_headers = b"HTTP/1.1 200 OK\r\n".to_vec();
    for n in 0..200 {
        many_headers.extend(format!("X-{n}: v\r\n").bytes());
    }
    many_headers.extend(b"Content-Length: 2\r\n\r\nok");

    let fixed: [&[u8]; 37] = [
        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Type: text/plain\r\n\r\nhello",
        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5;a=b\r\nhello\r\n0\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: Chunked\r\n\r\nA\r\n0123456789\r\n0\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\nX-T: 1\r\nX-U: 2\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhelloXX0\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\nX-T: 1\r\n",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked, gzip\r\n\r\nhello",
        b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nbody until close",
        b"HTTP/1.1 200 OK\r\nConnection: TE, close\r\nContent-Length: 2\r\n\r\nok",
        b"HTTP/1.1 200 OK\r\n\r\nbody until close",
        b"HTTP/1.0 200 OK\r\nConnection: keep-alive\r\nContent-Length: 2\r\n\r\nok",
        b"HTTP/1.1 204 No Content\r\n\r\n",
        b"HTTP/1.1 304 Not Modified\r\nETag: \"a\"\r\n\r\n",
        b"HTTP/1.1 302 Found\r\nLocation: https://other.example/x\r\nContent-Length: 0\r\n\r\n",
        b"HTTP/1.1 301 Moved\r\nLocation: /c\r\nContent-Length: 2\r\n\r\nhi",
        b"HTTP/1.1 500 Oops\r\nContent-Length: 3\r\n\r\nerr",
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nokHTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nx",
        b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhel",
        b"\x00\xff\r\n\r\nnot http at all",
        b"HTTP/1.1 200 OK\nContent-Length: 2\n\nok",
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 5\r\n\r\nhello",
        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Length: 5\r\n\r\nhello",
        b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n",
        b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
        b"HTTP/1.1 103 Early Hints\r\nLink: </s.css>\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
        b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 102 Processing\r\n\r\n",
        b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: other\r\n\r\nRAW",
        b"HTTP/1.1 200 OK\r\nContent-Length: -1\r\n\r\nx",
        b"HTTP/1.1 200 OK\r\nContent-Length: 99999999999999999999999\r\n\r\nx",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffffff\r\nx\r\n",
        b"HTTP/1.1 200 OK\r\nBroken header\r\nContent-Length: 0\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nX-A: 1\r\n continued\r\nContent-Length: 0\r\n\r\n",
        &many_headers,
    ];

    let mut responses: Vec<Vec<u8>> = fixed.iter().map(|response| response.to_vec()).collect();

    responses.push(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{big}",
            big.len()
        )
        .into_bytes(),
    );
    responses.push(
        format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{big}\r\n0\r\n\r\n",
            big.len()
        )
        .into_bytes(),
    );

    responses
}

#[test]
fn same_outcome_however_the_response_is_split() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize
    };

    for response in responses() {
        let whole = outcome(&[&response]);
        let name = String::from_utf8_lossy(&response[..response.len().min(60)]).into_owned();

        let bytes: Vec<&[u8]> = response.chunks(1).collect();
        assert_eq!(outcome(&bytes), whole, "{name:?} byte by byte");

        let step = (response.len() / 2000).max(1);
        for cut in (1..response.len()).step_by(step) {
            let (head, tail) = response.split_at(cut);
            assert_eq!(outcome(&[head, tail]), whole, "{name:?} cut at {cut}");
        }

        let rounds = if response.len() > 10_000 { 40 } else { 500 };
        for _ in 0..rounds {
            let mut reads: Vec<&[u8]> = Vec::new();
            let mut rest = response.as_slice();

            while !rest.is_empty() {
                let max = rest.len().min(1 + random() % 97);
                let (head, tail) = rest.split_at(1 + random() % max);
                reads.push(head);
                rest = tail;
            }

            assert_eq!(outcome(&reads), whole, "{name:?} split as {reads:?}");
        }
    }
}

/// A 101 hands the connection to another protocol: it never serves
/// another HTTP exchange.
#[test]
fn switching_protocols_never_reusable() {
    let response =
        b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n";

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
fn http10_transfer_encoding_never_reusable() {
    let response = b"HTTP/1.0 200 OK\r\nConnection: keep-alive\r\nTransfer-Encoding: chunked\r\nContent-Length: 5\r\n\r\n5\r\nhello\r\n0\r\n\r\n";

    match test(response) {
        Ok(out) => assert!(!out.keep_alive, "HTTP/1.0 with Transfer-Encoding reusable"),
        other => panic!("unexpected result: {other:?}"),
    }
}

/// RFC 9112 §6.3: a response carrying both Transfer-Encoding and
/// Content-Length may be smuggling another, its connection never reused.
#[test]
fn transfer_encoding_beside_content_length_never_reusable() {
    let response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 5\r\n\r\n5\r\nhello\r\n0\r\n\r\n";

    match test(response) {
        Ok(out) => {
            assert_eq!(out.response.body, b"hello");
            assert!(!out.keep_alive, "both framings and reusable");
        }
        other => panic!("unexpected result: {other:?}"),
    }
}

/// Only 301, 302, 303, 307 and 308 redirect: a 300, 304 or 305 carrying
/// a location does not.
#[test]
fn redirect_only_from_redirect_statuses() {
    for status in [300, 301, 302, 303, 304, 305, 306, 307, 308] {
        let response = io_http::rfc9110::response::HttpResponse {
            status: io_http::rfc9110::status::HttpStatusCode(status),
            version: "HTTP/1.1".into(),
            headers: vec![("location".into(), "/x".into())],
            body: Vec::new(),
        };

        let redirect = HttpRedirect::from_response(&url(), &response);
        let expected = matches!(status, 301 | 302 | 303 | 307 | 308);
        assert_eq!(redirect.is_some(), expected, "status {status}");
    }
}

/// A chunk as large as a host buffer that never grows: the decoder hands
/// its data before the CRLF comes, so the buffer never fills.
#[test]
fn chunk_the_size_of_the_buffer_completes() {
    let opts = HttpSendOptions {
        max_headers_len: 64,
        ..HttpSendOptions::default()
    };
    let data = [b'x'; 128];
    let reads: [&[u8]; 4] = [
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n",
        b"80\r\n",
        &data,
        b"\r\n0\r\n\r\n",
    ];

    let request = new_request();
    let send = http11_send(IO, HANDLE, &request, opts);

    match exchange_fixed(send, &reads, 128).output {
        Ok(out) => assert_eq!(out.response.body, data),
        other => panic!("unexpected result: {other:?}"),
    }
}

#[test]
fn streamed_chunk_the_size_of_the_buffer_completes() {
    let data = [b'x'; 128];
    let reads: [&[u8]; 3] = [b"80\r\n", &data, b"\r\n0\r\n\r\n"];

    let pieces = async {
        let mut chunks = Http11ChunksReadStream::default();
        let mut body = Vec::new();

        while let Some(piece) = chunks.next(IO, HANDLE).await? {
            body.extend(piece);
        }

        Ok::<_, Http11ChunksReadStreamError>(body)
    };

    match exchange_fixed(pieces, &reads, 128).output {
        Ok(body) => assert_eq!(body, data),
        other => panic!("unexpected result: {other:?}"),
    }
}

mod chunk {
    use io_free::io::Io;
    use io_http::rfc9112::chunk::*;
    use io_net::Net;

    use crate::scripted::{HANDLE, Run, Step, exchange, exchange_fixed, script};

    const IO: Io<Net> = Io::new();

    fn read(
        encoded: &[u8],
        opts: Http11ChunksReadOptions,
    ) -> Run<Result<Vec<u8>, Http11ChunksReadError>> {
        exchange(http11_chunks_read(IO, HANDLE, opts), &[encoded])
    }

    fn read_ok(encoded: &[u8]) -> Vec<u8> {
        read(encoded, Http11ChunksReadOptions::default())
            .output
            .unwrap()
    }

    fn read_err(encoded: &[u8], opts: Http11ChunksReadOptions) -> Http11ChunksReadError {
        read(encoded, opts).output.unwrap_err()
    }

    #[test]
    fn single_chunk() {
        let run = read(
            b"5\r\nhello\r\n0\r\n\r\n",
            Http11ChunksReadOptions::default(),
        );
        assert_eq!(run.output.unwrap(), b"hello");
        assert_eq!(run.unread, b"");
    }

    #[test]
    fn empty_body() {
        assert!(read_ok(b"0\r\n\r\n").is_empty());
    }

    #[test]
    fn ignored_extension() {
        assert_eq!(read_ok(b"5;ext\r\nHello\r\n0\r\n\r\n"), b"Hello");
    }

    #[test]
    fn invalid_chunk_size() {
        let err = read_err(b":\r\n0\r\n\r\n", Http11ChunksReadOptions::default());
        let Http11ChunksReadError::InvalidChunkSize(s) = err else {
            panic!("expected InvalidChunkSize, got {err:?}");
        };
        assert_eq!(s, ":");
    }

    #[test]
    fn signed_chunk_size_errors() {
        let err = read_err(
            b"+5\r\nhello\r\n0\r\n\r\n",
            Http11ChunksReadOptions::default(),
        );
        assert!(matches!(err, Http11ChunksReadError::InvalidChunkSize(_)));
    }

    #[test]
    fn max_usize_chunk_size_errors() {
        let opts = Http11ChunksReadOptions {
            max_body_len: usize::MAX,
            ..Http11ChunksReadOptions::default()
        };
        let err = read_err(b"FFFFFFFFFFFFFFFF\r\n", opts);
        assert!(matches!(err, Http11ChunksReadError::BodyTooLarge(_)));
    }

    #[test]
    fn chunk_over_body_limit_errors() {
        let opts = Http11ChunksReadOptions {
            max_body_len: 8,
            ..Http11ChunksReadOptions::default()
        };
        let err = read_err(b"5\r\nhello\r\n4\r\n", opts);
        assert!(matches!(err, Http11ChunksReadError::BodyTooLarge(8)));
    }

    #[test]
    fn chunk_line_over_limit_errors() {
        let line = [b'0'; HTTP11_MAX_CHUNK_LINE_LEN + 2];
        let err = read_err(&line, Http11ChunksReadOptions::default());
        assert!(matches!(err, Http11ChunksReadError::ChunkLineTooLarge(_)));
    }

    #[test]
    fn incomplete_chunk_size_then_resume() {
        let steps = [Step::Read(b"5\r"), Step::Read(b"\nHello\r\n0\r\n\r\n")];
        let opts = Http11ChunksReadOptions::default();
        let run = script(http11_chunks_read(IO, HANDLE, opts), &steps);
        assert_eq!(run.output.unwrap(), b"Hello");
    }

    #[test]
    fn incomplete_chunk_data_then_resume() {
        let steps = [Step::Read(b"5\r\nHell"), Step::Read(b"o\r\n0\r\n\r\n")];
        let opts = Http11ChunksReadOptions::default();
        let run = script(http11_chunks_read(IO, HANDLE, opts), &steps);
        assert_eq!(run.output.unwrap(), b"Hello");
    }

    #[test]
    fn wiki_ru_multi_chunk() {
        let encoded = "9\r\nchunk 1, \r\n7\r\nchunk 2\r\n0\r\n\r\n";
        assert_eq!(read_ok(encoded.as_bytes()), b"chunk 1, chunk 2");
    }

    #[test]
    fn github_frewsxcv_test_vector() {
        let encoded = "3\r\nhel\r\nb\r\nlo world!!!\r\n0\r\n\r\n";
        assert_eq!(read_ok(encoded.as_bytes()), b"hello world!!!");
    }

    /// A chunk as large as a host buffer that never grows completes: no
    /// more than its last byte and the CR wait unread.
    #[test]
    fn chunk_as_large_as_a_fixed_buffer_completes() {
        let reads: [&[u8]; 3] = [b"8\r\n", b"01234567", b"\r\n0\r\n\r\n"];
        let opts = Http11ChunksReadOptions::default();
        let run = exchange_fixed(http11_chunks_read(IO, HANDLE, opts), &reads, 8);
        assert_eq!(run.output.unwrap(), b"01234567");
        assert_eq!(run.unread, b"");
    }

    /// A line ends at a CRLF, never at a bare LF: the trailer field `\nX`
    /// is skipped whole, not read as the empty line ending the trailers.
    #[test]
    fn trailer_line_ends_at_a_crlf_never_at_a_bare_lf() {
        let run = read(b"0\r\n\nX\r\n\r\nNEXT", Http11ChunksReadOptions::default());
        assert!(run.output.unwrap().is_empty());
        assert_eq!(run.unread, b"NEXT");
    }
}

mod chunk_stream {
    use alloc::vec;

    use io_free::io::Io;
    use io_http::rfc9112::{chunk::HTTP11_MAX_CHUNK_LINE_LEN, chunk_stream::*};
    use io_net::Net;

    use crate::scripted::{HANDLE, Run, Step, exchange, exchange_fixed, script};

    const IO: Io<Net> = Io::new();

    type Pieces = (Vec<Vec<u8>>, Result<(), Http11ChunksReadStreamError>);

    /// Reads every piece of `chunks` over `host`, until the end or an
    /// error.
    async fn pieces(mut chunks: Http11ChunksReadStream) -> Pieces {
        let mut pieces = Vec::new();

        loop {
            match chunks.next(IO, HANDLE).await {
                Ok(Some(piece)) => pieces.push(piece),
                Ok(None) => return (pieces, Ok(())),
                Err(err) => return (pieces, Err(err)),
            }
        }
    }

    fn collect_all(encoded: &[u8]) -> Vec<Vec<u8>> {
        let run = exchange(pieces(Http11ChunksReadStream::default()), &[encoded]);
        assert!(run.unread.is_empty(), "unexpected remaining bytes");
        let (pieces, end) = run.output;
        end.unwrap();
        pieces
    }

    fn expect_err(chunks: Http11ChunksReadStream, encoded: &[u8]) -> Http11ChunksReadStreamError {
        let Run { output, .. } = exchange(pieces(chunks), &[encoded]);
        output.1.unwrap_err()
    }

    #[test]
    fn single_chunk() {
        let frames = collect_all(b"5\r\nhello\r\n0\r\n\r\n");
        assert_eq!(frames, vec![b"hello".to_vec()]);
    }

    #[test]
    fn two_chunks_yielded_separately() {
        let frames = collect_all(b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n");
        assert_eq!(frames, vec![b"hello".to_vec(), b" world".to_vec()]);
    }

    #[test]
    fn empty_body() {
        let frames = collect_all(b"0\r\n\r\n");
        assert!(frames.is_empty());
    }

    #[test]
    fn ignored_extension() {
        let frames = collect_all(b"5;ext\r\nHello\r\n0\r\n\r\n");
        assert_eq!(frames, vec![b"Hello".to_vec()]);
    }

    #[test]
    fn invalid_chunk_size() {
        let err = expect_err(Http11ChunksReadStream::default(), b":\r\n0\r\n\r\n");
        let Http11ChunksReadStreamError::InvalidChunkSize(s) = err else {
            panic!("expected InvalidChunkSize, got {err:?}");
        };
        assert_eq!(s, ":");
    }

    #[test]
    fn max_usize_chunk_size_errors() {
        let mut chunks = Http11ChunksReadStream::default();
        chunks.max_chunk_len = usize::MAX;
        let err = expect_err(chunks, b"FFFFFFFFFFFFFFFF\r\n");
        assert!(matches!(err, Http11ChunksReadStreamError::ChunkTooLarge(_)));
    }

    #[test]
    fn chunk_over_limit_errors() {
        let mut chunks = Http11ChunksReadStream::default();
        chunks.max_chunk_len = 4;
        let err = expect_err(chunks, b"5\r\nhello\r\n");
        assert!(matches!(err, Http11ChunksReadStreamError::ChunkTooLarge(4)));
    }

    #[test]
    fn chunk_line_over_limit_errors() {
        let line = [b'0'; HTTP11_MAX_CHUNK_LINE_LEN + 2];
        let err = expect_err(Http11ChunksReadStream::default(), &line);
        assert!(matches!(
            err,
            Http11ChunksReadStreamError::ChunkLineTooLarge(_)
        ));
    }

    #[test]
    fn incomplete_chunk_size_then_resume() {
        let steps = [Step::Read(b"5\r"), Step::Read(b"\nHello\r\n0\r\n\r\n")];
        let run = script(pieces(Http11ChunksReadStream::default()), &steps);
        let (pieces, end) = run.output;
        end.unwrap();
        assert_eq!(pieces, vec![b"Hello".to_vec()]);
        assert!(run.unread.is_empty());
    }

    #[test]
    fn remaining_bytes_after_terminator() {
        let encoded = b"5\r\nhello\r\n0\r\n\r\nNEXT";
        let run = exchange(pieces(Http11ChunksReadStream::default()), &[encoded]);
        let (pieces, end) = run.output;
        end.unwrap();
        assert_eq!(pieces, vec![b"hello".to_vec()]);
        assert_eq!(run.unread, b"NEXT");
    }

    #[test]
    fn chunk_larger_than_a_read_comes_in_pieces() {
        let steps = [Step::Read(b"a\r\n01234"), Step::Read(b"56789\r\n0\r\n\r\n")];
        let run = script(pieces(Http11ChunksReadStream::default()), &steps);
        let (pieces, end) = run.output;
        end.unwrap();
        assert_eq!(pieces, vec![b"01234".to_vec(), b"56789".to_vec()]);
    }

    /// A chunk as large as a host buffer that never grows: all of it but
    /// its last byte comes before the CRLF, which then fits beside it.
    #[test]
    fn chunk_filling_a_fixed_buffer_comes_in_pieces() {
        let reads: [&[u8]; 3] = [b"8\r\n", b"01234567", b"\r\n0\r\n\r\n"];
        let run = exchange_fixed(pieces(Http11ChunksReadStream::default()), &reads, 8);
        let (pieces, end) = run.output;
        end.unwrap();
        assert_eq!(pieces, vec![b"0123456".to_vec(), b"7".to_vec()]);
        assert!(run.unread.is_empty());
    }
}

mod read_headers {
    use io_free::io::Io;
    use io_http::rfc9112::read_headers::*;

    use crate::scripted::{HANDLE, Step, exchange, script};

    type Read = (
        Result<Http11HeadersReadOutput, Http11HeadersReadError>,
        Vec<u8>,
    );

    fn read(reads: &[&[u8]], max_len: usize) -> Read {
        let io = Io::<io_net::Net>::new();
        let run = exchange(http11_headers_read(io, HANDLE, max_len), reads);
        (run.output, run.unread)
    }

    #[test]
    fn parses_complete_head() {
        let reply = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nbody";
        let (out, unread) = read(&[reply], HTTP_DEFAULT_MAX_HEADERS_LEN);
        let out = out.unwrap();
        assert_eq!(*out.response.status, 200);
        assert_eq!(out.response.version, "HTTP/1.1");
        assert_eq!(out.response.header("content-type"), Some("text/plain"));
        assert_eq!(unread, b"body");
    }

    #[test]
    fn incomplete_head_wants_read() {
        let io = Io::<io_net::Net>::new();
        let steps = [Step::Read(b"HTTP/1.1 200 OK\r\n"), Step::Read(b"\r\n")];
        let run = script(http11_headers_read(io, HANDLE, 64), &steps);
        assert_eq!(*run.output.unwrap().response.status, 200);
    }

    #[test]
    fn eof_returns_eof_error() {
        let (out, _) = read(&[b""], HTTP_DEFAULT_MAX_HEADERS_LEN);
        assert!(matches!(out, Err(Http11HeadersReadError::Eof)));
    }

    #[test]
    fn http10_keep_alive_defaults_false() {
        let (out, _) = read(&[b"HTTP/1.0 200 OK\r\n\r\n"], HTTP_DEFAULT_MAX_HEADERS_LEN);
        let out = out.unwrap();
        assert!(!out.keep_alive);
        assert_eq!(out.response.version, "HTTP/1.0");
    }

    #[test]
    fn http11_keep_alive_defaults_true() {
        let (out, _) = read(&[b"HTTP/1.1 200 OK\r\n\r\n"], HTTP_DEFAULT_MAX_HEADERS_LEN);
        assert!(out.unwrap().keep_alive);
    }

    #[test]
    fn connection_close_overrides_default() {
        let reply = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
        let (out, _) = read(&[reply], HTTP_DEFAULT_MAX_HEADERS_LEN);
        assert!(!out.unwrap().keep_alive);
    }

    #[test]
    fn partial_head_over_limit_errors() {
        let reads: [&[u8]; 2] = [b"HTTP/1.1 200 OK\r\n", b"X-Filler: aaaaaaaaaaaaaaaa\r\n"];
        let (out, _) = read(&reads, 32);
        assert!(
            matches!(out, Err(Http11HeadersReadError::TooLarge(32))),
            "{out:?}"
        );
    }

    #[test]
    fn complete_head_over_limit_errors() {
        let (out, _) = read(&[b"HTTP/1.1 200 OK\r\n\r\n"], 16);
        assert!(
            matches!(out, Err(Http11HeadersReadError::TooLarge(16))),
            "{out:?}"
        );
    }
}

mod send {
    use io_free::io::Io;
    use io_http::{
        rfc9110::{
            request::HttpRequest,
            send::{HttpRedirect, HttpSendOptions, HttpSendOutput},
        },
        rfc9112::send::*,
    };
    use io_net::Net;

    use crate::scripted::{HANDLE, Run, exchange};

    type Sent = Run<Result<HttpSendOutput, Http11SendError>>;

    fn send(url: &str, reads: &[&[u8]]) -> Sent {
        let request = HttpRequest::get(url.try_into().unwrap());
        let opts = HttpSendOptions::default();
        exchange(http11_send(Io::<Net>::new(), HANDLE, &request, opts), reads)
    }

    #[test]
    fn body_chunks_completes() {
        let reply = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        let run = send("https://example.com", &[reply]);
        assert_eq!(
            run.written,
            b"GET / HTTP/1.1\r\nhost: example.com\r\ncontent-length: 0\r\n\r\n"
        );

        let out = run.output.unwrap();
        assert_eq!(out.response.version, "HTTP/1.1");
        assert_eq!(*out.response.status, 200);
        assert_eq!(out.response.body, b"hello world");
        assert!(run.unread.is_empty());
        assert!(out.keep_alive);
    }

    #[test]
    fn body_length_completes() {
        let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";
        let out = send("https://example.com", &[reply]).output.unwrap();
        assert_eq!(*out.response.status, 200);
        assert_eq!(out.response.body, b"hello");
        assert!(out.keep_alive);
    }

    #[test]
    fn body_eof_completes() {
        let reads: [&[u8]; 2] = [b"HTTP/1.1 200 OK\r\n\r\nhello ", b"world"];
        let out = send("https://example.com", &reads).output.unwrap();
        assert_eq!(out.response.body, b"hello world");
    }

    #[test]
    fn invalid_content_length_errors() {
        let reply = b"HTTP/1.1 200 OK\r\nContent-Length: notanumber\r\n\r\n";
        let err = send("https://example.com", &[reply]).output.unwrap_err();
        let Http11SendError::InvalidContentLength(s) = err else {
            panic!("expected InvalidContentLength, got {err:?}");
        };
        assert_eq!(s, "notanumber");
    }

    #[test]
    fn redirect_yields_wants_redirect() {
        let url = "http://example.com/old";
        let reply =
            b"HTTP/1.1 301 Moved Permanently\r\nLocation: /new\r\nContent-Length: 0\r\n\r\n";
        let out = send(url, &[reply]).output.unwrap();
        let redirect = HttpRedirect::from_response(&url.try_into().unwrap(), &out.response);
        let redirect = redirect.expect("a redirect");

        assert_eq!(redirect.url.path(), "/new");
        assert!(redirect.same_origin);
        assert!(out.keep_alive);
    }

    #[test]
    fn body_comes_out_of_the_buffer_and_the_next_response_stays() {
        let reply =
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nokHTTP/1.1 204 No Content\r\n\r\n";
        let run = send("http://example.com", &[reply]);
        assert_eq!(run.output.unwrap().response.body, b"ok");
        assert_eq!(run.unread, b"HTTP/1.1 204 No Content\r\n\r\n".to_vec());
    }
}
