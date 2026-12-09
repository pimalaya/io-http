//! # HTTP/1.1 on a blocking catalogue
//!
//! HTTP/1.1 request through [`HttpRun::http_send`] on an `app!` catalogue
//! whose net module is written here: blocking sockets, TLS through rustls
//! and the platform verifier. An application names io-free-hosts' net
//! module instead, which also goes through a proxy when configured.
//!
//! # Usage
//!
//! ```sh
//! URL=https://example.com/ cargo run --example std_http11
//! ```

use std::env;

use io_http::{client::HttpRun, layer::HttpLayer, rfc9110::request::HttpRequest};
use log::info;
use url::Url;

io_free::app! {
    net: crate::net;
}

fn main() {
    env_logger::init();

    let url: Url = match env::var("URL") {
        Ok(url) => url.parse().unwrap(),
        Err(_) => "https://example.com/".parse().unwrap(),
    };

    rustls::crypto::ring::default_provider()
        .install_default()
        .ok();

    let mut app = App::new(&());
    let mut layer = HttpLayer::default();

    info!("send to {url}");
    let response = app.http_send(&mut layer, HttpRequest::get(url)).unwrap();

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

/// A blocking net module: TCP, and TLS offering the ALPN protocols asked.
mod net {
    use std::{
        io::{self, ErrorKind, Read, Write},
        net::TcpStream,
        sync::Arc,
        time::Duration,
    };

    use io_free::{
        app::{self, Serve},
        buffer::HostBuffers,
        net::{
            Handle, Net, NetClose, NetError, NetIo, NetRead, NetWrite, NetYield,
            connect::{NetConnect, NetEndpoint, NetOpen},
            tls::NetTlsUpgrade,
        },
        pump::Answer,
        slot,
        vocab::Yields,
    };
    use rustls::{ClientConfig, ClientConnection, StreamOwned, pki_types::ServerName};
    use rustls_platform_verifier::ConfigVerifierExt;

    /// The sockets, each behind the handle it was given.
    pub struct NetStd {
        config: ClientConfig,
        streams: Vec<(Handle, NetStream)>,
        next: u32,
    }

    impl app::Module<'_> for NetStd {
        type Vocab = Net;
        type View = ();

        fn new((): ()) -> Self {
            Self {
                config: ClientConfig::with_platform_verifier().unwrap(),
                streams: Vec::new(),
                next: 0,
            }
        }
    }

    impl<V: NetIo + Yields<NetOpen>> Serve<Net, V> for NetStd {
        fn serve<B: HostBuffers>(&mut self, ask: NetYield, mut answer: Answer<'_, V, B>) {
            match ask {
                NetYield::Connect(to) => match self.connect(to.endpoint) {
                    Ok(handle) => answer.reply(<V as Yields<NetConnect>>::reply(Ok(handle))),
                    Err(err) => answer.fail::<NetConnect>(NetError::failed(err)),
                },
                NetYield::Read(params) => {
                    let handle = params.handle;

                    let Some(stream) = self.stream(handle) else {
                        return answer.fail::<NetRead>(unknown());
                    };

                    let spare = match answer.spare(handle) {
                        Ok(spare) => spare,
                        Err(err) => return answer.fail::<NetRead>(err.into()),
                    };

                    match stream.read(spare, params.timeout) {
                        Ok(n) => answer.filled(handle, n),
                        Err(err) if is_timeout(&err) => answer.fail::<NetRead>(NetError::TimedOut),
                        Err(err) => answer.fail::<NetRead>(NetError::failed(err)),
                    }
                }
                NetYield::Write(params) => {
                    let Some(stream) = self.stream(params.handle) else {
                        return answer.fail::<NetWrite>(unknown());
                    };

                    let written = stream.write_all(&params.bytes);
                    answer.reply(<V as Yields<NetWrite>>::reply(
                        written.map_err(NetError::failed),
                    ));
                }
                NetYield::Close(handle) => {
                    self.streams.retain(|(h, _)| *h != handle);
                    answer.buffers().remove(handle);
                    answer.reply(<V as Yields<NetClose>>::reply(Ok(())));
                }
                NetYield::Open(to) => match self.connect(to.endpoint) {
                    Ok(handle) => answer.reply(<V as Yields<NetOpen>>::reply(Ok(handle))),
                    Err(err) => answer.fail::<NetOpen>(NetError::failed(err)),
                },
                NetYield::TlsUpgrade(_) => {
                    let err = io::Error::other("the layer never upgrades a stream");
                    answer.fail::<NetTlsUpgrade>(NetError::failed(err));
                }
                NetYield::TlsAccept(_)
                | NetYield::Bind(_)
                | NetYield::SendTo(_)
                | NetYield::Wait(_) => unreachable!("HTTP asks no server or datagram request"),
            }
        }
    }

    impl NetStd {
        /// Opens a socket to `endpoint`, TLS offering its ALPN protocols.
        fn connect(&mut self, endpoint: NetEndpoint) -> io::Result<Handle> {
            let stream = match endpoint {
                NetEndpoint::Tcp { host, port } => {
                    NetStream::Tcp(TcpStream::connect((host.as_str(), port))?)
                }
                NetEndpoint::Tls { host, port, alpn } => {
                    let mut config = self.config.clone();
                    config.alpn_protocols = alpn.into_iter().map(String::into_bytes).collect();
                    let tcp = TcpStream::connect((host.as_str(), port))?;
                    let name = ServerName::try_from(host).map_err(io::Error::other)?;
                    let tls = ClientConnection::new(Arc::new(config), name);
                    let tls = tls.map_err(io::Error::other)?;
                    NetStream::Tls(Box::new(StreamOwned::new(tls, tcp)))
                }
                NetEndpoint::Unix(_) => return Err(io::Error::other("no local socket here")),
            };

            let handle = Handle(self.next);
            self.next += 1;
            self.streams.push((handle, stream));
            Ok(handle)
        }

        fn stream(&mut self, handle: Handle) -> Option<&mut NetStream> {
            let stream = self.streams.iter_mut().find(|(h, _)| *h == handle);
            stream.map(|(_, stream)| stream)
        }
    }

    /// The sockets the layer can ask for.
    enum NetStream {
        /// Plain TCP, for an `http://` URL.
        Tcp(TcpStream),
        /// TLS, for an `https://` URL, boxed: a rustls session is far
        /// bigger than a bare socket.
        Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
    }

    impl NetStream {
        /// Reads what the socket has, waiting `timeout` at most; a zero
        /// timeout takes only what already came.
        fn read(&mut self, buf: &mut [u8], timeout: Option<Duration>) -> io::Result<usize> {
            let zero = timeout.is_some_and(|timeout| timeout.is_zero());
            self.tcp().set_nonblocking(zero)?;

            if !zero {
                self.tcp().set_read_timeout(timeout)?;
            }

            let read = match self {
                Self::Tcp(stream) => stream.read(buf),
                Self::Tls(stream) => stream.read(buf),
            };

            self.tcp().set_nonblocking(false)?;
            read
        }

        /// Writes a whole piece, then flushes it.
        fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
            match self {
                Self::Tcp(stream) => stream.write_all(bytes),
                Self::Tls(stream) => {
                    stream.write_all(bytes)?;
                    stream.flush()
                }
            }
        }

        fn tcp(&self) -> &TcpStream {
            match self {
                Self::Tcp(stream) => stream,
                Self::Tls(stream) => stream.get_ref(),
            }
        }
    }

    /// Whether a read failed for want of bytes in time.
    fn is_timeout(err: &io::Error) -> bool {
        matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
    }

    /// A request named a handle the module does not hold.
    fn unknown() -> NetError {
        NetError::failed(io::Error::new(ErrorKind::NotFound, "Unknown stream"))
    }

    /// The module the catalogue reads.
    pub type Module<'a> = NetStd;

    /// Its slot.
    pub type Slot = slot::Net;
}
