//! # HTTP client
//!
//! The client traits [`HttpClient`] and [`HttpClientAsync`] (`client`, no
//! std): implement one `run` pumping a coroutine over [`Http`] on your
//! transport, inherit every command.
//!
//! [`HttpClientStd`] (`std`) implements them with an [`HttpLayer`] over
//! pimalaya-stream's `NetHost`. The crate picks no TLS provider: the
//! application enables one on pimalaya-stream (`rustls-ring`, `rustls-aws`
//! or `native-tls`), or an `https` request fails at its connection.
//!
//! [`HttpClientStd`]: crate::client::std::HttpClientStd
//! [`HttpLayer`]: crate::layer::HttpLayer

pub mod error;
#[cfg(feature = "std")]
#[cfg_attr(docsrs, doc(cfg(feature = "std")))]
pub mod std;

use core::future::Future;

use io_free::io::Io;

use crate::{
    client::error::HttpClientError,
    coroutine::{Http, HttpSendParams, http_send},
    rfc9110::{request::HttpRequest, response::HttpResponse},
};

/// The vocabulary token every client command runs with.
pub const IO: Io<Http> = Io::new();

/// Blocking HTTP request surface: implement [`run`] and inherit the
/// commands.
///
/// [`HttpClientStd`] implements it with an [`HttpLayer`] over
/// pimalaya-stream's `NetHost`; a caller whose transport is its own (a
/// platform HTTP stack, a JNI upcall bridge, an in-memory test double)
/// implements the same one method, answering [`HttpSend`], the streaming
/// requests and [`HttpRedirectDecide`], and gets the rest.
///
/// [`run`] takes any future, as io-free pumps them: a coroutine of
/// another vocabulary, or a future that is no coroutine at all, compiles
/// and panics at its first resume. The commands below run over [`Http`],
/// as the coroutines of the API crates can.
///
/// The host stamps the network profile: a coroutine asks its exchanges
/// with the default [`NetProfile`], and a host serving several backends
/// sets the profile of the one whose coroutine it runs on each request
/// before answering it ([`HttpYield::set_profile`]).
///
/// The coroutines read with no deadline of their own: [`run`] bounds each
/// read, as [`HttpClientStd`] does with its `read_timeout`, or a server
/// gone silent blocks the run for ever.
///
/// A host hands a 3xx response back unchanged and never follows it
/// itself: following would send the request, its `Authorization`
/// included, to an origin the coroutine never chose. A coroutine for
/// which a redirect belongs to the protocol (a well-known URI, a session
/// or metadata discovery) asks [`HttpRedirectDecide`] before following
/// one: the host answers it to decide, or leaves it to [`HttpLayer`],
/// which replies what the coroutine proposed. The commands below follow
/// nothing: a redirect comes back as its response ([`HttpRedirect`]).
///
/// A host may resend a safe request: [`HttpLayer`], which
/// [`HttpClientStd`] runs, sends a GET, a HEAD, an OPTIONS, a TRACE, a
/// PROPFIND or a REPORT once more on a new connection when a reused one
/// fails before any byte of the response. It never sends a write again: a
/// PUT, a PATCH, a POST or a DELETE lost that way is written once and
/// fails with the network error that lost it, which
/// [`HttpClientError::http_send_error`] finds. Its first attempt may have
/// landed, so read the resource again before sending it again.
///
/// The trait is not dyn-compatible, because [`run`] is generic.
///
/// [`run`]: Self::run
/// [`HttpSend`]: crate::coroutine::HttpSend
/// [`HttpRedirectDecide`]: crate::coroutine::HttpRedirectDecide
/// [`HttpYield::set_profile`]: crate::coroutine::HttpYield::set_profile
/// [`HttpRedirect`]: crate::rfc9110::send::HttpRedirect
/// [`HttpLayer`]: crate::layer::HttpLayer
/// [`HttpClientStd`]: crate::client::std::HttpClientStd
/// [`NetProfile`]: io_free::net::connect::NetProfile
pub trait HttpClient {
    /// Runs a coroutine over [`Http`] to completion, answering its
    /// requests against the transport.
    fn run<F, T, E>(&mut self, coroutine: F) -> Result<T, HttpClientError>
    where
        F: Future<Output = Result<T, E>>,
        HttpClientError: From<E>;

    /// Sends one request with the default profile and body bound, and
    /// receives its response.
    fn send(&mut self, request: HttpRequest) -> Result<HttpResponse, HttpClientError> {
        self.send_with(HttpSendParams::new(request))
    }

    /// Sends one request with the profile and body bound of `params`, and
    /// receives its response.
    fn send_with(&mut self, params: HttpSendParams) -> Result<HttpResponse, HttpClientError> {
        self.run(http_send(IO, params))
    }
}

/// Async HTTP request surface, the [`HttpClient`] twin for callers
/// whose transport is a future.
///
/// Everything [`HttpClient`] documents applies here, the profile stamped
/// by the host, the read deadline, the redirects and the resends included,
/// plus the `Send` bounds. They are load-bearing rather than defensive: a
/// plain `async fn` in a trait cannot promise that the future it returns is
/// `Send`, so anything built from the default bodies would fail to
/// compile under `tokio::spawn`, which is the first thing a
/// worker-spawning consumer reaches for. Declaring the return type
/// explicitly as `impl Future<..> + Send`, with `Send` as a supertrait so
/// `&mut Self` carries through, keeps the defaults spawnable.
///
/// [`HttpClient`] deliberately carries no such bound. A blocking call
/// returns a value, so there is no future whose auto-traits need
/// pinning down, and requiring `Send` there would exclude a perfectly
/// good client built on a thread-affine handle.
pub trait HttpClientAsync: Send {
    /// Runs a coroutine over [`Http`] to completion, answering its
    /// requests against the transport.
    fn run<F, T, E>(
        &mut self,
        coroutine: F,
    ) -> impl Future<Output = Result<T, HttpClientError>> + Send
    where
        F: Future<Output = Result<T, E>> + Send,
        T: Send,
        E: Send,
        HttpClientError: From<E>;

    /// Sends one request with the default profile and body bound, and
    /// receives its response.
    fn send(
        &mut self,
        request: HttpRequest,
    ) -> impl Future<Output = Result<HttpResponse, HttpClientError>> + Send {
        self.send_with(HttpSendParams::new(request))
    }

    /// Sends one request with the profile and body bound of `params`, and
    /// receives its response.
    fn send_with(
        &mut self,
        params: HttpSendParams,
    ) -> impl Future<Output = Result<HttpResponse, HttpClientError>> + Send {
        self.run(http_send(IO, params))
    }
}
