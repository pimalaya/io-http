---
cairn: spec
capability: std-client
status: current
---

# Client surfaces

How a caller wanting a ready client sends requests: the `HttpClient` and `HttpClientAsync` traits, and `HttpClientStd` on pimalaya-stream's `NetHost` (`std` feature).

### Requirement: The trait pair runs coroutines over Http

`HttpClient` and `HttpClientAsync` SHALL each require one `run` method, running a coroutine over the `Http` vocabulary, and SHALL give every command as a default method over it: `send` and `send_with`. `send` SHALL give the response, a redirect included, never refusing it. The async twin SHALL return `Send` futures, so that a command moves onto a spawned task.

#### Scenario: A tokio client
- GIVEN a client implementing `HttpClientAsync::run` with the layer over tokio sockets
- WHEN `send` is spawned on a tokio task
- THEN it compiles and completes, a redirect coming back as its response

### Requirement: The std client answers with the layer over NetHost

`HttpClientStd` SHALL answer the requests of `Http` with an `HttpLayer` over a `NetHost`, its connections opened per origin and its read buffers kept between requests, and SHALL pick no TLS provider: the application enables one on pimalaya-stream.

### Requirement: The std client has a read deadline

A read of `HttpClientStd` asking no deadline SHALL wait `read_timeout`, `HTTP_READ_TIMEOUT` (60 s) by default, `None` waiting for ever. Each request SHALL set `read_timeout` as the connect and write timeouts of the client's `NetHost`, so it bounds as well the connect (through a proxy or not), the TLS handshake and each socket write, a timeout passing failing with `TimedOut`: `HttpSendError::Connect` before any byte of the request, `HttpSendError::Net` after. Only the name resolution waits for ever.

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

`HttpClientStd::send_http10` SHALL send a request as HTTP/1.0 on a connection opened for it and closed once the response is read, a connection that could not open failing with `HttpSendError::Connect`.

#### Scenario: Not a pooled connection
- GIVEN a std client holding an idle connection to an origin
- WHEN it sends an HTTP/1.0 request there
- THEN it opens another connection and closes it after the response
