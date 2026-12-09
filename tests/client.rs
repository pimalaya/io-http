//! # Std client
//!
//! Tests for the std client against loopback servers.

#![cfg(feature = "std")]

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    thread,
    time::Duration,
};

use io_free::net::{NetError, connect::NetProfile};
use io_http::{
    client::{HttpClient, error::HttpClientError, std::HttpClientStd},
    coroutine::{HttpSendError, HttpSendParams},
    rfc9110::request::HttpRequest,
};
use pimalaya_stream::{
    net::NetHost,
    proxy::{Proxy, ProxyAuth},
    tls::Tls,
};
use url::Url;

/// Reads up to the end of a request head, `None` once the client closed.
fn read_head(stream: &mut TcpStream) -> Option<Vec<u8>> {
    let mut request = Vec::new();
    let mut byte = [0];

    while !request.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte).unwrap() {
            1 => request.push(byte[0]),
            _ => return None,
        }
    }

    Some(request)
}

fn client() -> HttpClientStd {
    HttpClientStd::new(NetHost::new(Tls::default(), Proxy::None))
}

fn listen() -> (TcpListener, Url) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    (listener, url)
}

#[test]
fn send_reuses_its_connection() {
    let (listener, url) = listen();

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();

        for body in ["one", "two"] {
            read_head(&mut stream).unwrap();
            let response = format!("HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n{body}");
            stream.write_all(response.as_bytes()).unwrap();
        }
    });

    let mut client = client();
    let one = client.send(HttpRequest::get(url.clone())).unwrap();
    let two = client.send(HttpRequest::get(url)).unwrap();

    assert_eq!(one.body, b"one");
    assert_eq!(two.body, b"two");
    server.join().unwrap();
}

#[test]
fn send_fails_on_a_silent_server() {
    let (listener, url) = listen();

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        read_head(&mut stream).unwrap();
        read_head(&mut stream)
    });

    let mut client = client();
    client.read_timeout = Some(Duration::from_millis(100));

    match client.send(HttpRequest::get(url)) {
        Err(HttpClientError::Send(HttpSendError::Net(NetError::TimedOut))) => {}
        other => panic!("expected TimedOut, got {other:?}"),
    }

    drop(client);
    assert_eq!(server.join().unwrap(), None);
}

/// A server accepting the connection and never answering the ClientHello
/// fails the request once the read timeout passed, set after the client
/// was built: the handshake is bounded as the reads are.
#[test]
fn send_fails_on_a_silent_tls_server_at_the_read_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let url = Url::parse(&format!("https://localhost:{port}/")).unwrap();

    thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        thread::sleep(Duration::from_secs(30));
        drop(stream);
    });

    let (done, wait) = mpsc::channel();

    thread::spawn(move || {
        let mut client = client();
        client.read_timeout = Some(Duration::from_millis(100));
        let _ = done.send(client.send(HttpRequest::get(url)));
    });

    let sent = wait.recv_timeout(Duration::from_secs(2));
    let sent = sent.expect("send still blocked 2 s past a 100 ms read timeout");

    match sent {
        Err(HttpClientError::Send(HttpSendError::Connect(NetError::TimedOut))) => {}
        other => panic!("expected TimedOut, got {other:?}"),
    }
}

/// A server that stops reading fails a large request once the read
/// timeout passed: the write is bounded as the reads are.
#[test]
fn send_fails_on_a_server_not_reading_at_the_read_timeout() {
    let (listener, url) = listen();

    thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        thread::sleep(Duration::from_secs(30));
        drop(stream);
    });

    let (done, wait) = mpsc::channel();

    thread::spawn(move || {
        let mut client = client();
        client.read_timeout = Some(Duration::from_millis(100));
        let request = HttpRequest::get(url).body(vec![b'x'; 64 << 20]);
        let _ = done.send(client.send(request));
    });

    let sent = wait.recv_timeout(Duration::from_secs(2));
    let sent = sent.expect("send still writing 2 s past a 100 ms read timeout");

    match sent {
        Err(HttpClientError::Send(HttpSendError::Net(NetError::TimedOut))) => {}
        other => panic!("expected TimedOut, got {other:?}"),
    }
}

#[test]
fn send_http10_opens_and_closes_its_own_connection() {
    let (listener, url) = listen();

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_head(&mut stream).unwrap();
        stream
            .write_all(b"HTTP/1.0 200 OK\r\nConnection: keep-alive\r\nContent-Length: 2\r\n\r\nok")
            .unwrap();
        (request, read_head(&mut stream))
    });

    let params = HttpSendParams::new(HttpRequest::get(url));
    let response = client().send_http10(params).unwrap();
    let (request, after) = server.join().unwrap();

    assert_eq!(response.body, b"ok");
    assert!(request.starts_with(b"GET / HTTP/1.0\r\n"));
    assert_eq!(after, None, "the connection stayed open");
}

/// The server closes a kept-alive connection as the next request arrives
/// (the keep-alive race): the GET goes again on a new connection.
#[test]
fn reused_connection_lost_is_retried() {
    let (listener, url) = listen();

    let server = thread::spawn(move || {
        let (mut first, _) = listener.accept().unwrap();
        read_head(&mut first).unwrap();
        first
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\none")
            .unwrap();
        read_head(&mut first).unwrap();
        drop(first);

        listener.set_nonblocking(true).unwrap();
        thread::sleep(Duration::from_millis(300));

        let (mut second, _) = listener.accept().ok()?;
        second.set_nonblocking(false).unwrap();
        read_head(&mut second).unwrap();
        second
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\ntwo")
            .unwrap();
        Some(())
    });

    let mut client = client();
    let one = client.send(HttpRequest::get(url.clone())).unwrap();
    let two = client.send(HttpRequest::get(url));
    let retried = server.join().unwrap();

    assert_eq!(one.body, b"one");
    assert!(retried.is_some(), "the GET was not sent again");
    assert_eq!(two.unwrap().body, b"two");
}

/// A connection refused fails before any byte of the request went, a
/// connection lost after the request went fails mid-exchange: the caller
/// tells them apart.
#[test]
fn refused_and_lost_connections_differ() {
    let (listener, url) = listen();
    drop(listener);

    let refused = client().send(HttpRequest::get(url));

    let (listener, url) = listen();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        thread::sleep(Duration::from_millis(50));
        let mut byte = [0];
        stream.read_exact(&mut byte).unwrap();
        drop(stream);
    });

    let lost = client().send(HttpRequest::get(url));
    server.join().unwrap();

    let kind = |sent: &Result<_, HttpClientError>| match sent {
        Err(HttpClientError::Send(err)) => format!("{:?}", core::mem::discriminant(err)),
        other => format!("{other:?}"),
    };

    assert_ne!(kind(&refused), kind(&lost), "{refused:?} and {lost:?}");
    assert!(
        matches!(
            refused,
            Err(HttpClientError::Send(HttpSendError::Connect(_)))
        ),
        "{refused:?}"
    );
}

/// HTTP/1.0 connects with the profile of its params: one the host does
/// not hold fails the connect, nothing sent.
#[test]
fn send_http10_connects_with_the_profile_of_its_params() {
    let (listener, url) = listen();
    drop(listener);

    let mut params = HttpSendParams::new(HttpRequest::get(url));
    params.profile = NetProfile(1);

    match client().send_http10(params) {
        Err(HttpClientError::Send(HttpSendError::Connect(NetError::Failed(err)))) => {
            assert!(err.to_string().contains("profile"), "{err}");
        }
        other => panic!("expected the unknown profile to fail, got {other:?}"),
    }
}

/// Closing the connections makes the next request open a fresh one, the
/// server keeping the first alive. Both sides wait 2 s at most, so that a
/// reused connection fails the test rather than hanging it.
#[test]
fn close_connections_opens_a_fresh_connection_next() {
    let (listener, url) = listen();

    let server = thread::spawn(move || {
        let mut heads = Vec::new();

        for body in ["one", "two"] {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            read_head(&mut stream).unwrap();
            let response = format!("HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n{body}");
            stream.write_all(response.as_bytes()).unwrap();
            heads.push(read_head(&mut stream));
        }

        heads
    });

    let mut client = client();
    client.read_timeout = Some(Duration::from_secs(2));
    let one = client.send(HttpRequest::get(url.clone())).unwrap();
    client.close_connections();
    let two = client.send(HttpRequest::get(url)).unwrap();
    client.close_connections();

    assert_eq!(one.body, b"one");
    assert_eq!(two.body, b"two");
    assert_eq!(
        server.join().unwrap(),
        [None, None],
        "a connection stayed open"
    );
}

/// The client offers `http/1.1` through ALPN as the layer does, and its
/// `Debug` shows neither its host's proxy nor its credentials.
#[test]
fn std_client_offers_http11_and_debug_hides_its_host() {
    let auth = ProxyAuth {
        user: "alice".into(),
        pass: "hunter2".to_string().into(),
    };

    let proxy = Proxy::Socks5 {
        host: "proxy.example".into(),
        port: 1080,
        auth: Some(auth),
    };

    let mut client = HttpClientStd::new(NetHost::new(Tls::default(), proxy));
    assert_eq!(client.layer().alpn, ["http/1.1"]);
    assert_eq!(HttpClientStd::default_alpn(), ["http/1.1"]);

    let debug = format!("{client:?}");
    assert!(!debug.contains("alice"), "{debug}");
    assert!(!debug.contains("proxy.example"), "{debug}");
    assert!(debug.contains("read_timeout"), "{debug}");
}
