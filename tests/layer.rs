//! Tests for the HTTP layer over a real host: an application vocabulary
//! holding only io-free's network group, answered by pimalaya-stream's
//! `NetHost` against a loopback server.

#![cfg(feature = "std")]

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    pin::pin,
    sync::mpsc,
    thread,
    time::Duration,
};

use io_free::{
    buffer::ReadBuffers,
    io::Io,
    pump::{Pump, PumpState},
    vocab,
};
use io_http::{
    coroutine::{Http, HttpSendParams, http_send},
    layer::{HttpLayer, http_layer},
    rfc9110::{request::HttpRequest, response::HttpResponse},
};
use pimalaya_stream::{net::NetHost, proxy::Proxy, tls::Tls};
use url::Url;

vocab! {
    App, AppYield, AppOutput {
        Net(group io_free::net_group),
    }
}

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

/// Sends a GET to `url` through `layer`, the application's host
/// answering the network requests.
fn send(
    host: &mut NetHost,
    buffers: &mut ReadBuffers,
    layer: &mut HttpLayer,
    url: &Url,
) -> HttpResponse {
    let request = HttpRequest::get(url.clone());
    let inner = pin!(http_send(Io::<Http>::new(), HttpSendParams::new(request)));
    let coroutine = pin!(http_layer(Io::<App>::new(), inner, layer));
    let mut pump = Pump::<App, _, _>::new(coroutine, buffers);

    let sent = loop {
        match pump.resume() {
            PumpState::Yielded {
                request: AppYield::Net(ask),
                answer,
            } => host.answer(ask, answer),
            PumpState::Complete(output) => break output,
        }
    };

    sent.unwrap()
}

#[test]
fn an_application_with_only_the_network_group_keeps_one_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let (closed, wait_closed) = mpsc::channel();

    let server = thread::spawn(move || {
        let (mut first, _) = listener.accept().unwrap();

        for body in ["one", "two"] {
            read_head(&mut first).unwrap();
            let response = format!("HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n{body}");
            first.write_all(response.as_bytes()).unwrap();
        }

        drop(first);
        closed.send(()).unwrap();

        let (mut second, _) = listener.accept().unwrap();
        read_head(&mut second).unwrap();
        second
            .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 5\r\n\r\nthree")
            .unwrap();
        read_head(&mut second)
    });

    let mut host = NetHost::new(Tls::default(), Proxy::None);
    let mut buffers = ReadBuffers::new(4096, 1024 * 1024);
    let mut layer = HttpLayer::default();

    let one = send(&mut host, &mut buffers, &mut layer, &url);
    let two = send(&mut host, &mut buffers, &mut layer, &url);

    wait_closed.recv().unwrap();
    thread::sleep(Duration::from_millis(50));

    let three = send(&mut host, &mut buffers, &mut layer, &url);

    assert_eq!(one.body, b"one");
    assert_eq!(two.body, b"two");
    assert_eq!(three.body, b"three");
    assert_eq!(
        server.join().unwrap(),
        None,
        "the layer kept a closed connection"
    );
}
