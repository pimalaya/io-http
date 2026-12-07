---
cairn: spec
capability: std-client
status: current
---

# Client surfaces

How a caller sends requests: the `HttpClient` and `HttpClientAsync` traits an application implements on its own host (`client` feature, no std), and `HttpClientStd` on pimalaya-stream's `NetHost` for a caller wanting a ready client (`std` feature).

### Requirement: The trait pair runs coroutines over Http

`HttpClient` and `HttpClientAsync` SHALL each require one `run` method, running a coroutine over the `Http` vocabulary, and SHALL give every command as a default method over it: `send` and `send_with`. `send` SHALL give the response, a redirect included, never refusing it. The async twin SHALL return `Send` futures, so that a command moves onto a spawned task. The pair, `HttpClientError` and `IO` SHALL build under the `client` feature, without std. Their docs SHALL say that the host stamps the profile, that the coroutines read with no deadline of their own, that a host hands a 3xx back unchanged, answering `HttpRedirectDecide` to decide one, and that a host resends only a safe request, a write lost with a reused connection failing with its network error, sent once.

#### Scenario: A tokio client
- GIVEN a client implementing `HttpClientAsync::run` with the layer over tokio sockets
- WHEN `send` is spawned on a tokio task
- THEN it compiles and completes, a redirect coming back as its response

### Requirement: The std client answers with the layer over NetHost

`HttpClientStd` SHALL answer the requests of `Http` with an `HttpLayer` over a `NetHost`, its connections opened per origin and its read buffers kept between requests, and SHALL pick no TLS provider: the application enables one on pimalaya-stream.

### Requirement: The std client has a read deadline

A read of `HttpClientStd` asking no deadline SHALL wait `read_timeout`, `HTTP_READ_TIMEOUT` (60 s) by default, `None` waiting for ever: each request SHALL set it as the read timeout of the client's `NetHost` (`NetHost::set_read_timeout`), and as its connect and write timeouts, so it bounds as well the connect (through a proxy or not), the TLS handshake and each socket write, a timeout passing failing with `TimedOut`: `HttpSendError::Connect` before any byte of the request, `HttpSendError::Net` after. Only the name resolution waits for ever.

#### Scenario: A silent server
- GIVEN a server accepting the connection and never answering
- WHEN the std client sends a request
- THEN the request fails with `TimedOut` after the read timeout

#### Scenario: A TLS server that never answers the ClientHello
- GIVEN a server accepting the connection and sending nothing, and a read timeout of 100 ms set after the client was built
- WHEN the std client sends an HTTPS request
- THEN the request fails with `Connect(TimedOut)` within 2 s

#### Scenario: A server that stops reading
- GIVEN a server accepting the connection and reading nothing, and a read timeout of 100 ms
- WHEN the std client sends a 64 MiB request body
- THEN the request fails with `Net(TimedOut)` within 2 s

### Requirement: Server-sent events over the std client

`HttpClientStd::send_streaming` SHALL open a stream for its request, unbounded, and SHALL fail with `StreamingNotChunked` when the response's `Transfer-Encoding` is not `chunked` alone: the layer streams a body with another coding (`gzip, chunked`) still coded, which the event parser cannot read. `SseStream::next_frame` SHALL parse the pieces of the body into events, and SHALL give `None`, then always, once the body ended or the connection closed, or after an error.

#### Scenario: An event split across two chunks
- GIVEN an event whose data line spans two chunks
- WHEN the stream is read
- THEN it gives the whole event

#### Scenario: A compressed event stream
- GIVEN a response with `Transfer-Encoding: gzip, chunked`
- WHEN the std client opens it with `send_streaming`
- THEN it fails with `StreamingNotChunked`

### Requirement: HTTP/1.0 on a connection of its own

`HttpClientStd::send_http10` SHALL send the request of its `HttpSendParams` as HTTP/1.0 on a connection opened for it with their profile and closed once the response is read, the body bounded by their `max_body_len`, a connection that could not open failing with `HttpSendError::Connect`.

#### Scenario: Not a pooled connection
- GIVEN a std client holding an idle connection to an origin
- WHEN it sends an HTTP/1.0 request there
- THEN it opens another connection and closes it after the response

#### Scenario: A profile the host lacks
- GIVEN a std client whose host holds profile 0 only
- WHEN it sends an HTTP/1.0 request with profile 1
- THEN the request fails with `Connect`, nothing sent

### Requirement: The std client closes its connections on demand

`HttpClientStd::close_connections` SHALL close every connection its layer holds, so that the next request opens a fresh one.

#### Scenario: Device polling
- GIVEN a server keeping the connection of a first request alive
- WHEN the client closes its connections and sends again
- THEN the server sees the first connection closed and a second one opened

### Requirement: The std client shows no credential

The `Debug` of `HttpClientStd` SHALL show its layer and its read timeout, never its host's TLS and proxy settings nor its read buffers. `HttpClientStd` SHALL offer `http/1.1` through ALPN by default, as `HttpLayer::default` does, `default_alpn` giving the same list.

#### Scenario: A proxy with credentials
- GIVEN a client whose host goes through a SOCKS5 proxy with a user name
- WHEN it is printed with `{:?}`
- THEN neither the proxy host nor the user name appears

### Requirement: The client module splits by concern

`client` SHALL hold the `HttpClient` and `HttpClientAsync` traits and `IO`, `client::error` SHALL hold `HttpClientError`, and `client::std` (`std` feature) SHALL hold `HttpClientStd`, `SseStream` and `HTTP_READ_TIMEOUT`. No module SHALL re-export another's items.

#### Scenario: An API crate's std client
- GIVEN an API crate wrapping the std client
- WHEN it imports `client::{HttpClient, error::HttpClientError, std::{HttpClientStd, HTTP_READ_TIMEOUT}}`
- THEN it builds, and `client::HttpClientStd` does not
