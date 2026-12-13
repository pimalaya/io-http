#![no_std]
#![deny(missing_docs)]
#![cfg_attr(docsrs, feature(doc_cfg))]

//! # io-http
//!
//! I/O-free HTTP client coroutines, on [io-free](io_free) and the
//! network requests of [io-net](io_net). Every exchange is a plain
//! `async fn` asking requests of its host (connect, read, write, close)
//! instead of performing I/O itself: the host owns the sockets and
//! answers the requests, whatever the runtime (blocking, async, in-memory
//! tests). The `client` feature gates the coroutines, the layer and the
//! commands an application runs on its io-free catalogue; the crate
//! builds no host of its own.
//!
//! Below `client`, two features stand alone: `url` gates what holds a
//! parsed URL (requests, their serialisers, URL building), and `connect`
//! gates the response head reader and the `CONNECT` tunnel handshake,
//! which need neither, so that a host opening tunnels pulls no URL parser.
//! `client` implies both.
//!
//! ## Layout: one folder per RFC
//!
//! io-http covers HTTP in general; today HTTP/1.0 and HTTP/1.1 are
//! implemented. The source tree mirrors how the HTTP specification
//! itself is split, one module per RFC, so the RFC number is the
//! version discriminator: a future version (HTTP/2, HTTP/3) would slot
//! in as its own RFC modules alongside the existing ones.
//! [`rfc9110`] holds the version-agnostic semantics shared by every
//! wire format: the request and response types, status codes, header
//! name constants, authentication challenge parsing, and the options and
//! output common to both exchanges. [`rfc1945`] implements the HTTP/1.0
//! wire protocol and [`rfc9112`] the HTTP/1.1 one: each ships its
//! request serialiser and exchange, and HTTP/1.1 adds the response-head
//! reader, the `CONNECT` tunnel handshake through a proxy, plus two
//! chunked transfer-coding decoders (whole-body and streaming).
//!
//! Around the wire protocols, [`rfc6750`] and [`rfc7617`] provide the
//! bearer and basic authorization header helpers, with secrets
//! redacted from debug output; [`rfc8615`] probes a well-known URI and
//! tells where it was redirected; [`rfc3986`] builds a URL from path
//! segments, each encoded on its own and dot segments refused, and
//! behind the `serde` feature flattens a parameter struct into the
//! pairs of a query, failing on a value it cannot flatten.
//!
//! ## Two levels of requests
//!
//! The exchanges of [`rfc1945`] and [`rfc9112`] ask io-net's network
//! requests on a stream the caller opened, and frame the response in the
//! host's read buffer: the body moves out as it is read, and the bytes
//! past the response stay there.
//!
//! The API crates built on io-http (JMAP, WebDAV, Graph and the others)
//! ask one level higher: [`coroutine`] defines [`HttpSend`], a request
//! and the network profile it connects with going up, an owned response
//! coming back, and the requests streaming a body piece by piece. An
//! application answers them with the [`layer`], which keeps one
//! connection per origin over the network requests, or with an HTTP
//! stack of its own. A redirect is a response like any other: neither
//! the layer nor the exchanges follow it, and a coroutine for which a
//! redirect belongs to the protocol (the well-known probe of [`rfc8615`]
//! among them) asks its host first, with [`HttpRedirectDecide`].
//!
//! [`sse`] parses W3C Server-Sent Events frames (a WHATWG HTML Living
//! Standard, not an RFC, hence its own name), fed with the pieces of a
//! streamed body.
//!
//! ## Commands
//!
//! The [`client`] module extends io-free's `Run` and `RunAsync` with
//! io-http's commands (`HttpRun`, `HttpRunAsync`): an application lends
//! an [`HttpLayer`] to each command run on its `app!` catalogue, its
//! connections kept for the next, and reads event streams the same way.
//!
//! ## Conventions
//!
//! The crate is no_std with alloc, whatever the features. Public items
//! carry the version-agnostic `Http` prefix when
//! they belong to the shared semantics, and the version-scoped
//! `Http10` / `Http11` prefix when they are tied to a wire format; the
//! `Sse` family keeps its own deliberate namespace. Logging follows
//! the library rules: state changes at debug level, in-process steps
//! and data dumps at trace level.
//!
//! [`HttpSend`]: coroutine::HttpSend
//! [`HttpRedirectDecide`]: coroutine::HttpRedirectDecide
//! [`HttpLayer`]: layer::HttpLayer

extern crate alloc;

#[cfg(feature = "client")]
#[cfg_attr(docsrs, doc(cfg(feature = "client")))]
pub mod client;
#[cfg(feature = "client")]
#[cfg_attr(docsrs, doc(cfg(feature = "client")))]
pub mod coroutine;
#[cfg(feature = "client")]
#[cfg_attr(docsrs, doc(cfg(feature = "client")))]
pub mod layer;
pub mod rfc1945;
pub mod rfc3986;
pub mod rfc6750;
pub mod rfc7617;
#[cfg(feature = "client")]
#[cfg_attr(docsrs, doc(cfg(feature = "client")))]
pub mod rfc8615;
pub mod rfc9110;
pub mod rfc9112;
#[cfg(feature = "client")]
#[cfg_attr(docsrs, doc(cfg(feature = "client")))]
pub mod sse;
