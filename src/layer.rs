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
//! layer, which closes it at the next call. The endpoint comes from the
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
//! vocab! {
//!     App, AppYield, AppOutput {
//!         Net(group io_free::net_group),
//!     }
//! }
//!
//! let mut layer = HttpLayer::default();
//! let inner = pin!(some_api_coroutine(Io::<Http>::new(), ...));
//! let coroutine = pin!(http_layer(Io::<App>::new(), inner, &mut layer));
//! let mut pump = Pump::<App, _, _>::new(coroutine, &mut buffers);
//!
//! let output = loop {
//!     match pump.resume() {
//!         PumpState::Yielded { request: AppYield::Net(ask), answer } => {
//!             host.answer(ask, answer)
//!         }
//!         PumpState::Complete(output) => break output,
//!     }
//! };
//! ```
//!
//! tests/layer.rs runs this shape against a loopback server. An
//! application holding requests of its own beside the HTTP ones writes
//! the loop itself, answering each HTTP request with
//! [`HttpLayer::answer`] and passing the others down.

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
    net::{Handle, NetEndpoint, NetError, NetIo, NetProfile},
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

/// Where a connection for `url` goes: TCP for `http`, TLS offering `alpn`
/// for `https`.
#[cfg(feature = "std")]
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

#[cfg(test)]
mod tests {
    use core::pin::pin;

    use io_free::net::{Net, NetOutput, NetYield};

    use crate::{
        coroutine::{
            HttpRedirectDecideParams, HttpRedirectDecision, http_redirect_decide,
            http_redirect_follow, http_send, http_send_error, http_stream_close, http_stream_open,
            http_stream_read,
        },
        layer::*,
        rfc9110::status::HttpStatusCode,
        script::{HANDLE, Run, Step, script},
    };

    const HTTP: Io<Http> = Io::new();
    const NET: Io<Net> = Io::new();
    const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";

    fn params(url: &str) -> HttpSendParams {
        HttpSendParams::new(HttpRequest::get(Url::parse(url).unwrap()))
    }

    fn tcp(host: &str) -> Step<'static> {
        let host = host.into();
        Step::Connect(NetEndpoint::Tcp { host, port: 80 })
    }

    fn alive() -> Step<'static> {
        Step::TimedOut(Some(Duration::ZERO))
    }

    type Sent = Result<HttpResponse, HttpSendError>;

    /// Sends a GET to each URL in turn through one layer.
    fn send_all(urls: &[&str], steps: &[Step<'_>]) -> Vec<Sent> {
        let inner = pin!(async {
            let mut sent = Vec::new();

            for url in urls {
                sent.push(http_send(HTTP, params(url)).await);
            }

            sent
        });

        let mut layer = HttpLayer::default();
        script(http_layer(NET, inner, &mut layer), steps).output
    }

    fn body(sent: &Sent) -> &[u8] {
        &sent.as_ref().unwrap().body
    }

    #[test]
    fn send_reuses_the_connection_of_its_origin() {
        let request = b"GET /a HTTP/1.1\r\nhost: example.com\r\ncontent-length: 0\r\n\r\n";
        let steps = [
            tcp("example.com"),
            Step::Write(request),
            Step::Read(OK),
            alive(),
            Step::AnyWrite,
            Step::Read(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nyes"),
        ];

        let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
        assert_eq!(body(&sent[0]), b"ok");
        assert_eq!(body(&sent[1]), b"yes");
    }

    #[test]
    fn send_reopens_a_connection_the_server_closed() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
            Step::Read(b""),
            Step::Close(HANDLE),
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
        ];

        let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
        assert_eq!(body(&sent[1]), b"ok");
    }

    #[test]
    fn send_reopens_a_connection_the_server_refused_to_keep() {
        let close = b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 2\r\n\r\nok";
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(close),
            Step::Close(HANDLE),
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
        ];

        let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
        assert_eq!(body(&sent[0]), b"ok");
        assert_eq!(body(&sent[1]), b"ok");
    }

    /// Bytes past a response never answer the next exchange: the
    /// connection holding them is closed, not reused.
    #[test]
    fn send_never_reads_bytes_left_past_a_response() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nokHTTP/1.1 500 Late\r\n\r\n"),
            Step::Close(HANDLE),
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nyes"),
        ];

        let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
        assert_eq!(body(&sent[1]), b"yes");
    }

    #[test]
    fn send_keeps_one_connection_per_origin_and_profile() {
        let tls = Step::Connect(NetEndpoint::Tls {
            host: "example.com".into(),
            port: 443,
            alpn: vec!["http/1.1".into()],
        });

        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
            tls,
            Step::AnyWrite,
            Step::Read(OK),
            Step::Connect(NetEndpoint::Tcp {
                host: "::1".into(),
                port: 8080,
            }),
            Step::AnyWrite,
            Step::Read(OK),
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
        ];

        let inner = pin!(async {
            let mut other = params("http://example.com/");
            other.profile = NetProfile(1);

            let sent = [
                http_send(HTTP, params("http://example.com/")).await,
                http_send(HTTP, params("https://example.com/")).await,
                http_send(HTTP, params("http://[::1]:8080/")).await,
                http_send(HTTP, other).await,
            ];

            sent.iter().all(|sent| sent.is_ok())
        });

        let mut layer = HttpLayer::default();
        assert!(script(http_layer(NET, inner, &mut layer), &steps).output);
    }

    #[test]
    fn redirect_comes_back_as_its_response() {
        let found =
            b"HTTP/1.1 302 Found\r\nLocation: http://other.example/\r\nContent-Length: 0\r\n\r\n";
        let steps = [tcp("example.com"), Step::AnyWrite, Step::Read(found)];

        let sent = send_all(&["http://example.com/"], &steps);
        assert_eq!(*sent[0].as_ref().unwrap().status, 302);
    }

    #[test]
    fn invalid_request_opens_no_connection() {
        let inner = pin!(async {
            let mut params = params("http://example.com/");
            params.request = params.request.header("X-A", "1\r\nX-Injected: 2");
            http_send(HTTP, params).await
        });

        let mut layer = HttpLayer::default();
        let sent = script(http_layer(NET, inner, &mut layer), &[]).output;

        assert!(
            matches!(
                sent,
                Err(HttpSendError::Send(Http11SendError::InvalidRequest(_)))
            ),
            "{sent:?}"
        );
    }

    #[test]
    fn url_scheme_is_checked_before_connecting() {
        let sent = send_all(&["ftp://example.com/", "unix:/run/socket"], &[]);
        assert!(matches!(&sent[0], Err(HttpSendError::UrlUnsupportedScheme(s)) if s == "ftp"));
        assert!(matches!(
            &sent[1],
            Err(HttpSendError::UrlUnsupportedScheme(_))
        ));
    }

    #[test]
    fn failed_exchange_closes_its_connection() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(b"NOT HTTP AT ALL\r\n\r\n"),
            Step::Close(HANDLE),
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
        ];

        let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
        assert!(matches!(sent[0], Err(HttpSendError::Send(_))), "{sent:?}");
        assert_eq!(body(&sent[1]), b"ok");
    }

    /// An interrupted exchange asks nothing more: its connection is
    /// closed at the next one.
    #[test]
    fn interrupted_exchange_closes_its_connection_at_the_next() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Fail(NetError::Interrupted),
            Step::Close(HANDLE),
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
        ];

        let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
        assert!(matches!(
            sent[0],
            Err(HttpSendError::Net(NetError::Interrupted))
        ));
        assert_eq!(body(&sent[1]), b"ok");
    }

    #[test]
    fn stream_reads_the_body_in_pieces_then_keeps_the_connection() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhel"),
            Step::Read(b"lo\r\n6\r\n world\r\n0\r\n\r\n"),
            alive(),
            Step::AnyWrite,
            Step::Read(OK),
        ];

        let inner = pin!(async {
            let head = http_stream_open(HTTP, params("http://example.com/")).await?;
            let mut pieces = Vec::new();

            while let Some(piece) = http_stream_read(HTTP, head.stream).await? {
                pieces.push(piece);
            }

            let unknown = http_stream_read(HTTP, head.stream).await;
            let sent = http_send(HTTP, params("http://example.com/")).await?;
            Ok::<_, HttpSendError>((head.response, pieces, unknown, sent))
        });

        let mut layer = HttpLayer::default();
        let run = script(http_layer(NET, inner, &mut layer), &steps);
        let (head, pieces, unknown, sent) = run.output.unwrap();

        assert_eq!(*head.status, 200);
        assert!(head.body.is_empty());
        assert_eq!(pieces, [&b"hel"[..], b"lo", b" world"]);
        assert!(matches!(unknown, Err(HttpSendError::UnknownStream(_))));
        assert_eq!(sent.body, b"ok");
    }

    #[test]
    fn stream_closed_early_closes_its_connection() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n01234"),
            Step::Close(HANDLE),
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
        ];

        let inner = pin!(async {
            let head = http_stream_open(HTTP, params("http://example.com/")).await?;
            let piece = http_stream_read(HTTP, head.stream).await?;
            http_stream_close(HTTP, head.stream).await?;
            let sent = http_send(HTTP, params("http://example.com/")).await?;
            Ok::<_, HttpSendError>((piece, sent))
        });

        let mut layer = HttpLayer::default();
        let (piece, sent) = script(http_layer(NET, inner, &mut layer), &steps)
            .output
            .unwrap();

        assert_eq!(piece.as_deref(), Some(&b"01234"[..]));
        assert_eq!(sent.body, b"ok");
    }

    #[derive(Debug)]
    struct Reset;

    impl core::fmt::Display for Reset {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.write_str("connection reset by peer")
        }
    }

    impl core::error::Error for Reset {}

    fn reset() -> NetError {
        NetError::Failed(alloc::sync::Arc::new(Reset))
    }

    fn post(url: &str) -> HttpSendParams {
        let request = HttpRequest {
            method: "POST".into(),
            ..HttpRequest::get(Url::parse(url).unwrap())
        };

        HttpSendParams::new(request)
    }

    /// A request of `method` to `url`, carrying a small XML body.
    fn webdav(method: &str, url: &str) -> HttpSendParams {
        let request = HttpRequest {
            method: method.into(),
            ..HttpRequest::get(Url::parse(url).unwrap())
        };

        HttpSendParams::new(request.body(b"<x/>".to_vec()))
    }

    /// Sends `method` twice to one origin, the server closing the
    /// connection as the second goes; gives the second response.
    fn send_twice_lost(method: &str, retry: &[Step<'_>]) -> Sent {
        let lost = [Step::AnyWrite, Step::Read(b"")];
        send_twice_lost_by(method, &lost, retry).output
    }

    /// Sends `method` twice to one origin, the connection reused by the
    /// second lost as `lost` tells (its write and first read); gives the
    /// second response and what was written.
    fn send_twice_lost_by(method: &str, lost: &[Step<'_>], retry: &[Step<'_>]) -> Run<Sent> {
        let mut steps = alloc::vec![tcp("example.com"), Step::AnyWrite, Step::Read(OK), alive()];
        steps.extend_from_slice(lost);
        steps.push(Step::Close(HANDLE));
        steps.extend_from_slice(retry);

        let inner = pin!(async {
            http_send(HTTP, webdav(method, "http://example.com/dav/")).await?;
            http_send(HTTP, webdav(method, "http://example.com/dav/")).await
        });

        let mut layer = HttpLayer::default();
        script(http_layer(NET, inner, &mut layer), &steps)
    }

    /// The probe costs no timer tick: it reads only what already came.
    #[test]
    fn reuse_probe_asks_a_zero_timeout() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
            Step::TimedOut(Some(Duration::ZERO)),
            Step::AnyWrite,
            Step::Read(OK),
        ];

        let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
        assert_eq!(body(&sent[1]), b"ok");
    }

    /// Runs a GET through `layer` until its first read, then drops the
    /// whole run, as a `select!` or a timeout dropping its future would.
    fn send_dropped_at_its_read(layer: &mut HttpLayer) {
        let inner = pin!(http_send(HTTP, params("http://example.com/")));
        let coroutine = pin!(http_layer(NET, inner, layer));
        let mut buffers = io_free::buffer::ReadBuffers::new(64, 1024);
        let mut pump = Pump::<Net, _, _>::new(coroutine, &mut buffers);

        loop {
            match pump.resume() {
                PumpState::Yielded { request, answer } => match request {
                    NetYield::Connect(_) => answer.reply(NetOutput::Connect(Ok(HANDLE))),
                    NetYield::Write(_) => answer.reply(NetOutput::Write(Ok(()))),
                    NetYield::Read(_) => break,
                    _ => panic!("unexpected request"),
                },
                PumpState::Complete(_) => panic!("the send completed"),
            }
        }
    }

    /// A send dropped mid-exchange leaves its connection to the layer,
    /// which closes it at the next call.
    #[test]
    fn dropped_send_closes_its_connection_at_the_next() {
        let mut layer = HttpLayer::default();
        send_dropped_at_its_read(&mut layer);

        let steps = [
            Step::Close(HANDLE),
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
        ];

        let inner = pin!(http_send(HTTP, params("http://example.com/")));
        let sent = script(http_layer(NET, inner, &mut layer), &steps).output;
        assert_eq!(body(&sent), b"ok");
    }

    #[test]
    fn dropped_send_closes_its_connection_at_close() {
        let mut layer = HttpLayer::default();
        send_dropped_at_its_read(&mut layer);

        let closed = script(layer.close(NET), &[Step::Close(HANDLE)]).output;
        assert!(closed.is_ok(), "{closed:?}");
    }

    /// The server closed a kept-alive connection as the next request went
    /// (the keep-alive race): a GET is sent again on a new connection.
    #[test]
    fn reused_connection_lost_before_the_response_is_retried() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
            alive(),
            Step::AnyWrite,
            Step::Read(b""),
            Step::Close(HANDLE),
            tcp("example.com"),
            Step::Write(b"GET /b HTTP/1.1\r\nhost: example.com\r\ncontent-length: 0\r\n\r\n"),
            Step::Read(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nyes"),
        ];

        let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
        assert_eq!(body(&sent[1]), b"yes");
    }

    #[test]
    fn reused_connection_reset_before_the_response_is_retried() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
            alive(),
            Step::AnyWrite,
            Step::Fail(reset()),
            Step::Close(HANDLE),
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
        ];

        let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
        assert_eq!(body(&sent[1]), b"ok");
    }

    #[test]
    fn reused_connection_failing_the_write_is_retried() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
            alive(),
            Step::Fail(reset()),
            Step::Close(HANDLE),
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
        ];

        let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
        assert_eq!(body(&sent[1]), b"ok");
    }

    #[test]
    fn stream_on_a_lost_reused_connection_is_retried() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
            alive(),
            Step::AnyWrite,
            Step::Read(b""),
            Step::Close(HANDLE),
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n"),
        ];

        let inner = pin!(async {
            http_send(HTTP, params("http://example.com/")).await?;
            http_stream_open(HTTP, params("http://example.com/")).await
        });

        let mut layer = HttpLayer::default();
        let head = script(http_layer(NET, inner, &mut layer), &steps).output;
        assert_eq!(*head.unwrap().response.status, 200);
    }

    /// A POST may have reached the server: it is never sent twice.
    #[test]
    fn post_on_a_lost_reused_connection_is_not_retried() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
            alive(),
            Step::AnyWrite,
            Step::Read(b""),
            Step::Close(HANDLE),
        ];

        let inner = pin!(async {
            http_send(HTTP, post("http://example.com/")).await?;
            http_send(HTTP, post("http://example.com/")).await
        });

        let mut layer = HttpLayer::default();
        let sent = script(http_layer(NET, inner, &mut layer), &steps).output;
        assert!(
            matches!(sent, Err(HttpSendError::Send(Http11SendError::Eof))),
            "{sent:?}"
        );
    }

    /// A WebDAV discovery or listing lost in the keep-alive race goes
    /// again, its body with it.
    #[test]
    fn propfind_on_a_lost_reused_connection_is_retried() {
        let retry = [
            tcp("example.com"),
            Step::Write(
                b"PROPFIND /dav/ HTTP/1.1\r\nhost: example.com\r\ncontent-length: 4\r\n\r\n<x/>",
            ),
            Step::Read(OK),
        ];

        let sent = send_twice_lost("PROPFIND", &retry);
        assert_eq!(body(&sent), b"ok");
    }

    /// The safe WebDAV methods go again.
    #[test]
    fn webdav_safe_methods_on_a_lost_reused_connection_are_retried() {
        for method in ["PROPFIND", "REPORT"] {
            let retry = [tcp("example.com"), Step::AnyWrite, Step::Read(OK)];
            let sent = send_twice_lost(method, &retry);
            assert_eq!(body(&sent), b"ok", "{method}");
        }
    }

    /// Every safe method goes again, the methods of RFC 9110 and the
    /// WebDAV ones. The responses carry no body, a response to a HEAD
    /// having none whatever its head says.
    #[test]
    fn every_safe_method_on_a_lost_reused_connection_is_retried() {
        let no_content = b"HTTP/1.1 204 No Content\r\n\r\n";

        for method in ["GET", "HEAD", "OPTIONS", "TRACE", "PROPFIND", "REPORT"] {
            let steps = [
                tcp("example.com"),
                Step::AnyWrite,
                Step::Read(no_content),
                alive(),
                Step::AnyWrite,
                Step::Read(b""),
                Step::Close(HANDLE),
                tcp("example.com"),
                Step::AnyWrite,
                Step::Read(no_content),
            ];

            let inner = pin!(async {
                http_send(HTTP, webdav(method, "http://example.com/dav/")).await?;
                http_send(HTTP, webdav(method, "http://example.com/dav/")).await
            });

            let mut layer = HttpLayer::default();
            let sent = script(http_layer(NET, inner, &mut layer), &steps).output;
            assert!(
                matches!(&sent, Ok(response) if *response.status == 204),
                "{method}: {sent:?}"
            );
        }
    }

    /// A PUT or a DELETE whose first attempt may have landed is never
    /// sent again: it fails with the error that lost it, which
    /// `http_send_error` finds, its request written once.
    #[test]
    fn put_and_delete_on_a_lost_reused_connection_fail_with_the_network_error() {
        let eof = Step::Read(b"");
        let reset = Step::Fail(reset());

        let losses = [
            (
                "end of the stream",
                alloc::vec![Step::AnyWrite, eof],
                true,
                2,
            ),
            (
                "reset at the read",
                alloc::vec![Step::AnyWrite, reset.clone()],
                false,
                2,
            ),
            ("reset at the write", alloc::vec![reset], false, 1),
        ];

        for method in ["PUT", "DELETE"] {
            let line = alloc::format!("{method} /dav/ HTTP/1.1\r\n");
            let line = line.as_bytes();

            for (loss, lost, eof, written) in &losses {
                let run = send_twice_lost_by(method, lost, &[]);
                let err = run.output.as_ref().unwrap_err();

                let found = match err {
                    HttpSendError::Send(Http11SendError::Eof) => *eof,
                    HttpSendError::Net(NetError::Failed(_)) => !eof,
                    _ => false,
                };
                assert!(found, "{method}, {loss}: {err:?}");
                assert!(http_send_error(err).is_some(), "{method}, {loss}");

                let writes = run.written.windows(line.len()).filter(|w| *w == line);
                assert_eq!(writes.count(), *written, "{method}, {loss}");
            }
        }
    }

    /// The WebDAV writes, idempotent or not, are writes; LOCK and PATCH
    /// are not idempotent; methods are case-sensitive. None is sent twice.
    #[test]
    fn methods_left_out_on_a_lost_reused_connection_are_not_retried() {
        let left_out = [
            "PROPPATCH",
            "MKCOL",
            "COPY",
            "MOVE",
            "LOCK",
            "UNLOCK",
            "MKCALENDAR",
            "PATCH",
            "propfind",
        ];

        for method in left_out {
            let sent = send_twice_lost(method, &[]);
            assert!(
                matches!(sent, Err(HttpSendError::Send(Http11SendError::Eof))),
                "{method}: {sent:?}"
            );
        }
    }

    /// Once a byte of the response came, the server took the request: it
    /// is never sent again.
    #[test]
    fn reused_connection_lost_after_the_first_response_byte_is_not_retried() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
            alive(),
            Step::AnyWrite,
            Step::Read(b"HTTP/1.1 2"),
            Step::Read(b""),
            Step::Close(HANDLE),
        ];

        let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
        assert!(
            matches!(sent[1], Err(HttpSendError::Send(Http11SendError::Eof))),
            "{sent:?}"
        );
    }

    #[test]
    fn fresh_connection_lost_is_not_retried() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(b""),
            Step::Close(HANDLE),
        ];

        let sent = send_all(&["http://example.com/a"], &steps);
        assert!(
            matches!(sent[0], Err(HttpSendError::Send(Http11SendError::Eof))),
            "{sent:?}"
        );
    }

    /// A retry lost too fails: a request goes twice at most.
    #[test]
    fn retry_lost_too_is_not_retried_again() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
            alive(),
            Step::AnyWrite,
            Step::Read(b""),
            Step::Close(HANDLE),
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(b""),
            Step::Close(Handle(1)),
        ];

        let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
        assert!(
            matches!(sent[1], Err(HttpSendError::Send(Http11SendError::Eof))),
            "{sent:?}"
        );
    }

    /// Without the probe, a connection the server closed is found by the
    /// request sent on it, sent again on a new connection.
    #[test]
    fn without_the_probe_a_closed_connection_is_found_by_its_request() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
            Step::AnyWrite,
            Step::Read(b""),
            Step::Close(HANDLE),
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
            Step::AnyWrite,
            Step::Read(OK),
        ];

        let inner = pin!(async {
            let mut sent = Vec::new();

            for _ in 0..3 {
                sent.push(http_send(HTTP, params("http://example.com/")).await);
            }

            sent
        });

        let mut layer = HttpLayer {
            probe: false,
            ..HttpLayer::default()
        };

        let sent = script(http_layer(NET, inner, &mut layer), &steps).output;
        assert!(sent.iter().all(|sent| body(sent) == b"ok"), "{sent:?}");
    }

    /// A connection refused fails before any byte of the request went,
    /// told apart from a connection lost mid-exchange.
    #[test]
    fn refused_connection_fails_with_connect() {
        let sent = send_all(&["http://example.com/"], &[Step::Fail(reset())]);
        assert!(
            matches!(sent[0], Err(HttpSendError::Connect(NetError::Failed(_)))),
            "{sent:?}"
        );
    }

    #[test]
    fn reconnect_after_the_probe_fails_with_connect() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
            Step::Read(b""),
            Step::Close(HANDLE),
            Step::Fail(reset()),
        ];

        let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
        assert!(
            matches!(sent[1], Err(HttpSendError::Connect(_))),
            "{sent:?}"
        );
    }

    #[test]
    fn retry_failing_to_connect_fails_with_connect() {
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(OK),
            alive(),
            Step::AnyWrite,
            Step::Read(b""),
            Step::Close(HANDLE),
            Step::Fail(reset()),
        ];

        let sent = send_all(&["http://example.com/a", "http://example.com/b"], &steps);
        assert!(
            matches!(sent[1], Err(HttpSendError::Connect(_))),
            "{sent:?}"
        );
    }

    /// A request the layer refuses before opening anything reads as
    /// refused; a connect failing, a connection lost mid-exchange and a
    /// response that cannot be read do not.
    #[test]
    fn a_refusal_is_told_from_a_failure_of_the_exchange() {
        let inner = pin!(async {
            let mut injected = params("http://example.com/");
            injected.request = injected.request.header("X-A", "1\r\nX-Injected: 2");

            [
                http_send(HTTP, params("ftp://example.com/")).await,
                http_send(HTTP, injected).await,
                http_send(HTTP, params("http://example.com/a")).await,
                http_send(HTTP, params("http://example.com/b")).await,
                http_send(HTTP, params("http://example.com/c")).await,
            ]
        });

        let steps = [
            Step::Fail(reset()),
            tcp("example.com"),
            Step::AnyWrite,
            Step::Fail(reset()),
            Step::Close(HANDLE),
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(b"NOT HTTP AT ALL\r\n\r\n"),
            Step::Close(Handle(1)),
        ];

        let mut layer = HttpLayer::default();
        let sent = script(http_layer(NET, inner, &mut layer), &steps).output;
        let refused: Vec<_> = sent
            .iter()
            .map(|sent| sent.as_ref().unwrap_err().is_refused())
            .collect();

        assert_eq!(refused, [true, true, false, false, false], "{sent:?}");
        assert!(matches!(sent[2], Err(HttpSendError::Connect(_))));
        assert!(matches!(sent[3], Err(HttpSendError::Net(_))));
        assert!(matches!(sent[4], Err(HttpSendError::Send(_))));
    }

    /// A redirect to decide gets what its coroutine proposed, no network
    /// request asked.
    #[test]
    fn redirect_decide_answered_with_the_proposal() {
        let decisions = [
            HttpRedirectDecision::Stop,
            HttpRedirectDecision::FollowWithoutAuth,
            HttpRedirectDecision::FollowWithAuth,
        ];

        let inner = pin!(async {
            let mut decided = Vec::new();

            for proposed in decisions {
                let params = HttpRedirectDecideParams {
                    status: HttpStatusCode(302),
                    method: "GET".into(),
                    from: Url::parse("http://example.com/").unwrap(),
                    to: Url::parse("http://other.example/").unwrap(),
                    same_origin: false,
                    proposed,
                };

                decided.push(http_redirect_decide(HTTP, params).await);
            }

            decided
        });

        let mut layer = HttpLayer::default();
        let decided = script(http_layer(NET, inner, &mut layer), &[]).output;
        assert_eq!(decided, decisions);
    }

    /// A coroutine proposing to follow a redirect, its host leaving the
    /// decision to the layer, follows it with its credentials on the
    /// connection of its origin.
    #[test]
    fn redirect_followed_as_proposed_through_the_layer() {
        let moved = b"HTTP/1.1 301 Moved Permanently\r\nLocation: /b\r\nContent-Length: 0\r\n\r\n";
        let steps = [
            tcp("example.com"),
            Step::AnyWrite,
            Step::Read(moved),
            alive(),
            Step::AnyWrite,
            Step::Read(OK),
        ];

        let inner = pin!(async {
            let mut sent = params("http://example.com/a");
            sent.request = sent.request.header("Authorization", "Bearer s3cr3t");

            let response = http_send(HTTP, sent.clone()).await.unwrap();
            let follow = |_: &_| HttpRedirectDecision::FollowWithAuth;
            let next = http_redirect_follow(HTTP, &sent, &response, follow).await;
            http_send(HTTP, next.expect("the layer replied the proposal")).await
        });

        let mut layer = HttpLayer::default();
        let run = script(http_layer(NET, inner, &mut layer), &steps);
        let written = String::from_utf8(run.written).unwrap();

        assert_eq!(body(&run.output), b"ok");
        let (_, next) = written.split_once("GET /b ").unwrap();
        assert!(next.contains("Authorization: Bearer s3cr3t"), "{next}");
    }
}
