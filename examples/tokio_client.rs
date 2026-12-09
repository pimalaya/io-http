//! # Tokio client
//!
//! Full tokio client: implement [`HttpClientAsync`] with the
//! [`HttpLayer`] over tokio sockets and tokio-rustls, then let the trait
//! supply the request surface.
//!
//! This is the "any other runtime" case. No pimalaya-stream host is
//! involved: the runtime, the sockets, the TLS stack and the read buffers
//! belong to the consumer, which answers the network requests the layer
//! asks. What stays in io-http is the protocol thinking: the layer keeps
//! one connection per origin, reuses it while the server keeps it alive,
//! and hands a redirect back as its response. Following it is the
//! caller's business, since only it knows whether the target is one it
//! meant to talk to.
//!
//! Run with: `URL=https://example.com/ cargo run --example tokio_client`

use std::{env, error::Error, io, pin::pin, sync::Arc};

use io_free::{
    buffer::{HostBuffers, ReadBufferNone, ReadBuffers},
    io::Io,
    net::{
        Handle, Net, NetError, NetOutput, NetRead, NetReadParams, NetWrite, NetWriteParams,
        NetYield,
        connect::{NetConnect, NetConnectTo, NetEndpoint},
        tls::NetTlsUpgrade,
    },
    pump::{Answer, Pump, PumpState},
};
use io_http::{
    client::{HttpClientAsync, error::HttpClientError},
    coroutine::{Http, HttpOutput, HttpYield},
    layer::HttpLayer,
    rfc9110::{request::HttpRequest, send::HttpRedirect},
};
use log::info;
use rustls::{ClientConfig, pki_types::ServerName};
use rustls_platform_verifier::ConfigVerifierExt;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time,
};
use tokio_rustls::{TlsConnector, client::TlsStream};
use url::Url;

/// Read buffers, sized for header-and-body traffic; a body moves out as
/// it is read.
const READ_BUFFER_SIZE: usize = 16 * 1024;
const READ_BUFFER_LIMIT: usize = 1024 * 1024;

/// How many redirects the caller is willing to follow.
const MAX_REDIRECTS: usize = 8;

/// The network vocabulary token the layer runs with.
const NET: Io<Net> = Io::new();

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

    let config = ClientConfig::with_platform_verifier()?;
    let mut client = HttpClientTokio {
        host: TokioHost {
            config,
            streams: Vec::new(),
            next: 0,
        },
        buffers: ReadBuffers::new(READ_BUFFER_SIZE, READ_BUFFER_LIMIT),
        layer: HttpLayer::default(),
    };

    for _ in 0..MAX_REDIRECTS {
        let request = HttpRequest::get(url.clone());

        let (sent, back) = tokio::spawn(async move {
            let sent = client.send(request).await;
            (sent, client)
        })
        .await?;

        client = back;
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

/// A tokio HTTP client: the layer, the read buffers of its connections
/// and the sockets behind them. Every request comes from
/// [`HttpClientAsync`].
struct HttpClientTokio {
    host: TokioHost,
    buffers: ReadBuffers,
    layer: HttpLayer,
}

impl HttpClientTokio {
    /// Answers one request of the [`Http`] vocabulary with the layer,
    /// itself answered by the tokio sockets.
    async fn answer(&mut self, request: HttpYield) -> HttpOutput<'static> {
        let Self {
            host,
            buffers,
            layer,
        } = self;

        let reply = pin!(layer.answer(NET, request));
        let mut pump = Pump::<Net, _, _>::new(reply, buffers);

        loop {
            match pump.resume() {
                PumpState::Yielded { request, answer } => host.answer(request, answer).await,
                PumpState::Complete(output) => break output,
            }
        }
    }
}

impl HttpClientAsync for HttpClientTokio {
    /// Kept as `impl Future + Send` rather than an `async fn`: a trait
    /// `async fn` cannot state that its future is Send, and that bound is
    /// what lets a request move onto a spawned task, as `main` does.
    #[allow(clippy::manual_async_fn)]
    fn run<F, T, E>(
        &mut self,
        coroutine: F,
    ) -> impl Future<Output = Result<T, HttpClientError>> + Send
    where
        F: Future<Output = Result<T, E>> + Send,
        T: Send,
        E: Send,
        HttpClientError: From<E>,
    {
        async move {
            let coroutine = pin!(coroutine);
            let mut pump = Pump::<Http, F, _>::new(coroutine, ReadBufferNone::default());

            let output = loop {
                match pump.resume() {
                    PumpState::Yielded { request, answer } => {
                        let reply = self.answer(request).await;
                        answer.reply(reply);
                    }
                    PumpState::Complete(output) => break output,
                }
            };

            Ok(output?)
        }
    }
}

/// The tokio sockets, each behind the handle it was given.
struct TokioHost {
    config: ClientConfig,
    streams: Vec<(Handle, TokioStream)>,
    next: u32,
}

impl TokioHost {
    /// Answers one network request of the layer.
    async fn answer(&mut self, request: NetYield, mut answer: Answer<'_, Net, &mut ReadBuffers>) {
        match request {
            NetYield::Connect(NetConnectTo { endpoint, .. }) => {
                match self.connect(endpoint).await {
                    Ok(handle) => answer.reply(NetOutput::Connect(Ok(handle))),
                    Err(err) => answer.fail::<NetConnect>(NetError::failed(err)),
                }
            }
            NetYield::Read(NetReadParams { handle, timeout }) => {
                let Some(stream) = self.stream(handle) else {
                    return answer.fail::<NetRead>(unknown());
                };

                let spare = match answer.spare(handle) {
                    Ok(spare) => spare,
                    Err(err) => return answer.fail::<NetRead>(err.into()),
                };

                let read = match timeout {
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
            NetYield::Write(NetWriteParams { handle, bytes }) => {
                let Some(stream) = self.stream(handle) else {
                    return answer.fail::<NetWrite>(unknown());
                };

                let written = stream.write_all(&bytes).await;
                answer.reply(NetOutput::Write(written.map_err(NetError::failed)));
            }
            NetYield::Close(handle) => {
                self.streams.retain(|(h, _)| *h != handle);
                answer.buffers().remove(handle);
                answer.reply(NetOutput::Close(Ok(())));
            }
            NetYield::TlsUpgrade(_) => {
                let err = io::Error::other("the layer never upgrades a stream");
                answer.fail::<NetTlsUpgrade>(NetError::failed(err));
            }
        }
    }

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

/// A request named a handle the host does not hold.
fn unknown() -> NetError {
    NetError::failed(io::Error::new(io::ErrorKind::NotFound, "Unknown stream"))
}

/// The sockets the layer can ask for.
enum TokioStream {
    /// Plain TCP, for an `http://` URL.
    Tcp(TcpStream),
    /// TLS, for an `https://` URL.
    ///
    /// Boxed because a rustls session is far bigger than a bare socket,
    /// and an enum is as wide as its widest variant.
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

    /// Writes a whole piece, then flushes it, so that the response read
    /// next is never held behind TLS bytes left in the session.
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
