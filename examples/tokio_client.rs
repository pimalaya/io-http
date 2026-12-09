//! # Tokio catalogue
//!
//! HTTP/1.1 requests through [`HttpRunAsync::http_send`] on an
//! `app_async!` catalogue whose net module answers with tokio sockets and
//! tokio-rustls, each command spawned on a tokio task.
//!
//! This is the "any other runtime" case: the runtime, the sockets, the
//! TLS stack belong to the module, written here. What stays in io-http is
//! the protocol thinking: the layer keeps one connection per origin,
//! reuses it while the server keeps it alive, and hands a redirect back as
//! its response. Following it is the caller's business, since only it
//! knows whether the target is one it meant to talk to.
//!
//! Run with: `URL=https://example.com/ cargo run --example tokio_client`

use std::{env, error::Error};

use io_http::{
    client::HttpRunAsync,
    layer::HttpLayer,
    rfc9110::{request::HttpRequest, send::HttpRedirect},
};
use log::info;
use url::Url;

/// How many redirects the caller is willing to follow.
const MAX_REDIRECTS: usize = 8;

io_free::app_async! {
    net: crate::net;
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    env_logger::init();

    let mut url: Url = match env::var("URL") {
        Ok(url) => url.parse()?,
        Err(_) => "https://example.com/".parse()?,
    };

    rustls::crypto::ring::default_provider()
        .install_default()
        .ok();

    let mut app = App::new(&());
    let mut layer = HttpLayer::default();

    for _ in 0..MAX_REDIRECTS {
        let request = HttpRequest::get(url.clone());

        let (sent, back, kept) = tokio::spawn(async move {
            let sent = app.http_send(&mut layer, request).await;
            (sent, app, layer)
        })
        .await?;

        (app, layer) = (back, kept);
        let response = sent?;

        match HttpRedirect::from_response(&url, &response) {
            Some(redirect) => {
                info!("redirected to {} ({})", redirect.url, *response.status);
                url = redirect.url;
            }
            None => {
                println!("{} {}", response.version, *response.status);

                for (key, val) in &response.headers {
                    println!("{key}: {val}");
                }

                print!("{}", String::from_utf8_lossy(&response.body));
                return Ok(());
            }
        }
    }

    Err("too many redirects".into())
}

/// A tokio net module: TCP, and TLS offering the ALPN protocols asked.
mod net {
    use std::{io, sync::Arc};

    use io_free::{
        app::{self, ServeAsync},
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
    use rustls::{ClientConfig, pki_types::ServerName};
    use rustls_platform_verifier::ConfigVerifierExt;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
        time,
    };
    use tokio_rustls::{TlsConnector, client::TlsStream};

    /// The sockets, each behind the handle it was given.
    pub struct NetTokio {
        config: ClientConfig,
        streams: Vec<(Handle, TokioStream)>,
        next: u32,
    }

    impl app::Module<'_> for NetTokio {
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

    impl<V: NetIo + Yields<NetOpen>> ServeAsync<Net, V> for NetTokio {
        async fn serve<B: HostBuffers>(&mut self, ask: NetYield, mut answer: Answer<'_, V, B>) {
            match ask {
                NetYield::Connect(to) => match self.connect(to.endpoint).await {
                    Ok(handle) => answer.reply(<V as Yields<NetConnect>>::reply(Ok(handle))),
                    Err(err) => answer.fail::<NetConnect>(NetError::failed(err)),
                },
                NetYield::Open(to) => match self.connect(to.endpoint).await {
                    Ok(handle) => answer.reply(<V as Yields<NetOpen>>::reply(Ok(handle))),
                    Err(err) => answer.fail::<NetOpen>(NetError::failed(err)),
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

                    let read = match params.timeout {
                        Some(timeout) => match time::timeout(timeout, stream.read(spare)).await {
                            Ok(read) => read,
                            Err(_) => return answer.fail::<NetRead>(NetError::TimedOut),
                        },
                        None => stream.read(spare).await,
                    };

                    match read {
                        Ok(n) => answer.filled(handle, n),
                        Err(err) => answer.fail::<NetRead>(NetError::failed(err)),
                    }
                }
                NetYield::Write(params) => {
                    let Some(stream) = self.stream(params.handle) else {
                        return answer.fail::<NetWrite>(unknown());
                    };

                    let written = stream.write_all(&params.bytes).await;
                    answer.reply(<V as Yields<NetWrite>>::reply(
                        written.map_err(NetError::failed),
                    ));
                }
                NetYield::Close(handle) => {
                    self.streams.retain(|(h, _)| *h != handle);
                    answer.buffers().remove(handle);
                    answer.reply(<V as Yields<NetClose>>::reply(Ok(())));
                }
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

    impl NetTokio {
        /// Opens a socket to `endpoint`, TLS offering its ALPN protocols.
        async fn connect(&mut self, endpoint: NetEndpoint) -> io::Result<Handle> {
            let stream = match endpoint {
                NetEndpoint::Tcp { host, port } => {
                    TokioStream::Tcp(TcpStream::connect((host.as_str(), port)).await?)
                }
                NetEndpoint::Tls { host, port, alpn } => {
                    let mut config = self.config.clone();
                    config.alpn_protocols = alpn.into_iter().map(String::into_bytes).collect();
                    let connector = TlsConnector::from(Arc::new(config));
                    let tcp = TcpStream::connect((host.as_str(), port)).await?;
                    let name = ServerName::try_from(host).map_err(io::Error::other)?;
                    TokioStream::Tls(Box::new(connector.connect(name, tcp).await?))
                }
                NetEndpoint::Unix(_) => return Err(io::Error::other("no local socket here")),
            };

            let handle = Handle(self.next);
            self.next += 1;
            self.streams.push((handle, stream));
            Ok(handle)
        }

        fn stream(&mut self, handle: Handle) -> Option<&mut TokioStream> {
            let stream = self.streams.iter_mut().find(|(h, _)| *h == handle);
            stream.map(|(_, stream)| stream)
        }
    }

    /// The sockets the layer can ask for.
    enum TokioStream {
        /// Plain TCP, for an `http://` URL.
        Tcp(TcpStream),
        /// TLS, for an `https://` URL, boxed: a rustls session is far
        /// bigger than a bare socket.
        Tls(Box<TlsStream<TcpStream>>),
    }

    impl TokioStream {
        /// Reads whatever the socket has.
        async fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match self {
                Self::Tcp(stream) => stream.read(buf).await,
                Self::Tls(stream) => stream.read(buf).await,
            }
        }

        /// Writes a whole piece, then flushes it, so that the response
        /// read next is never held behind TLS bytes left in the session.
        async fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
            match self {
                Self::Tcp(stream) => stream.write_all(bytes).await,
                Self::Tls(stream) => {
                    stream.write_all(bytes).await?;
                    stream.flush().await
                }
            }
        }
    }

    /// A request named a handle the module does not hold.
    fn unknown() -> NetError {
        NetError::failed(io::Error::new(io::ErrorKind::NotFound, "Unknown stream"))
    }

    /// The module the catalogue reads.
    pub type Module<'a> = NetTokio;

    /// Its slot.
    pub type Slot = slot::Net;
}
