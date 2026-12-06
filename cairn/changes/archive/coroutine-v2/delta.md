---
cairn: delta
change: coroutine-v2
---

## ADDED Requirements

### Requirement: An exchange is one request

`HttpSend` SHALL ask a request, the `NetProfile` its connection opens with and the bound of the response body (`HttpSendParams`), and its reply SHALL be an owned `Result<HttpResponse, HttpSendError>`. A coroutine needing HTTP SHALL bound its vocabulary by `Yields<HttpSend>` only, so that a host answers it with the layer or with an HTTP stack of its own. A host SHALL be able to fail it with a network error (`NetFallible`), its own error kept as the source; a layer SHALL pass it down as it is (`Forward`).

#### Scenario: A platform HTTP stack
- GIVEN a host answering `HttpSend` with its own stack
- WHEN a coroutine sends a request
- THEN the coroutine receives the host's response, and no network request is asked

### Requirement: One connection per origin, reused while alive

The layer SHALL keep at most one idle connection per origin (scheme, host, port, profile), and SHALL send a request on its origin's idle connection when one is alive. Before reusing one, it SHALL check it: a connection holding unread bytes, at the end of its stream, or, when `HttpLayer::probe` is on (the default), bringing a byte or the end of the stream to a read asking `HTTP_LAYER_PROBE_TIMEOUT` SHALL be closed and a new one opened, so that no byte left past a response answers the next exchange; that read timing out SHALL find it alive. The timeout SHALL be zero, io-free's read of only what is already there, so that a reuse costs no timer tick. A host whose reads cannot time out SHALL be able to turn the read off, relying on the retry below. A response refusing reuse SHALL close its connection.

#### Scenario: A server closing an idle connection
- GIVEN a connection kept alive, then closed by the server
- WHEN the next request goes to its origin
- THEN the layer closes it and opens another before writing

### Requirement: A request lost with a reused connection goes again

A request whose reused connection was lost before any byte of its response came (its write failed, or its first read met the end of the stream or a host failure such as a reset with nothing read) SHALL be sent again once, on a new connection, when its method is idempotent (GET, HEAD, PUT, DELETE, OPTIONS, TRACE, RFC 9110 §9.2.2), the request not copied. A request lost on a new connection, a request of another method, a request lost after a byte of its response came, a timeout and an interruption SHALL never be sent again. The same SHALL hold for `HttpStreamOpen`.

#### Scenario: The keep-alive race
- GIVEN a server closing a kept-alive connection as the next GET arrives
- WHEN the layer finds the end of the stream before any byte of the response
- THEN it closes the connection and sends the GET on a new one

#### Scenario: A POST lost
- GIVEN the same race for a POST
- WHEN the layer finds the end of the stream
- THEN the POST fails with `Eof`, never sent twice

### Requirement: A connection that could not open fails apart

A failure before any byte of the request was written (the connect, the TLS handshake of an implicit TLS endpoint, the connect after the check of an idle connection or for a retry) SHALL fail with `HttpSendError::Connect`, apart from `Net` and `Send`, which fail an exchange under way.

#### Scenario: A refused connection
- GIVEN no server listening on the origin
- WHEN a coroutine sends a request
- THEN it gets `Connect`, while a server resetting the connection after reading the request gives `Net`

### Requirement: A dropped exchange leaves no connection behind

The layer SHALL record each connection lent to an exchange until the exchange keeps it alive, closes it or gives it to a stream. A connection still lent when the next call of the layer comes, or when `HttpLayer::close` comes, belongs to an exchange dropped mid-way (a `select!`, a timeout dropping its future) and SHALL be closed first. A handle SHALL stay recorded until its close is answered.

#### Scenario: A send dropped mid-response
- GIVEN a send whose run was dropped while it read the response
- WHEN the next request goes through the layer
- THEN the layer closes the dropped send's connection before opening another

### Requirement: A chunk never needs to fit the read buffer

Both decoders SHALL move a chunk's data out of the host's read buffer as it comes, keeping back only its last byte until the CRLF after it was checked, so that at most that byte and the CR wait unread. A chunk as large as a host buffer that never grows SHALL complete, never failing with `BufferFull`.

#### Scenario: A chunk the size of the buffer
- GIVEN a host whose read buffer holds 128 bytes and never grows, and a chunk of 128 bytes
- WHEN the body is read whole, or streamed
- THEN it completes with the 128 bytes

### Requirement: A redirect is never followed

The layer SHALL answer a 3xx response as any other, opening no connection for its target: the caller decides, with `HttpRedirect`.

#### Scenario: A 302 to another host
- GIVEN a server answering `302` with `Location: http://other.example/`
- WHEN a coroutine sends through the layer
- THEN it receives the 302, and no connection to `other.example` is opened

### Requirement: The endpoint comes from the URL

The layer SHALL connect `http` URLs over TCP and `https` URLs over TLS offering `HttpLayer::alpn` (`http/1.1` by default), the host being the certificate name, an IPv6 host without brackets. Any other scheme SHALL fail with `UrlUnsupportedScheme`, and an invalid request with `InvalidRequest`, before any connection.

#### Scenario: An IPv6 origin
- GIVEN a request to `http://[::1]:8080/`
- WHEN the layer connects
- THEN it asks a TCP connection to `::1` port 8080

### Requirement: A failed exchange closes its connection

An exchange failing on its connection SHALL close it. When the host interrupted it, the layer SHALL ask nothing more and close it before the next exchange.

#### Scenario: An interrupted read
- GIVEN a host interrupting the read of a response
- WHEN the coroutine gets `Net(Interrupted)` and sends again
- THEN the layer closes the first connection, then opens a new one

### Requirement: A body streams piece by piece

`HttpStreamOpen` SHALL send a request and reply with the head of its response and a stream; each `HttpStreamRead` SHALL reply with the next piece of the body as it came, and `None` once the body ended, its connection then kept alive or closed as for an exchange. `HttpStreamClose` SHALL end a stream early, closing its connection unless the body was read whole. `HttpSendParams::max_body_len` SHALL bound the whole streamed body.

#### Scenario: A body of 4 MiB streamed
- GIVEN a response of 4 MiB read 16 KiB at a time
- WHEN a coroutine streams it to its end, dropping each piece
- THEN the peak of live memory stays under 256 KiB

### Requirement: An application holding only the network group

`http_layer` SHALL run a coroutine over `Http`, pinned by its caller, inside a coroutine over any vocabulary holding io-free's network requests, its reads going to the host's own buffers, and `HttpLayer` SHALL outlive it so that its connections serve the next run.

#### Scenario: Three runs on a real host
- GIVEN an application vocabulary holding only the network group, answered by `NetHost`, and a loopback server keeping its first connection for two requests then closing it
- WHEN three runs of the layer each send a request
- THEN the first two share one connection and the third opens another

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

## MODIFIED Requirements

### Requirement: The response is framed in the host's read buffer

The exchanges SHALL be `async fn`s asking io-free's network reads and writes on a stream the caller opened, in place of `HttpCoroutine::resume` with the bytes read. The head and the body SHALL be consumed from the host's read buffer as they are read, the body copied once into the response, and the bytes past the response SHALL stay in the buffer, in place of the `remaining` field of the outputs. A request SHALL be written in chunks of at most `WRITE_CHUNK`, its body never copied whole beside it. Reason: io-free's buffers rule (bytes past a reply reach the next coroutine on the stream).

#### Scenario: A second response in the same read
- GIVEN a read bringing a whole response and the start of another
- WHEN the exchange completes
- THEN the start of the other is still unread in the host's buffer

### Requirement: A redirect is a response

An exchange SHALL complete with a 3xx response as with any other, in place of yielding `WantsRedirect`. `HttpRedirect::from_response` SHALL give the target of a 301, 302, 303, 307 or 308 whose `Location` resolves against the request URL, and whether it stays on the same origin, in place of any 3xx carrying a location. Reason: owner ruling P1, the caller decides; a 300 leaves the choice to the user, a 304 points to the cached response and a 305 is deprecated (RFC 9110 §15.4), so none of them redirects (fresh review, 2026-12-05).

#### Scenario: A relative location
- GIVEN a request to `http://example.com/old` answered `301` with `Location: /new`
- WHEN the caller asks the redirect
- THEN it is `http://example.com/new`, same origin

### Requirement: A streamed body comes in pieces

`Http11ChunksReadStream::next` SHALL give the chunk data that came, a whole chunk when it is there, else the part read so far, in place of yielding each chunk whole once buffered; the last byte of a chunk SHALL come only once its CRLF was checked, so that at most two bytes of a chunk wait unread. Reason: a chunk then never needs to fit the host's read buffer, up to the 256 MiB default; holding back more than one byte failed a chunk the size of a buffer that never grows with `BufferFull` (fresh review, 2026-12-05).

#### Scenario: A chunk larger than a read
- GIVEN a chunk of ten bytes arriving five at a time
- WHEN the stream is read
- THEN it gives the first five bytes, then the last five

### Requirement: Keep-alive follows the response

An exchange SHALL report the connection reusable unless the response says `Connection: close`, over HTTP/1.0 only when it says `Connection: keep-alive`, and never after a read-to-close body. It SHALL never report reusable a 101, an HTTP/1.0 response carrying Transfer-Encoding, nor one carrying Transfer-Encoding beside Content-Length, a lone `identity` coding counting as none, in place of reporting each reusable on its `Connection` header alone. Reason: a 101 hands the connection to another protocol, and both framings are faulty (RFC 9112 §6.1 asks to close the connection after an HTTP/1.0 message with Transfer-Encoding, §6.3 warns that Transfer-Encoding beside Content-Length may smuggle a response) (fresh review, 2026-12-05).

#### Scenario: A 101 then nothing
- GIVEN a response `101 Switching Protocols` with `Connection: Upgrade`
- WHEN the exchange completes
- THEN the connection is reported not reusable

### Requirement: The SSE parser has no I/O

`SseFrameParser` SHALL take bytes with `feed` and give events with `next_frame`, in place of the coroutine resumed with bytes and yielding `Frame` or `WantsBytes`. Reason: it asks nothing of a host.

#### Scenario: Byte by byte
- GIVEN an event stream fed one byte at a time
- WHEN events are asked after each feed
- THEN they are the same as when fed whole

### Requirement: The well-known probe asks HttpSend

`http_well_known` SHALL send its probe with `HttpSend` and give the response with the redirect target and its origin, in place of `Http11WellKnown` over the HTTP/1.1 yields; `HttpWellKnownOutput` has no `keep_alive`. Reason: io-pim-discovery, its consumer, binds `HttpSend`.

#### Scenario: A redirect to the service
- GIVEN a probe answered `301` with `Location: /caldav`
- WHEN it completes
- THEN its redirect URL ends in `/caldav`, same origin

### Requirement: The trait pair runs coroutines over Http

`HttpClient` and `HttpClientAsync` SHALL each require one `run` method over the `Http` vocabulary, every command a default method (`send`, `send_with`), in place of `run` and `run_send` over the old yields; `send` SHALL give the response, a redirect included, in place of refusing it with `UnexpectedRedirect`. `HttpClientStd` SHALL answer with the layer over `NetHost`, its connections opened per origin, in place of wrapping one stream (`new(stream)`, `connect`, `set_stream`). HTTP/1.0 SHALL be `HttpClientStd::send_http10`, on a connection of its own. Reason: owner rulings P1 and P5.

#### Scenario: A tokio client
- GIVEN a client implementing `HttpClientAsync::run` with the layer over tokio sockets
- WHEN `send` is spawned on a tokio task
- THEN it compiles and completes

### Requirement: Server-sent events over the std client

`HttpClientStd::send_streaming` SHALL open an unbounded stream through the layer, failing with `StreamingNotChunked` without `Transfer-Encoding: chunked`; `SseStream::next_frame` SHALL give `None` once the body ended or the connection closed, and after an error. Reason: the stream comes from `HttpStreamRead`.

#### Scenario: An event split across two chunks
- GIVEN an event whose data line spans two chunks
- WHEN the stream is read
- THEN it gives the whole event

## REMOVED Requirements

### Requirement: The coroutine contract

`HttpCoroutine`, `HttpCoroutineState`, `HttpYield`, `HttpSendYield` and the `http_try!` macro are gone: every coroutine is an `async fn` over io-free requests.

### Requirement: TLS features of the crate

The `rustls-ring`, `rustls-aws`, `native-tls` and `vendored` features, the `anyhow` dependency and `HttpClientError::Tls` are gone: the application enables a TLS provider on pimalaya-stream.
