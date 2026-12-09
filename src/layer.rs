//! # The HTTP layer
//!
//! Answers the requests of the [`Http`] vocabulary over io-free's network
//! requests, so that an application whose host answers only bytes runs
//! the coroutines of the API crates.
//!
//! [`HttpLayer`] keeps one connection per origin (scheme, host, port and
//! [`NetProfile`]), reused while the server keeps it alive and reopened
//! once the server closed it or refused reuse. A request with a safe
//! method (`GET`, `HEAD`, `OPTIONS`, `TRACE`, `PROPFIND`, `REPORT`), lost
//! with a reused connection before any byte of its response came, goes
//! again once on a new connection; a write lost so, `PUT` and `DELETE`
//! included, fails with its network error, since its first attempt may
//! have landed. An exchange dropped mid-way leaves its connection to the
//! layer, which closes it at the next call, and an idle connection the
//! dropped run touched, refused out of step, is reopened whatever the
//! method, since nothing of the request went. The endpoint comes from the
//! request URL: TCP for `http`, TLS offering [`HttpLayer::alpn`] for
//! `https`. Each exchange speaks HTTP/1.1 ([`http11_send`]), its body
//! moved out of the host's read buffer as it is read. A redirect comes
//! back as its 3xx response, never followed, and a redirect a coroutine
//! asks to decide ([`HttpRedirectDecide`]) gets what the coroutine
//! proposed.
//!
//! [`HttpRedirectDecide`]: crate::coroutine::HttpRedirectDecide
//! [`http11_send`]: crate::rfc9112::send::http11_send
//!
//! [`http_layer`] runs a coroutine over [`Http`] inside a coroutine over
//! the application's vocabulary, the io-free layer idiom: the inner
//! coroutine taken pinned by its caller, the layer state lent so that its
//! connections outlive one run.
//!
//! ```rust,ignore
//! io_free::app! {
//!     net: io_free_hosts::net::std;
//! }
//!
//! let mut app = App::new(&config);
//! let mut layer = HttpLayer::default();
//! let lent = &mut layer;
//!
//! let output = app.run(|io| async move {
//!     let inner = pin!(some_api_coroutine(Io::<Http>::new(), ...));
//!     http_layer(io, inner, lent).await
//! });
//! ```
//!
//! tests/client.rs runs this shape on a scripted catalogue. A host
//! holding requests of its own beside the HTTP ones writes the loop
//! itself, answering each HTTP request with [`HttpLayer::answer`] and
//! passing the others down.

use core::{future::Future, pin::Pin, time::Duration};

use alloc::{
    borrow::ToOwned,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use io_free::{
    buffer::ReadBufferNone,
    io::Io,
    net::{
        Handle, NetError, NetIo, NetOutOfStep,
        connect::{NetEndpoint, NetProfile},
    },
    pump::{Pump, PumpState},
};
use log::{debug, trace};
use url::{Host, Url};

use crate::{
    coroutine::{
        HTTP_SAFE_METHODS, Http, HttpOutput, HttpSendError, HttpSendParams, HttpStream,
        HttpStreamHead, HttpYield,
    },
    rfc9110::{request::HttpRequest, response::HttpResponse, send::HttpSendOptions},
    rfc9112::{
        body::HttpBodyRead,
        read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN,
        send::{Http11SendError, http11_send_head},
    },
};

/// The timeout of the read checking an idle connection before its reuse:
/// none, so that the read takes only the bytes already there and costs no
/// timer tick (io-free's contract for a zero timeout on a network read).
///
/// A read finding nothing finds the connection alive; the end of the
/// stream or a byte finds it closed or broken, to be reopened.
pub const HTTP_LAYER_PROBE_TIMEOUT: Duration = Duration::ZERO;

/// The connections of an [`http_layer`], and the streams open on them.
///
/// It outlives the coroutines the layer runs: lend it to each, so that
/// the connections a coroutine left alive serve the next.
#[derive(Debug)]
pub struct HttpLayer {
    /// The application protocols an `https` connection offers through
    /// ALPN: `http/1.1` by default.
    pub alpn: Vec<String>,
    /// Maximum size in bytes of a response head, and of the trailer
    /// section of a chunked body. Defaults to
    /// [`HTTP_DEFAULT_MAX_HEADERS_LEN`].
    pub max_headers_len: usize,
    /// Whether an idle connection is read before its reuse, asking
    /// [`HTTP_LAYER_PROBE_TIMEOUT`], to find whether the server closed
    /// it: `true` by default.
    ///
    /// A host whose reads cannot time out turns it off. The layer then
    /// finds a closed connection by the request it sends on it: it sends
    /// a request of a safe method again on a new connection, while a write
    /// fails with its network error.
    pub probe: bool,
    /// The connections kept alive, at most one per origin.
    idle: Vec<HttpConnection>,
    /// The streams whose body is being read, each on its connection.
    streams: Vec<(HttpStream, HttpBody)>,
    /// The handles lent to an exchange. One still here when the next call
    /// comes belongs to an exchange dropped mid-way, and is closed.
    busy: Vec<Handle>,
    /// The handles failed exchanges left open, closed before the next.
    stale: Vec<Handle>,
    next_stream: u32,
}

impl HttpLayer {
    /// Answers one request of the [`Http`] vocabulary over `io`.
    ///
    /// A redirect to decide ([`HttpYield::RedirectDecide`]) gets what its
    /// coroutine proposed: a host deciding redirects itself matches it
    /// before handing the other requests here.
    pub async fn answer<V: NetIo>(&mut self, io: Io<V>, request: HttpYield) -> HttpOutput<'static> {
        match request {
            HttpYield::Send(params) => HttpOutput::Send(self.send(io, params).await),
            HttpYield::StreamOpen(params) => {
                HttpOutput::StreamOpen(self.stream_open(io, params).await)
            }
            HttpYield::StreamRead(stream) => {
                HttpOutput::StreamRead(self.stream_read(io, stream).await)
            }
            HttpYield::StreamClose(stream) => {
                HttpOutput::StreamClose(self.stream_close(io, stream).await)
            }
            HttpYield::RedirectDecide(params) => HttpOutput::RedirectDecide(params.proposed),
        }
    }

    /// Sends `params.request` on the connection of its origin and
    /// receives its response, the body whole.
    pub async fn send<V: NetIo>(
        &mut self,
        io: Io<V>,
        params: HttpSendParams,
    ) -> Result<HttpResponse, HttpSendError> {
        let (mut response, mut open) = self.exchange(io, params).await?;
        let handle = open.connection.handle;

        match open.body.read_to_end(io, handle).await {
            Ok(body) => {
                response.body = body;
                self.checkin(io, open.connection, open.keep_alive).await;
                Ok(response)
            }
            Err(err) => {
                let err = Http11SendError::body(err, open.opts);
                Err(self.discard(io, handle, err).await)
            }
        }
    }

    /// Sends `params.request` on the connection of its origin and
    /// receives the head of its response; its body is read with
    /// [`Self::stream_read`].
    pub async fn stream_open<V: NetIo>(
        &mut self,
        io: Io<V>,
        params: HttpSendParams,
    ) -> Result<HttpStreamHead, HttpSendError> {
        let (response, open) = self.exchange(io, params).await?;
        let stream = HttpStream(self.next_stream);
        self.next_stream = self.next_stream.wrapping_add(1);

        self.release(open.connection.handle);
        self.streams.push((stream, open));
        Ok(HttpStreamHead { stream, response })
    }

    /// Reads the next piece of the body of `stream`, `None` once it
    /// ended, its connection then kept alive or closed.
    pub async fn stream_read<V: NetIo>(
        &mut self,
        io: Io<V>,
        stream: HttpStream,
    ) -> Result<Option<Vec<u8>>, HttpSendError> {
        self.reclaim(io).await?;

        let Some(i) = self.streams.iter().position(|(s, _)| *s == stream) else {
            return Err(HttpSendError::UnknownStream(stream));
        };

        let (_, open) = &mut self.streams[i];
        let next = open.body.next(io, open.connection.handle).await;

        match next {
            Ok(Some(piece)) => Ok(Some(piece)),
            Ok(None) => {
                let open = self.take_stream(i);
                self.checkin(io, open.connection, open.keep_alive).await;
                Ok(None)
            }
            Err(err) => {
                let open = self.take_stream(i);
                let err = Http11SendError::body(err, open.opts);
                Err(self.discard(io, open.connection.handle, err).await)
            }
        }
    }

    /// Ends `stream`: its connection is closed unless the body was read
    /// whole.
    pub async fn stream_close<V: NetIo>(
        &mut self,
        io: Io<V>,
        stream: HttpStream,
    ) -> Result<(), HttpSendError> {
        self.reclaim(io).await?;

        let Some(i) = self.streams.iter().position(|(s, _)| *s == stream) else {
            return Err(HttpSendError::UnknownStream(stream));
        };

        let open = self.take_stream(i);

        if open.body.is_done() {
            self.checkin(io, open.connection, open.keep_alive).await;
            return Ok(());
        }

        debug!("close stream before its body ended");
        let closed = self.close_lent(io, open.connection.handle).await;
        closed.map_err(HttpSendError::Net)
    }

    /// Closes every connection, the streams' too.
    pub async fn close<V: NetIo>(&mut self, io: Io<V>) -> Result<(), HttpSendError> {
        let idle = self.idle.drain(..).map(|c| c.handle);
        let streams = self.streams.drain(..).map(|(_, s)| s.connection.handle);
        self.stale.extend(idle.chain(streams));
        self.reclaim(io).await
    }

    /// Sends the request of `params` on the connection of its origin and
    /// receives the head of its response, giving it with the body to
    /// read.
    ///
    /// A request lost with a reused connection before any byte of its
    /// response came (the write failed, or the first read met the end of
    /// the stream or a reset) is sent again once, on a new connection,
    /// when its method is safe ([`is_safe`]): the server closing an idle
    /// connection as the request went, it most likely never saw it, and a
    /// safe request seen twice changes nothing. Any other request fails
    /// with the error that lost it.
    ///
    /// A reused connection a dropped run left out of step is reopened for
    /// any method: io-free refused the request before any byte of it went.
    async fn exchange<V: NetIo>(
        &mut self,
        io: Io<V>,
        params: HttpSendParams,
    ) -> Result<(HttpResponse, HttpBody), HttpSendError> {
        let (request, profile, opts) = self.split(params);
        let (mut connection, mut reused) = self.checkout(io, &request, profile).await?;

        loop {
            let handle = connection.handle;
            let mut seen = false;
            let sent = http11_send_head(io, handle, &request, opts, &mut seen).await;

            match sent {
                Ok((response, keep_alive, body)) => {
                    let open = HttpBody {
                        connection,
                        keep_alive,
                        body,
                        opts,
                    };

                    return Ok((response, open));
                }
                Err(err) if reused && is_out_of_step(&err) => {
                    debug!(
                        "connection to {} out of step, reopen",
                        connection.origin.host
                    );

                    self.close_lent(io, handle)
                        .await
                        .map_err(HttpSendError::Net)?;
                    connection = self.connect(io, connection.origin).await?;
                    reused = false;
                }
                Err(err) if reused && !seen && is_lost(&err) && is_safe(&request) => {
                    debug!("connection to {} lost, send again", connection.origin.host);
                    trace!("{err}");

                    self.close_lent(io, handle)
                        .await
                        .map_err(HttpSendError::Net)?;
                    connection = self.connect(io, connection.origin).await?;
                    reused = false;
                }
                Err(err) => return Err(self.discard(io, handle, err).await),
            }
        }
    }

    /// The request of `params`, the profile it connects with and the
    /// limits of its exchange.
    fn split(&self, params: HttpSendParams) -> (HttpRequest, NetProfile, HttpSendOptions) {
        let opts = HttpSendOptions {
            max_headers_len: self.max_headers_len,
            max_body_len: params.max_body_len,
        };

        (params.request, params.profile, opts)
    }

    /// The connection `request` goes on, lent to its exchange: the one
    /// kept alive for its origin when the server did not close it, else
    /// a new one. Gives whether it was reused.
    ///
    /// A request that cannot be serialised fails first, no connection
    /// opened.
    async fn checkout<V: NetIo>(
        &mut self,
        io: Io<V>,
        request: &HttpRequest,
        profile: NetProfile,
    ) -> Result<(HttpConnection, bool), HttpSendError> {
        if let Err(err) = request.validate() {
            return Err(HttpSendError::Send(err.into()));
        }

        let origin = HttpOrigin::new(&request.url, profile)?;
        self.reclaim(io).await?;

        if let Some(i) = self.idle.iter().position(|c| c.origin == origin) {
            let connection = self.idle.swap_remove(i);
            let handle = connection.handle;
            self.busy.push(handle);

            match probe(io, handle, self.probe).await {
                Ok(true) => {
                    debug!("reuse connection to {}", origin.host);
                    return Ok((connection, true));
                }
                Ok(false) => {
                    debug!("connection to {} closed by the server", origin.host);
                    let closed = self.close_lent(io, handle).await;
                    closed.map_err(HttpSendError::Net)?;
                }
                Err(err) => {
                    self.release(handle);
                    self.stale.push(handle);
                    return Err(HttpSendError::Net(err));
                }
            }
        }

        Ok((self.connect(io, origin).await?, false))
    }

    /// Opens a new connection to `origin`, lent to its exchange.
    async fn connect<V: NetIo>(
        &mut self,
        io: Io<V>,
        origin: HttpOrigin,
    ) -> Result<HttpConnection, HttpSendError> {
        debug!("connect to {}", origin.host);
        trace!("port: {}", origin.port);

        let endpoint = origin.endpoint(self.alpn.clone());

        match io.connect(endpoint, origin.profile).await {
            Ok(handle) => {
                self.busy.push(handle);
                Ok(HttpConnection { origin, handle })
            }
            Err(err) => Err(HttpSendError::Connect(err)),
        }
    }

    /// Keeps `connection` alive for its origin when the server allows it
    /// and none is kept already, else closes it.
    async fn checkin<V: NetIo>(&mut self, io: Io<V>, connection: HttpConnection, keep_alive: bool) {
        if keep_alive && !self.idle.iter().any(|c| c.origin == connection.origin) {
            self.release(connection.handle);
            self.idle.push(connection);
            return;
        }

        let _ = self.close_lent(io, connection.handle).await;
    }

    /// Closes the connection a failed exchange left mid-response, unless
    /// the host interrupted it: then it is closed before the next
    /// exchange, the coroutine returning at once.
    async fn discard<V: NetIo>(
        &mut self,
        io: Io<V>,
        handle: Handle,
        err: Http11SendError,
    ) -> HttpSendError {
        match err {
            Http11SendError::Net(NetError::Interrupted) => {
                self.release(handle);
                self.stale.push(handle);
            }
            _ => {
                let _ = self.close_lent(io, handle).await;
            }
        }

        err.into()
    }

    /// Takes the body of the stream at `i`, its connection lent until it
    /// is kept or closed.
    fn take_stream(&mut self, i: usize) -> HttpBody {
        let (_, open) = self.streams.swap_remove(i);
        self.busy.push(open.connection.handle);
        open
    }

    /// Closes `handle`, lent to an exchange; an interrupted close leaves
    /// it to the next call.
    ///
    /// Another failure of the close is dropped: the handle is gone either
    /// way.
    async fn close_lent<V: NetIo>(&mut self, io: Io<V>, handle: Handle) -> Result<(), NetError> {
        let closed = io.close(handle).await;
        self.release(handle);

        match closed {
            Err(NetError::Interrupted) => {
                self.stale.push(handle);
                Err(NetError::Interrupted)
            }
            _ => Ok(()),
        }
    }

    /// Takes `handle` back from its exchange.
    fn release(&mut self, handle: Handle) {
        self.busy.retain(|busy| *busy != handle);
    }

    /// Closes the handles failed exchanges left open, and those of
    /// exchanges dropped mid-way.
    ///
    /// A handle stays listed until its close is answered, so that a call
    /// dropped mid-close leaves it to the next.
    async fn reclaim<V: NetIo>(&mut self, io: Io<V>) -> Result<(), HttpSendError> {
        if !self.busy.is_empty() {
            debug!("close {} connections of dropped exchanges", self.busy.len());
            self.stale.append(&mut self.busy);
        }

        while let Some(&handle) = self.stale.last() {
            if let Err(NetError::Interrupted) = io.close(handle).await {
                return Err(HttpSendError::Net(NetError::Interrupted));
            }

            self.stale.pop();
        }

        Ok(())
    }
}

impl Default for HttpLayer {
    fn default() -> Self {
        Self {
            alpn: vec![String::from("http/1.1")],
            max_headers_len: HTTP_DEFAULT_MAX_HEADERS_LEN,
            probe: true,
            idle: Vec::new(),
            streams: Vec::new(),
            busy: Vec::new(),
            stale: Vec::new(),
            next_stream: 0,
        }
    }
}

/// Where a connection goes: one is kept alive per origin.
#[derive(Clone, Debug, Eq, PartialEq)]
struct HttpOrigin {
    tls: bool,
    host: String,
    port: u16,
    profile: NetProfile,
}

impl HttpOrigin {
    /// The origin of `url`, connected with `profile`.
    fn new(url: &Url, profile: NetProfile) -> Result<Self, HttpSendError> {
        let tls = match url.scheme() {
            "http" => false,
            "https" => true,
            scheme => return Err(HttpSendError::UrlUnsupportedScheme(scheme.to_owned())),
        };

        let host = match url.host() {
            Some(Host::Domain(domain)) => domain.to_owned(),
            Some(Host::Ipv4(addr)) => addr.to_string(),
            Some(Host::Ipv6(addr)) => addr.to_string(),
            None => return Err(HttpSendError::UrlMissingHost),
        };

        let port = match url.port_or_known_default() {
            Some(port) => port,
            None if tls => 443,
            None => 80,
        };

        Ok(Self {
            tls,
            host,
            port,
            profile,
        })
    }

    /// Where a connection to this origin goes: TCP, or TLS offering
    /// `alpn`, the host being the certificate name.
    fn endpoint(&self, alpn: Vec<String>) -> NetEndpoint {
        let host = self.host.clone();
        let port = self.port;

        match self.tls {
            true => NetEndpoint::Tls { host, port, alpn },
            false => NetEndpoint::Tcp { host, port },
        }
    }
}

/// An open connection and its origin.
#[derive(Debug)]
struct HttpConnection {
    origin: HttpOrigin,
    handle: Handle,
}

/// A response body to read, on its connection.
#[derive(Debug)]
struct HttpBody {
    connection: HttpConnection,
    keep_alive: bool,
    body: HttpBodyRead,
    opts: HttpSendOptions,
}

/// Runs `inner`, a coroutine over [`Http`], answering its requests with
/// `layer` over the network requests of `io`.
///
/// The inner coroutine is pinned by the caller and handed to the layer's
/// pump as is. The reads go straight to the host's buffers: the layer
/// holds no buffer of its own, and copies a response body once, out of
/// the host's buffer.
pub async fn http_layer<V, F>(io: Io<V>, inner: Pin<&mut F>, layer: &mut HttpLayer) -> F::Output
where
    V: NetIo,
    F: Future + ?Sized,
{
    let mut pump = Pump::<Http, _, _>::new(inner, ReadBufferNone::default());

    loop {
        match pump.resume() {
            PumpState::Yielded { request, answer } => {
                let reply = layer.answer(io, request).await;
                answer.reply(reply);
            }
            PumpState::Complete(output) => break output,
        }
    }
}

/// Where a connection for `url` goes: TCP for `http`, TLS offering `alpn`
/// for `https`.
pub(crate) fn http_endpoint(url: &Url, alpn: Vec<String>) -> Result<NetEndpoint, HttpSendError> {
    let origin = HttpOrigin::new(url, NetProfile::default())?;
    Ok(origin.endpoint(alpn))
}

/// Whether the idle connection `handle` is still open: no byte waits on
/// it, and, with `read`, a read asking [`HTTP_LAYER_PROBE_TIMEOUT`] finds
/// nothing.
///
/// A byte nobody asked for (a late `408 Request Timeout`, say) or the end
/// of the stream finds it closed or broken, so that no stale byte answers
/// the next exchange. Fails only when the host interrupts the read.
async fn probe<V: NetIo>(io: Io<V>, handle: Handle, read: bool) -> Result<bool, NetError> {
    let unread = io.peek(handle, |view| !view.data().is_empty() || view.eof());

    if unread.await {
        return Ok(false);
    }

    if !read {
        return Ok(true);
    }

    match io
        .read_timeout(handle, HTTP_LAYER_PROBE_TIMEOUT, |_| ())
        .await
    {
        Err(NetError::TimedOut) => Ok(true),
        Err(NetError::Interrupted) => Err(NetError::Interrupted),
        Ok(()) | Err(_) => Ok(false),
    }
}

/// Whether `err` tells a connection lost with nothing more: the end of
/// the stream, or the host's failure (a reset, a broken pipe). A timeout,
/// an interruption or a malformed response tells something else.
fn is_lost(err: &Http11SendError) -> bool {
    matches!(
        err,
        Http11SendError::Eof | Http11SendError::Net(NetError::Eof | NetError::Failed(_))
    )
}

/// Whether `err` is io-free's refusal of a stream a dropped run left out of
/// step ([`NetOutOfStep`]): refused unseen by the host, before any byte of
/// the request went, so that any method goes again on a new connection.
fn is_out_of_step(err: &Http11SendError) -> bool {
    match err {
        Http11SendError::Net(NetError::Failed(err)) => err.is::<NetOutOfStep>(),
        _ => false,
    }
}

/// Whether `request` may be sent twice: its method is safe
/// ([`HTTP_SAFE_METHODS`]).
///
/// A write is never sent twice, idempotent or not (`PUT`, `DELETE`, RFC
/// 9110 §9.2.2; the WebDAV writes, RFC 4918 §9): its first attempt may
/// have landed, and its resend would answer misleadingly (a 404 to a
/// landed `DELETE`, a 412 to a landed guarded `PUT`). It fails with its
/// network error instead, for its caller to decide knowing what happened.
fn is_safe(request: &HttpRequest) -> bool {
    HTTP_SAFE_METHODS.contains(&request.method.as_str())
}
