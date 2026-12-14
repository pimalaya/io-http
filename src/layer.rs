//! # The HTTP layer
//!
//! Answers the requests of the [`Http`] vocabulary over io-net's network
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
//! use io_free::app;
//!
//! app! {
//!     net: io_net_std;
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
//! A host holding requests of its own beside the HTTP ones writes the
//! loop itself, answering each HTTP request with [`HttpLayer::answer`] and
//! passing the others down.

use core::{future::Future, pin::Pin, time::Duration};

use alloc::{
    borrow::ToOwned,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use io_free::{
    buffer::{Handle, ReadBufferNone},
    io::Io,
    pump::{Pump, PumpState},
};
use io_net::{
    NetAsk, NetError, NetIo, NetOutOfStep,
    connect::{NetEndpoint, NetProfile},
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
/// timer tick (io-net's contract for a zero timeout on a network read).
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

        match self.end_stream(open) {
            HttpStreamEnd::Kept => Ok(()),
            HttpStreamEnd::Close(handle) => {
                let _ = self.close_lent(io, handle).await;
                Ok(())
            }
            HttpStreamEnd::Cut(handle) => {
                debug!("close stream before its body ended");
                let closed = self.close_lent(io, handle).await;
                closed.map_err(HttpSendError::Net)
            }
        }
    }

    /// Closes every connection, the streams' too.
    pub async fn close<V: NetIo>(&mut self, io: Io<V>) -> Result<(), HttpSendError> {
        self.retire();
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
                Err(err) => {
                    match http_layer_after_error(&err, reused, seen, &request.method) {
                        HttpLayerNext::Reopen => debug!(
                            "connection to {} out of step, reopen",
                            connection.origin.host
                        ),
                        HttpLayerNext::Resend => {
                            debug!("connection to {} lost, send again", connection.origin.host);
                            trace!("{err}");
                        }
                        HttpLayerNext::Fail => return Err(self.discard(io, handle, err).await),
                    }

                    self.close_lent(io, handle)
                        .await
                        .map_err(HttpSendError::Net)?;
                    connection = self.connect(io, connection.origin).await?;
                    reused = false;
                }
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

        if let Some(connection) = self.take_idle(&origin) {
            let handle = connection.handle;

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
                    self.leave_stale(handle);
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
        if let Some(handle) = self.keep(connection, keep_alive) {
            let _ = self.close_lent(io, handle).await;
        }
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
        match http_layer_discard(&err) {
            HttpDiscard::LeaveStale => self.leave_stale(handle),
            HttpDiscard::CloseNow => {
                let _ = self.close_lent(io, handle).await;
            }
        }

        err.into()
    }

    /// Takes the idle connection of `origin`, lent to its exchange.
    fn take_idle(&mut self, origin: &HttpOrigin) -> Option<HttpConnection> {
        let i = self.idle.iter().position(|c| c.origin == *origin)?;
        let connection = self.idle.swap_remove(i);
        self.busy.push(connection.handle);
        Some(connection)
    }

    /// Keeps `connection`, lent to an exchange, alive for its origin when
    /// the server allows it and none is kept already; else gives its
    /// handle, to close.
    fn keep(&mut self, connection: HttpConnection, keep_alive: bool) -> Option<Handle> {
        if keep_alive && !self.idle.iter().any(|c| c.origin == connection.origin) {
            self.release(connection.handle);
            self.idle.push(connection);
            return None;
        }

        Some(connection.handle)
    }

    /// Ends the stream whose body is `open`: kept as [`Self::keep`] says
    /// once read whole, else cut.
    fn end_stream(&mut self, open: HttpBody) -> HttpStreamEnd {
        if !open.body.is_done() {
            return HttpStreamEnd::Cut(open.connection.handle);
        }

        match self.keep(open.connection, open.keep_alive) {
            Some(handle) => HttpStreamEnd::Close(handle),
            None => HttpStreamEnd::Kept,
        }
    }

    /// Takes `handle` back from its exchange, to close before the next.
    fn leave_stale(&mut self, handle: Handle) {
        self.release(handle);
        self.stale.push(handle);
    }

    /// Leaves every connection to close before the next exchange, the idle
    /// ones and the streams'.
    fn retire(&mut self) {
        let idle = self.idle.drain(..).map(|c| c.handle);
        let streams = self.streams.drain(..).map(|(_, s)| s.connection.handle);
        self.stale.extend(idle.chain(streams));
    }

    /// Leaves the handles still lent, those of exchanges dropped mid-way,
    /// to close.
    fn retire_busy(&mut self) {
        if !self.busy.is_empty() {
            debug!("close {} connections of dropped exchanges", self.busy.len());
            self.stale.append(&mut self.busy);
        }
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
        self.retire_busy();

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
    let unread = unread.await;

    let read = match !unread && read {
        true => {
            let read = io.read_timeout(handle, HTTP_LAYER_PROBE_TIMEOUT, |_| ());
            Some(read.await)
        }
        false => None,
    };

    http_layer_probe_verdict(unread, read)
}

/// Whether an idle connection is still open, `unread` when a byte or the
/// end of the stream waits on it, `read` the answer to the probe read when
/// one was asked: a timeout finds it alive, an interruption fails, anything
/// else finds it closed.
fn http_layer_probe_verdict(
    unread: bool,
    read: Option<Result<(), NetError>>,
) -> Result<bool, NetError> {
    if unread {
        return Ok(false);
    }

    match read {
        None | Some(Err(NetError::TimedOut)) => Ok(true),
        Some(Err(NetError::Interrupted)) => Err(NetError::Interrupted),
        Some(Ok(()) | Err(_)) => Ok(false),
    }
}

/// What the layer does once an exchange failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HttpLayerNext {
    /// Reopens the connection and sends the request again, whatever its
    /// method: a reused connection a dropped run left out of step.
    Reopen,
    /// Reopens the connection and sends the request again: a safe request
    /// lost with a reused connection before any byte of its response.
    Resend,
    /// Fails with the error.
    Fail,
}

/// What follows an exchange failed with `err`, on a connection `reused`
/// or new, `seen` once a byte of its response came, its request's method
/// `method`.
///
/// A request lost (the write failed, or the first read met the end of the
/// stream or a reset) is resent once when its method is safe
/// ([`is_safe`]); a reused connection refused out of step is reopened for
/// any method. A new connection, and a response begun, always fail.
fn http_layer_after_error(
    err: &Http11SendError,
    reused: bool,
    seen: bool,
    method: &str,
) -> HttpLayerNext {
    if reused && is_out_of_step(err) {
        HttpLayerNext::Reopen
    } else if reused && !seen && is_lost(err) && is_safe(method) {
        HttpLayerNext::Resend
    } else {
        HttpLayerNext::Fail
    }
}

/// What becomes of the connection of an exchange that failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HttpDiscard {
    /// Closed now.
    CloseNow,
    /// Left to close before the next exchange: the host interrupted it.
    LeaveStale,
}

/// What becomes of the connection of an exchange failed with `err`: an
/// interrupted one is left stale, so that the coroutine returns at once,
/// any other closed now.
fn http_layer_discard(err: &Http11SendError) -> HttpDiscard {
    match err {
        Http11SendError::Net(NetError::Interrupted) => HttpDiscard::LeaveStale,
        _ => HttpDiscard::CloseNow,
    }
}

/// How a stream ends.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HttpStreamEnd {
    /// Its body read whole, its connection kept alive.
    Kept,
    /// Its body read whole, its connection to close.
    Close(Handle),
    /// Its body not read whole, its connection to close.
    Cut(Handle),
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

/// Whether `err` is the pump's refusal of a stream a dropped run left out of
/// step ([`NetOutOfStep`]): refused unseen by the host, before any byte of
/// the request went, so that any method goes again on a new connection.
fn is_out_of_step(err: &Http11SendError) -> bool {
    match err {
        Http11SendError::Net(NetError::Failed(err)) => err.is::<NetOutOfStep>(),
        _ => false,
    }
}

/// Whether a request of `method` may be sent twice: its method is safe
/// ([`HTTP_SAFE_METHODS`]).
///
/// A write is never sent twice, idempotent or not (`PUT`, `DELETE`, RFC
/// 9110 §9.2.2; the WebDAV writes, RFC 4918 §9): its first attempt may
/// have landed, and its resend would answer misleadingly (a 404 to a
/// landed `DELETE`, a 412 to a landed guarded `PUT`). It fails with its
/// network error instead, for its caller to decide knowing what happened.
fn is_safe(method: &str) -> bool {
    HTTP_SAFE_METHODS.contains(&method)
}

#[cfg(test)]
mod tests {
    use core::{error::Error, fmt};

    use alloc::{string::String, vec, vec::Vec};

    use io_free::buffer::Handle;
    use io_net::{
        NetError, NetOutOfStep,
        connect::{NetEndpoint, NetProfile},
    };
    use url::Url;

    use crate::{
        coroutine::{HTTP_SAFE_METHODS, HttpSendError, HttpStream},
        layer::*,
        rfc9110::send::HttpSendOptions,
        rfc9112::{
            body::{HttpBodyFraming, HttpBodyRead},
            send::Http11SendError,
        },
    };

    #[derive(Debug)]
    struct Reset;

    impl fmt::Display for Reset {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("connection reset")
        }
    }

    impl Error for Reset {}

    fn origin(url: &str, profile: u32) -> HttpOrigin {
        HttpOrigin::new(&Url::parse(url).unwrap(), NetProfile(profile)).unwrap()
    }

    fn connection(url: &str, profile: u32, handle: u32) -> HttpConnection {
        let origin = origin(url, profile);
        let handle = Handle(handle);
        HttpConnection { origin, handle }
    }

    /// A body on `handle` of `len` bytes, none of them read.
    fn body(handle: u32, len: usize, keep_alive: bool) -> HttpBody {
        let opts = HttpSendOptions::default();
        let framing = HttpBodyFraming::Length(len);

        HttpBody {
            connection: connection("http://example.com/", 0, handle),
            keep_alive,
            body: HttpBodyRead::new(framing, opts).unwrap(),
            opts,
        }
    }

    /// The ways a connection is lost with nothing more: the end of the
    /// stream, read by the exchange or answered by the host, and a reset.
    fn lost() -> [Http11SendError; 3] {
        [
            Http11SendError::Eof,
            Http11SendError::Net(NetError::Eof),
            Http11SendError::Net(NetError::failed(Reset)),
        ]
    }

    fn out_of_step() -> Http11SendError {
        Http11SendError::Net(NetError::failed(NetOutOfStep))
    }

    #[test]
    fn origin_tells_scheme_host_port_and_profile_apart() {
        let a = origin("http://example.com/a", 0);

        assert_eq!(a, origin("http://example.com/b", 0));
        assert_eq!(a, origin("http://example.com:80/", 0));
        assert_ne!(a, origin("https://example.com/", 0));
        assert_ne!(a, origin("http://example.com:8080/", 0));
        assert_ne!(a, origin("http://other.example.com/", 0));
        assert_ne!(a, origin("http://example.com/", 1));
    }

    #[test]
    fn origin_refuses_a_scheme_other_than_http_and_https() {
        let url = Url::parse("ftp://example.com/").unwrap();

        match HttpOrigin::new(&url, NetProfile::default()) {
            Err(HttpSendError::UrlUnsupportedScheme(scheme)) => assert_eq!(scheme, "ftp"),
            other => panic!("expected UrlUnsupportedScheme, got {other:?}"),
        }
    }

    #[test]
    fn endpoint_is_tcp_for_http_and_tls_offering_the_alpn_for_https() {
        let alpn = HttpLayer::default().alpn;
        assert_eq!(alpn, vec![String::from("http/1.1")]);

        let http = origin("http://example.com/", 0).endpoint(alpn.clone());
        let host = String::from("example.com");
        assert_eq!(http, NetEndpoint::Tcp { host, port: 80 });

        let https = origin("https://example.com/", 0).endpoint(alpn.clone());
        let host = String::from("example.com");
        assert_eq!(
            https,
            NetEndpoint::Tls {
                host,
                port: 443,
                alpn
            }
        );
    }

    #[test]
    fn after_error_resends_a_safe_request_lost_with_a_reused_connection() {
        for err in &lost() {
            for method in HTTP_SAFE_METHODS {
                let next = http_layer_after_error(err, true, false, method);
                assert_eq!(next, HttpLayerNext::Resend, "{method} {err:?}");
            }
        }
    }

    /// A write may have landed: lost with a reused connection, it fails
    /// with its network error. So does a method left out of the safe ones,
    /// a lowercase one included.
    #[test]
    fn after_error_fails_a_write_lost_with_a_reused_connection() {
        let methods = [
            "POST",
            "PUT",
            "DELETE",
            "PATCH",
            "PROPPATCH",
            "MKCOL",
            "MKCALENDAR",
            "COPY",
            "MOVE",
            "LOCK",
            "UNLOCK",
            "get",
            "propfind",
        ];

        for err in &lost() {
            for method in methods {
                let next = http_layer_after_error(err, true, false, method);
                assert_eq!(next, HttpLayerNext::Fail, "{method} {err:?}");
            }
        }
    }

    #[test]
    fn after_error_fails_once_a_byte_of_the_response_came() {
        for err in &lost() {
            let next = http_layer_after_error(err, true, true, "GET");
            assert_eq!(next, HttpLayerNext::Fail, "{err:?}");
        }
    }

    /// A new connection lost is never resent, a resent request's included:
    /// it went on a new connection, so a request goes twice at most.
    #[test]
    fn after_error_fails_on_a_new_connection() {
        for err in lost().iter().chain([&out_of_step()]) {
            let next = http_layer_after_error(err, false, false, "GET");
            assert_eq!(next, HttpLayerNext::Fail, "{err:?}");
        }
    }

    /// Nothing of the request went: any method goes again, a response byte
    /// or not.
    #[test]
    fn after_error_reopens_a_reused_connection_out_of_step_for_any_method() {
        for method in ["GET", "POST", "PUT", "DELETE"] {
            for seen in [false, true] {
                let next = http_layer_after_error(&out_of_step(), true, seen, method);
                assert_eq!(next, HttpLayerNext::Reopen, "{method} {seen}");
            }
        }
    }

    #[test]
    fn after_error_fails_on_what_is_no_loss() {
        let errs = [
            Http11SendError::Net(NetError::TimedOut),
            Http11SendError::Net(NetError::Interrupted),
            Http11SendError::InvalidContentLength(String::from("x")),
            Http11SendError::BodyTooLarge(1),
        ];

        for err in &errs {
            let next = http_layer_after_error(err, true, false, "GET");
            assert_eq!(next, HttpLayerNext::Fail, "{err:?}");
        }
    }

    /// A byte or the end of the stream waiting finds the connection closed,
    /// whatever the probe read; with the read off, nothing waiting finds it
    /// alive; with it on, only a timeout does, and an interruption fails.
    #[test]
    fn probe_verdict_finds_alive_only_what_is_silent() {
        let alive = [(false, None), (false, Some(Err(NetError::TimedOut)))];

        for (unread, read) in alive {
            assert!(matches!(http_layer_probe_verdict(unread, read), Ok(true)));
        }

        let closed = [
            (true, None),
            (true, Some(Err(NetError::TimedOut))),
            (false, Some(Ok(()))),
            (false, Some(Err(NetError::Eof))),
            (false, Some(Err(NetError::failed(Reset)))),
        ];

        for (unread, read) in closed {
            assert!(matches!(http_layer_probe_verdict(unread, read), Ok(false)));
        }

        let read = Some(Err(NetError::Interrupted));
        let verdict = http_layer_probe_verdict(false, read);
        assert!(matches!(verdict, Err(NetError::Interrupted)));
    }

    #[test]
    fn discard_leaves_an_interrupted_connection_stale_and_closes_the_others() {
        let interrupted = Http11SendError::Net(NetError::Interrupted);
        assert_eq!(http_layer_discard(&interrupted), HttpDiscard::LeaveStale);

        let others = lost().into_iter().chain([
            Http11SendError::Net(NetError::TimedOut),
            Http11SendError::BodyTooLarge(1),
            out_of_step(),
        ]);

        for err in others {
            assert_eq!(http_layer_discard(&err), HttpDiscard::CloseNow, "{err:?}");
        }
    }

    #[test]
    fn take_idle_lends_the_connection_of_its_origin_only() {
        let mut layer = HttpLayer {
            idle: vec![
                connection("https://example.com/", 0, 0),
                connection("http://example.com/", 1, 1),
                connection("http://example.com/", 0, 2),
            ],
            ..HttpLayer::default()
        };

        let taken = layer.take_idle(&origin("http://example.com/x", 0)).unwrap();
        assert_eq!(taken.handle, Handle(2));
        assert_eq!(layer.busy, [Handle(2)]);
        assert_eq!(layer.idle.len(), 2);

        assert!(layer.take_idle(&origin("http://example.com/", 0)).is_none());
        assert!(layer.take_idle(&origin("http://other.com/", 0)).is_none());
    }

    #[test]
    fn keep_keeps_one_connection_per_origin_while_the_server_allows_it() {
        let mut layer = HttpLayer {
            busy: vec![Handle(0), Handle(1), Handle(2)],
            ..HttpLayer::default()
        };

        let kept = layer.keep(connection("http://example.com/", 0, 0), true);
        assert_eq!(kept, None);
        assert_eq!(layer.idle.len(), 1);
        assert_eq!(layer.busy, [Handle(1), Handle(2)]);

        let second = layer.keep(connection("http://example.com/", 0, 1), true);
        assert_eq!(second, Some(Handle(1)));

        let refused = layer.keep(connection("http://other.com/", 0, 2), false);
        assert_eq!(refused, Some(Handle(2)));
        assert_eq!(layer.idle.len(), 1);
    }

    #[test]
    fn end_stream_cuts_a_body_not_read_whole_and_keeps_one_read_whole() {
        let mut layer = HttpLayer::default();

        let cut = layer.end_stream(body(0, 5, true));
        assert_eq!(cut, HttpStreamEnd::Cut(Handle(0)));

        let closed = layer.end_stream(body(1, 0, false));
        assert_eq!(closed, HttpStreamEnd::Close(Handle(1)));

        let kept = layer.end_stream(body(2, 0, true));
        assert_eq!(kept, HttpStreamEnd::Kept);
        assert_eq!(layer.idle.len(), 1);
    }

    #[test]
    fn leave_stale_takes_the_handle_back_to_close_it_later() {
        let mut layer = HttpLayer {
            busy: vec![Handle(0), Handle(1)],
            ..HttpLayer::default()
        };

        layer.leave_stale(Handle(0));
        assert_eq!(layer.busy, [Handle(1)]);
        assert_eq!(layer.stale, [Handle(0)]);
    }

    /// The handles still lent when a call comes belong to dropped
    /// exchanges: they are closed.
    #[test]
    fn retire_busy_leaves_the_handles_of_dropped_exchanges_to_close() {
        let mut layer = HttpLayer {
            busy: vec![Handle(0), Handle(1)],
            stale: vec![Handle(2)],
            ..HttpLayer::default()
        };

        layer.retire_busy();
        assert!(layer.busy.is_empty());
        assert_eq!(layer.stale, [Handle(2), Handle(0), Handle(1)]);
    }

    #[test]
    fn retire_leaves_every_idle_and_stream_connection_to_close() {
        let mut layer = HttpLayer {
            idle: vec![connection("http://example.com/", 0, 0)],
            streams: Vec::from([(HttpStream(0), body(1, 5, true))]),
            ..HttpLayer::default()
        };

        layer.retire();
        assert!(layer.idle.is_empty());
        assert!(layer.streams.is_empty());
        assert_eq!(layer.stale, [Handle(0), Handle(1)]);
    }
}
