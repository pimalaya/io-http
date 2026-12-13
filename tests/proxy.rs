//! # Live proxy
//!
//! A real HTTP proxy, spawned by tests/proxy.sh. Each test tunnels to a
//! target and reads its banner, left unread by the handshake.
//!
//! ```sh
//! ./tests/proxy.sh
//! cargo test --test proxy -- --ignored
//! ```

#![cfg(feature = "connect")]

use std::{
    io::{Read, Write},
    net::TcpStream,
    pin::pin,
    time::Duration,
};

use io_free::{
    buffer::{Handle, HostBuffers, ReadBuffers},
    io::Io,
    pump::{Pump, PumpState},
};
use io_http::{
    rfc7617::basic::HttpAuthBasic,
    rfc9112::connect::{Http11ConnectError, http11_connect},
};
use io_net::{Net, NetAnswer, NetOutput, NetReadParams, NetWriteParams, NetYield};
use secrecy::SecretString;

const HANDLE: Handle = Handle(0);
const PROXY_HOST: &str = "127.0.0.1";
const TARGET_HOST: &str = "echo";
const TARGET_PORT: u16 = 7;
const BANNER: &str = "io-http-tunnel-ok";

/// Tunnels through the proxy on `port`, then reads the target to its end:
/// the bytes the handshake left unread come first.
fn tunnel(port: u16, credentials: Option<&HttpAuthBasic>) -> Result<String, Http11ConnectError> {
    let mut tcp = TcpStream::connect((PROXY_HOST, port)).expect("connect to proxy");
    tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();

    let mut buffers = ReadBuffers::new(1024, 1024 * 1024);
    let io = Io::<Net>::new();
    let connect = pin!(http11_connect(
        io,
        HANDLE,
        TARGET_HOST,
        TARGET_PORT,
        credentials
    ));
    let mut pump = Pump::<Net, _, _>::new(connect, &mut buffers);

    let output = loop {
        match pump.resume() {
            PumpState::Yielded {
                request: NetYield::Write(NetWriteParams { bytes, .. }),
                answer,
            } => {
                tcp.write_all(&bytes).expect("write to proxy");
                answer.reply(NetOutput::Write(Ok(())));
            }
            PumpState::Yielded {
                request: NetYield::Read(NetReadParams { handle, .. }),
                mut answer,
            } => {
                let n = tcp.read(answer.spare(handle).unwrap()).expect("read proxy");
                answer.filled(handle, n);
            }
            PumpState::Yielded { .. } => unreachable!("a handshake only reads and writes"),
            PumpState::Complete(output) => break output,
        }
    };

    drop(pump);
    output?;

    let mut banner = buffers.view(HANDLE).data().to_vec();
    tcp.read_to_end(&mut banner).expect("read through tunnel");
    Ok(String::from_utf8_lossy(&banner).trim().to_owned())
}

#[test]
#[ignore = "requires a proxy via tests/proxy.sh and --ignored"]
fn no_auth() {
    let _ = env_logger::try_init();
    let banner = tunnel(3128, None).expect("http connect");
    assert_eq!(banner, BANNER);
}

#[test]
#[ignore = "requires a proxy via tests/proxy.sh and --ignored"]
fn auth() {
    let _ = env_logger::try_init();
    let creds = HttpAuthBasic::new("test", SecretString::from("secret")).unwrap();
    let banner = tunnel(3129, Some(&creds)).expect("http auth connect");
    assert_eq!(banner, BANNER);
}

#[test]
#[ignore = "requires a proxy via tests/proxy.sh and --ignored"]
fn wrong_credentials() {
    let _ = env_logger::try_init();
    let creds = HttpAuthBasic::new("test", SecretString::from("wrong")).unwrap();
    let err = tunnel(3129, Some(&creds)).unwrap_err();
    assert!(
        matches!(err, Http11ConnectError::Refused(407)),
        "expected Refused(407), got {err:?}"
    );
}
