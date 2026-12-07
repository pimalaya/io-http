//! # HTTP/1.1 with the std client
//!
//! HTTP/1.1 request via the std-blocking [`HttpClientStd`].
//!
//! The client keeps one connection per origin on pimalaya-stream's
//! network host, which opens both `http://` and `https://` URLs; the
//! application picks the TLS provider on pimalaya-stream, here
//! `rustls-ring` through the dev-dependencies.
//!
//! # Usage
//!
//! ```sh
//! URL=https://example.com/ cargo run --example std_http11
//! ```

use std::env;

use io_http::{
    client::{HttpClient, std::HttpClientStd},
    rfc9110::request::HttpRequest,
};
use log::info;
use url::Url;

fn main() {
    env_logger::init();

    let url: Url = match env::var("URL") {
        Ok(url) => url.parse().unwrap(),
        Err(_) => "https://example.com/".parse().unwrap(),
    };

    info!("send to {url}");
    let mut client = HttpClientStd::default();
    let response = client.send(HttpRequest::get(url)).unwrap();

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
