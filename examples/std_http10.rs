//! # HTTP/1.0 over std
//!
//! HTTP/1.0 request over a plain TCP connection (blocking).
//!
//! Demonstrates [`http10_send`] with the synchronous `std` runtime: a
//! pump answers its reads and writes with a `TcpStream`. HTTP/1.0 (RFC
//! 1945) has no persistent connections by default and no chunked transfer
//! encoding. A redirect comes back as its response; the loop follows it
//! on a new connection.
//!
//! # Usage
//!
//! ```sh
//! URL=http://example.com/ cargo run --example std_http10
//! ```

use std::{
    env,
    io::{Read, Write},
    net::TcpStream,
    pin::pin,
};

use io_free::{
    buffer::{Handle, ReadBuffer},
    io::Io,
    pump::{Pump, PumpState},
};
use io_http::{
    rfc1945::send::http10_send,
    rfc9110::{
        request::HttpRequest,
        send::{HttpRedirect, HttpSendOptions},
    },
};
use io_net::{Net, NetAnswer, NetOutput, NetReadParams, NetWriteParams, NetYield};
use log::info;
use url::Url;

/// How many redirects the example follows.
const MAX_REDIRECTS: usize = 8;

fn main() {
    env_logger::init();

    let mut url: Url = match env::var("URL") {
        Ok(url) => url.parse().unwrap(),
        Err(_) => "http://example.com/".parse().unwrap(),
    };

    let mut redirects = 0;

    let response = loop {
        info!("connect to {url}");

        let host = url.host_str().unwrap().to_owned();
        let port = url.port_or_known_default().unwrap_or(80);
        let mut stream = TcpStream::connect((host.as_str(), port)).unwrap();

        let request = HttpRequest::get(url.clone()).header("Host", &host);
        let opts = HttpSendOptions::default();
        let send = pin!(http10_send(Io::<Net>::new(), Handle(0), &request, opts));
        let mut pump = Pump::<Net, _, _>::new(send, ReadBuffer::new(4096, 1024 * 1024));

        let output = loop {
            match pump.resume() {
                PumpState::Yielded {
                    request,
                    mut answer,
                } => match request {
                    NetYield::Write(NetWriteParams { bytes, .. }) => {
                        stream.write_all(&bytes).unwrap();
                        answer.reply(NetOutput::Write(Ok(())));
                    }
                    NetYield::Read(NetReadParams { handle, .. }) => {
                        let n = stream.read(answer.spare(handle).unwrap()).unwrap();
                        answer.filled(handle, n);
                    }
                    _ => unreachable!("an exchange only reads and writes"),
                },
                PumpState::Complete(output) => break output,
            }
        };

        let response = output.unwrap().response;

        match HttpRedirect::from_response(&url, &response) {
            Some(redirect) if redirects < MAX_REDIRECTS => {
                info!("redirected to {}", redirect.url);
                url = redirect.url;
                redirects += 1;
            }
            _ => break response,
        }
    };

    println!("-------------------------");
    println!("-------- HEADERS --------");
    println!("-------------------------");
    println!("{} {}", response.version, *response.status);

    for (key, val) in &response.headers {
        println!("{key}: {val}");
    }

    println!("-------------------------");
    println!("--------- BODY ----------");
    println!("-------------------------");

    print!("{}", String::from_utf8_lossy(&response.body));
}
