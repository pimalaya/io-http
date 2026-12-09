//! # CONNECT tunnel
//!
//! The HTTP/1.1 `CONNECT` handshake ([RFC 9110 §9.3.6]) on the scripted
//! host.
//!
//! [RFC 9110 §9.3.6]: https://www.rfc-editor.org/rfc/rfc9110#section-9.3.6

#![cfg(feature = "connect")]

extern crate alloc;

mod scripted;

use core::{error::Error, iter};

use alloc::string::{String, ToString};

use io_free::{
    io::Io,
    net::{Net, NetError},
};
use io_http::{
    rfc7617::basic::HttpAuthBasic,
    rfc9112::{connect::*, read_headers::Http11HeadersReadError},
};
use secrecy::SecretString;

use crate::scripted::{HANDLE, Step::*, run, script};

const IO: Io<Net> = Io::new();

const REQUEST: &[u8] = b"CONNECT h:1 HTTP/1.1\r\nHost: h:1\r\n\r\n";

/// The head bound, pinned here so a change to it fails.
const MAX_HEAD_SIZE: usize = 64 * 1024;

/// The blank line ending a response head.
const HEAD_END: &[u8] = b"\r\n\r\n";

fn basic(username: &str, password: &str) -> HttpAuthBasic {
    HttpAuthBasic::new(username, SecretString::from(password)).unwrap()
}

#[test]
fn request_authority_form_no_auth() {
    let steps = [
        Write(b"CONNECT imap.example.com:993 HTTP/1.1\r\nHost: imap.example.com:993\r\n\r\n"),
        Read(b"HTTP/1.1 200 Connection established\r\n\r\n"),
    ];

    let connect = http11_connect(IO, HANDLE, "imap.example.com", 993, None);
    script(connect, &steps).output.unwrap();
}

#[test]
fn request_includes_basic_auth() {
    let credentials = basic("user", "pass");
    let steps = [
        Write(
            b"CONNECT h:1 HTTP/1.1\r\nHost: h:1\r\nProxy-Authorization: Basic dXNlcjpwYXNz\r\n\r\n",
        ),
        Read(b"HTTP/1.1 200 OK\r\n\r\n"),
    ];

    let connect = http11_connect(IO, HANDLE, "h", 1, Some(&credentials));
    script(connect, &steps).output.unwrap();

    let credentials = basic("a", "b1");
    let steps = [
        Write(b"CONNECT h:1 HTTP/1.1\r\nHost: h:1\r\nProxy-Authorization: Basic YTpiMQ==\r\n\r\n"),
        Read(b"HTTP/1.1 200 OK\r\n\r\n"),
    ];

    let connect = http11_connect(IO, HANDLE, "h", 1, Some(&credentials));
    script(connect, &steps).output.unwrap();
}

#[test]
fn established_on_2xx() {
    let steps = [
        Write(REQUEST),
        Read(b"HTTP/1.1 200 Connection established\r\n\r\n"),
    ];

    let run = script(http11_connect(IO, HANDLE, "h", 1, None), &steps);

    run.output.unwrap();
    assert_eq!(run.written, REQUEST);
}

#[test]
fn accepts_http10_and_bare_200() {
    let steps = [Write(REQUEST), Read(b"HTTP/1.0 200 OK\r\n\r\n")];

    script(http11_connect(IO, HANDLE, "h", 1, None), &steps)
        .output
        .unwrap();
}

#[test]
fn refused_on_non_2xx() {
    let steps = [Write(REQUEST), Read(b"HTTP/1.1 403 Forbidden\r\n\r\n")];

    let run = script(http11_connect(IO, HANDLE, "h", 1, None), &steps);
    let err = run.output.unwrap_err();

    assert!(
        matches!(err, Http11ConnectError::Refused(403)),
        "got {err:?}"
    );
}

/// An interim `1xx` response is skipped, the final status decides.
#[test]
fn interim_responses_are_skipped() {
    let steps = [
        Write(REQUEST),
        Read(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\n\r\ntunnel"),
    ];

    let run = script(http11_connect(IO, HANDLE, "h", 1, None), &steps);

    run.output.unwrap();
    assert_eq!(run.unread, b"tunnel");
}

/// The head reader's parse error is kept as the source.
#[test]
fn malformed_status_line() {
    let steps = [Write(REQUEST), Read(b"garbage-without-code\r\n\r\n")];

    let run = script(http11_connect(IO, HANDLE, "h", 1, None), &steps);
    let err = run.output.unwrap_err();

    assert!(
        matches!(
            err,
            Http11ConnectError::Head(Http11HeadersReadError::ParseResponseHeaders(_))
        ),
        "got {err:?}"
    );

    let source = err.source().and_then(|err| err.downcast_ref());
    assert!(
        matches!(
            source,
            Some(Http11HeadersReadError::ParseResponseHeaders(_))
        ),
        "got {source:?}"
    );
}

/// `HTTP/1.x` then three digits ([RFC 9112 §4]).
///
/// [RFC 9112 §4]: https://www.rfc-editor.org/rfc/rfc9112#section-4
#[test]
fn status_line_outside_the_grammar_is_malformed() {
    let heads: [&[u8]; 6] = [
        b"XTTP/1.1 200 OK\r\n\r\n",
        b"200 OK\r\n\r\n",
        b"HTTP/1.1 +200 OK\r\n\r\n",
        b"HTTP/1.1 0200 OK\r\n\r\n",
        b"HTTP/1.1 20 OK\r\n\r\n",
        b"HTTP/1.1 2000 OK\r\n\r\n",
    ];

    for head in heads {
        let steps = [Write(REQUEST), Read(head)];

        let run = script(http11_connect(IO, HANDLE, "h", 1, None), &steps);
        let err = run.output.unwrap_err();

        assert!(
            matches!(
                err,
                Http11ConnectError::Head(Http11HeadersReadError::ParseResponseHeaders(_))
            ),
            "head: {:?}, got {err:?}",
            String::from_utf8_lossy(head)
        );
    }
}

/// RFC 7617 lets the user-id be empty: the pair is then `:password`.
#[test]
fn empty_username_is_sent() {
    let credentials = basic("", "pass");
    let steps = [
        Write(b"CONNECT h:1 HTTP/1.1\r\nHost: h:1\r\nProxy-Authorization: Basic OnBhc3M=\r\n\r\n"),
        Read(b"HTTP/1.1 200 OK\r\n\r\n"),
    ];

    let connect = http11_connect(IO, HANDLE, "h", 1, Some(&credentials));
    script(connect, &steps).output.unwrap();
}

#[test]
fn ipv6_host_is_bracketed() {
    for host in ["2001:db8::1", "[2001:db8::1]"] {
        let steps = [
            Write(b"CONNECT [2001:db8::1]:443 HTTP/1.1\r\nHost: [2001:db8::1]:443\r\n\r\n"),
            Read(b"HTTP/1.1 200 OK\r\n\r\n"),
        ];

        script(http11_connect(IO, HANDLE, host, 443, None), &steps)
            .output
            .unwrap();
    }
}

#[test]
fn host_outside_the_grammar_is_rejected() {
    let hosts = [
        "h:1 HTTP/1.1\r\nX-Injected: 1\r\n\r\n",
        "",
        "a b",
        "a\tb",
        "a/b",
        "user@h",
        "h:1",
        "[::1",
        "[h]",
        "a%2",
        "h\u{e9}",
    ];

    for host in hosts {
        let run = script(http11_connect(IO, HANDLE, host, 1, None), &[]);
        let err = run.output.unwrap_err();

        assert!(
            matches!(err, Http11ConnectError::InvalidHost),
            "host: {host:?}, got {err:?}"
        );
        assert!(run.written.is_empty(), "host: {host:?}");
    }
}

#[test]
fn eof_in_head_returns_eof() {
    let steps = [Write(REQUEST), Read(b"")];

    let run = script(http11_connect(IO, HANDLE, "h", 1, None), &steps);
    let err = run.output.unwrap_err();

    assert!(matches!(err, Http11ConnectError::Eof), "got {err:?}");
}

/// The head ends at its first blank line, whatever the reads; what
/// follows stays unread.
#[test]
fn bytes_past_the_head_stay_unread() {
    let steps = [
        Write(REQUEST),
        Read(b"HTTP/1.1 200 OK\r\nVia: p\r"),
        Read(b"\n\r"),
        Read(b"\n* OK IMAP ready\r\n\r\n"),
    ];

    let run = script(http11_connect(IO, HANDLE, "h", 1, None), &steps);

    run.output.unwrap();
    assert_eq!(run.unread, b"* OK IMAP ready\r\n\r\n");
}

/// A 2xx head announcing a body opens the tunnel all the same: the bytes
/// past the head are the tunnel's, never read as a body ([RFC 9110
/// §9.3.6]).
///
/// [RFC 9110 §9.3.6]: https://www.rfc-editor.org/rfc/rfc9110#section-9.3.6
#[test]
fn length_of_a_2xx_is_ignored() {
    let steps = [
        Write(REQUEST),
        Read(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello"),
    ];

    let run = script(http11_connect(IO, HANDLE, "h", 1, None), &steps);

    run.output.unwrap();
    assert_eq!(run.unread, b"hello");
}

/// The status comes from the head, never from the tunnel bytes.
#[test]
fn status_is_read_from_the_head_only() {
    let steps = [
        Write(REQUEST),
        Read(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\nHTTP/1.1 200 OK\r\n\r\n"),
    ];

    let run = script(http11_connect(IO, HANDLE, "h", 1, None), &steps);

    let err = run.output.unwrap_err();
    assert!(
        matches!(err, Http11ConnectError::Refused(407)),
        "got {err:?}"
    );
    assert_eq!(run.unread, b"HTTP/1.1 200 OK\r\n\r\n");
}

/// An endless head fails past 64 KiB, its bytes left unread.
#[test]
fn endless_head_is_too_large() {
    let value = [b'y'; 1000];
    let mut reads = 0;

    let next = || {
        reads += 1;

        match reads {
            1 => &b"HTTP/1.1 200 OK\r\nX: "[..],
            _ => &value[..],
        }
    };

    let run = run(http11_connect(IO, HANDLE, "h", 1, None), next);

    let err = run.output.unwrap_err();
    assert!(
        matches!(
            err,
            Http11ConnectError::Head(Http11HeadersReadError::TooLarge(MAX_HEAD_SIZE))
        ),
        "got {err:?}"
    );
    assert_eq!(run.written, REQUEST);
    assert!(run.unread.len() > MAX_HEAD_SIZE);
}

/// A head of exactly 64 KiB passes, one byte more fails.
#[test]
fn head_bound_is_exact() {
    let mut taken = String::from("HTTP/1.1 200 OK\r\nX: ");
    let fill = MAX_HEAD_SIZE - taken.len() - HEAD_END.len();
    taken.extend(iter::repeat_n('y', fill));
    taken.push_str("\r\n\r\n");

    let steps = [Write(REQUEST), Read(taken.as_bytes())];
    let run = script(http11_connect(IO, HANDLE, "h", 1, None), &steps);
    run.output.unwrap();
    assert!(run.unread.is_empty());

    let mut refused = String::from("HTTP/1.1 200 OK\r\nX: y");
    refused.extend(iter::repeat_n('y', fill));
    refused.push_str("\r\n\r\n");

    let steps = [Write(REQUEST), Read(refused.as_bytes())];
    let run = script(http11_connect(IO, HANDLE, "h", 1, None), &steps);
    let err = run.output.unwrap_err();
    assert!(
        matches!(
            err,
            Http11ConnectError::Head(Http11HeadersReadError::TooLarge(_))
        ),
        "got {err:?}"
    );
}

/// A host failing a read ends the handshake at once with its error.
#[test]
fn failed_read_returns_net_error() {
    let steps = [Write(REQUEST), Fail(NetError::Interrupted)];

    let run = script(http11_connect(IO, HANDLE, "h", 1, None), &steps);
    let err = run.output.unwrap_err();

    assert!(
        matches!(err, Http11ConnectError::Net(NetError::Interrupted)),
        "got {err:?}"
    );
}

/// A host failing the write ends the handshake before any read.
#[test]
fn failed_write_returns_net_error() {
    let steps = [Fail(NetError::Interrupted)];

    let run = script(http11_connect(IO, HANDLE, "h", 1, None), &steps);
    let err = run.output.unwrap_err();

    assert!(
        matches!(err, Http11ConnectError::Net(NetError::Interrupted)),
        "got {err:?}"
    );
}

/// An error says its own level, its cause left to its source.
#[test]
fn error_message_says_its_level_once() {
    let err = Http11ConnectError::Head(Http11HeadersReadError::Eof);

    assert_eq!(
        err.to_string(),
        "HTTP CONNECT failed: invalid response head"
    );
    assert!(err.source().is_some());
}
