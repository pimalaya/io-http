//! # HTTP/1.1 over tokio
//!
//! HTTP/1.1 request over TLS using the async Tokio runtime.
//!
//! Demonstrates [`http11_send`] with `tokio-rustls` for TLS. The
//! coroutine itself does no I/O: a pump hands its reads and writes to
//! [`AsyncReadExt::read`] and [`AsyncWriteExt::write_all`]. A redirect
//! comes back as its response; the loop follows it on a new connection.
//!
//! # Usage
//!
//! ```sh
//! URL=https://example.com/ cargo run --example tokio_http11
//! ```

use std::{env, pin::pin, sync::Arc};

use io_free::{
    buffer::{Handle, ReadBuffer},
    io::Io,
    pump::{Pump, PumpState},
};
use io_http::{
    rfc9110::{
        request::HttpRequest,
        send::{HttpRedirect, HttpSendOptions},
    },
    rfc9112::send::http11_send,
};
use io_net::{Net, NetAnswer, NetOutput, NetReadParams, NetWriteParams, NetYield};
use log::info;
use rustls::ClientConfig;
use rustls_platform_verifier::ConfigVerifierExt;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
use tokio_rustls::TlsConnector;
use url::Url;

/// How many redirects the example follows.
const MAX_REDIRECTS: usize = 8;

#[tokio::main]
async fn main() {
    env_logger::init();

    let mut url: Url = match env::var("URL") {
        Ok(url) => url.parse().unwrap(),
        Err(_) => "https://example.com/".parse().unwrap(),
    };

    rustls::crypto::ring::default_provider()
        .install_default()
        .ok();

    let config = Arc::new(ClientConfig::with_platform_verifier().unwrap());
    let mut redirects = 0;

    let response = loop {
        info!("connect to {url}");

        let domain = url.domain().unwrap().to_owned();
        let port = url.port_or_known_default().unwrap_or(443);
        let tcp = TcpStream::connect((domain.as_str(), port)).await.unwrap();

        let connector = TlsConnector::from(config.clone());
        let server_name = domain.clone().try_into().unwrap();
        let mut stream = connector.connect(server_name, tcp).await.unwrap();

        let request = HttpRequest::get(url.clone()).header("Connection", "close");
        let opts = HttpSendOptions::default();
        let send = pin!(http11_send(Io::<Net>::new(), Handle(0), &request, opts));
        let mut pump = Pump::<Net, _, _>::new(send, ReadBuffer::new(4096, 1024 * 1024));

        let output = loop {
            match pump.resume() {
                PumpState::Yielded {
                    request,
                    mut answer,
                } => match request {
                    NetYield::Write(NetWriteParams { bytes, .. }) => {
                        stream.write_all(&bytes).await.unwrap();
                        answer.reply(NetOutput::Write(Ok(())));
                    }
                    NetYield::Read(NetReadParams { handle, .. }) => {
                        let n = stream.read(answer.spare(handle).unwrap()).await.unwrap();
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
