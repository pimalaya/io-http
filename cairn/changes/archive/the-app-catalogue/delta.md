---
cairn: delta
change: the-app-catalogue
---

# Delta

First half: the first four added requirements make the new capability cairn/spec/connect.md, the fifth the new cairn/spec/packaging.md; the first modified one is in cairn/spec/messages.md.

Second half: the capability std-client (cairn/spec/std-client.md) is removed whole, its requirements listed under REMOVED; the requirements from "Commands extend the runners" to "The client module splits by concern" make the new capability cairn/spec/client.md, "A connection left out of step is reopened" joins cairn/spec/layer.md, and "No host in the crate" joins cairn/spec/packaging.md, whose introduction drops the `std` feature.

## ADDED Requirements

### Requirement: CONNECT request

`rfc9112::connect::http11_connect` SHALL send an authority-form `CONNECT host:port HTTP/1.1` request (RFC 9110 §9.3.6, RFC 9112 §3.2.3) carrying a matching `Host` header, on a stream the caller opened to the proxy, asking only reads and writes of its host. When `HttpAuthBasic` credentials are given it SHALL add a `Proxy-Authorization: Basic` header (RFC 7617) built from them.

#### Scenario: A tunnel to an IMAP server
- GIVEN the host `imap.example.com` and the port 993, no credentials
- WHEN `http11_connect` runs
- THEN it writes `CONNECT imap.example.com:993 HTTP/1.1`, `Host: imap.example.com:993` and a blank line, nothing else

### Requirement: Target host validation

`http11_connect` SHALL accept as host only a non-empty registered name of RFC 3986 §3.2.2 (unreserved characters, percent-encoded octets and sub-delimiters, which covers IPv4 literals) or an IPv6 literal, bare or bracketed, and SHALL fail with `Http11ConnectError::InvalidHost` otherwise, before asking anything of its host. It SHALL write an IPv6 literal between brackets, adding them when missing.

#### Scenario: A bare IPv6 literal
- GIVEN the host `2001:db8::1` and the port 443
- WHEN `http11_connect` runs
- THEN the request line is `CONNECT [2001:db8::1]:443 HTTP/1.1`, the same as for the host `[2001:db8::1]`

#### Scenario: A host holding a line break
- GIVEN a host holding a CR, a LF, a space, a `/`, an `@`, a `:` outside an IPv6 literal, a byte outside ASCII, or an empty host
- WHEN `http11_connect` runs
- THEN it fails with `InvalidHost` and nothing is written

### Requirement: Response handling

`http11_connect` SHALL read the response head with `http11_headers_read`, bounded to `HTTP_DEFAULT_MAX_HEADERS_LEN` (64 KiB) terminator included, which consumes the head and no further, skips interim `1xx` responses (101 excepted) and reads the status from the head alone. It SHALL treat any 2xx status as an open tunnel, ignoring a `Content-Length` or a `Transfer-Encoding` it carries, and fail with `Refused` carrying the status code otherwise. The end of the stream inside the head SHALL fail with `Eof`, a host failure with `Net`, and any other failure of the head (a head that does not parse, one over the bound, too many interim responses) with `Head`, the head reader's error kept as its source.

#### Scenario: A refusal followed by more bytes
- GIVEN one read bringing a `407` head and, past its blank line, a `200` one
- WHEN `http11_connect` reads
- THEN it fails with `Refused(407)` and the bytes past the first head stay unread

#### Scenario: An interim response first
- GIVEN one read bringing `HTTP/1.1 100 Continue`, then a `200` head, then tunnel bytes
- WHEN `http11_connect` reads
- THEN the tunnel is open and the tunnel bytes stay unread

#### Scenario: The head bound
- GIVEN a head whose blank line ends at byte 64 KiB, or one byte later
- WHEN `http11_connect` reads
- THEN the first opens the tunnel, the second fails with `Head` holding `TooLarge`

### Requirement: Credential redaction

`http11_connect` SHALL render the request when it writes it, handing it to its host, and SHALL never log it. The request SHALL be sized exactly before the encoded credentials go in (`HttpAuthBasic::authorization_len`), and they SHALL be written into it directly (`HttpAuthBasic::write_authorization`), so that the one buffer holding them is the one handed to the host, whose it is to wipe.

#### Scenario: A request with credentials
- GIVEN credentials `user` and `pass`
- WHEN the request is rendered
- THEN its capacity equals its length

### Requirement: CONNECT builds without a URL parser

The `connect` feature SHALL build `http11_connect`, `http11_headers_read` and the response types they use with io-free as the only dependency added to the always-on ones, without `url` and without std. The `url` feature SHALL gate what holds a parsed URL (`HttpRequest`, its HTTP/1.0 and HTTP/1.1 serialisers, `http_url_build`); `client` SHALL imply `connect` and `url`, and `serde` SHALL imply `url`. Every feature set SHALL build, none included.

#### Scenario: A host opening tunnels
- GIVEN a crate depending on io-http with `default-features = false, features = ["connect"]`
- WHEN it builds
- THEN neither `url` nor its dependencies are in its graph, and `http11_connect` is there

### Requirement: Commands extend the runners

`client::HttpRun` and `client::HttpRunAsync` SHALL be generated by io-free's `run_traits!`, implemented for every `Run` and every `RunAsync` whose vocabulary answers the network requests (`NetIo`), each command running one coroutine on it: `http_send(layer, request)` and `http_send_with(layer, params)` through the lent `HttpLayer`, failing with `HttpSendError`; `http10_send(params)`; `http_sse_open(layer, request)`, `http_sse_read(layer, stream)` and `http_sse_close(layer, stream)`; `http_connections_close(layer)`. The lent layer SHALL be the only state kept between commands: its connections, and the catalogue's read buffers, serve the next command. The futures of `HttpRunAsync` SHALL be `Send`. The crate SHALL build no host: no client type, no TLS, proxy or deadline option of its own, the catalogue's net module holding them.

#### Scenario: Two commands lent one layer
- GIVEN a catalogue whose peer keeps its connection alive
- WHEN two `http_send` commands lent the same layer go to one `https` origin
- THEN one connection is opened, offering `http/1.1` through ALPN, and checked alive before the second request

#### Scenario: A spawned command
- GIVEN an `app_async!` catalogue
- WHEN `http_send` is called on it
- THEN its future is `Send` and gives the response the blocking command gives

#### Scenario: A refused and a lost connection
- GIVEN a connect failing, then a connection lost before the response
- WHEN `http_send` runs each time
- THEN the first fails with `HttpSendError::Connect`, the second with `HttpSendError::Net`

### Requirement: Server-sent events as a value

`http_sse_open` SHALL open a stream for its request through the layer, its body unbounded, and give an `SseStream` the application keeps between commands; it SHALL fail with `StreamingNotChunked`, its stream closed, when the response's `Transfer-Encoding` is not `chunked` alone: the layer streams a body with another coding (`gzip, chunked`) still coded, which the event parser cannot read. `http_sse_read` SHALL parse the pieces of the body into events, and SHALL give `None`, then always, once the body ended or the connection closed, or after an error. `http_sse_close` SHALL end a stream not ended, its connection closed unless the body was read whole. `SseStream::open`, `read` and `close` SHALL be the coroutines the commands run, over `NetIo` and a lent layer.

#### Scenario: An event split across two chunks
- GIVEN an event whose data line spans two chunks
- WHEN the stream is read
- THEN it gives the whole event

#### Scenario: A compressed event stream
- GIVEN a response with `Transfer-Encoding: gzip, chunked`
- WHEN `http_sse_open` opens it
- THEN it fails with `StreamingNotChunked` and the connection is closed

### Requirement: HTTP/1.0 on a connection of its own

`http10_send` SHALL send the request of its `HttpSendParams` as HTTP/1.0 on a connection opened for it with their profile, offering `http/1.0` through ALPN on `https`, and closed once the response is read, the body bounded by their `max_body_len`; a connection that could not open SHALL fail with `HttpSendError::Connect`, and a URL the layer refuses (another scheme, no host) SHALL fail before any connection.

#### Scenario: Not a pooled connection
- GIVEN a layer holding an idle connection to an origin
- WHEN `http10_send` sends there with profile 1
- THEN it opens another connection with profile 1 and closes it after the response, kept alive or not

### Requirement: Connections closed on demand

`http_connections_close` SHALL close every connection the lent layer holds, the streams' too, so that the next command opens a fresh one.

#### Scenario: Device polling
- GIVEN a server keeping the connection of a first request alive
- WHEN the connections are closed and the request sent again
- THEN the first connection is closed and a second one opened

### Requirement: The client module splits by concern

`client` SHALL hold `HttpRun` and `HttpRunAsync`, `client::error` `HttpClientError` (`Http10Send`, `Send`, `StreamingNotChunked`, `SseFrameParser`), and `client::sse` `SseStream`. No module SHALL re-export another's items.

### Requirement: A connection left out of step is reopened

A reused connection on which io-free refused the request, a dropped run having left it out of step (`NetError::Failed` holding `NetOutOfStep`, refused unseen by the host before any byte went), SHALL be closed and the request sent on a new connection whatever its method. The refusal of the probe's read SHALL find the connection closed alike, so that a marked connection is never handed to an exchange.

#### Scenario: A POST after a dropped run
- GIVEN the probe off, and a run dropped mid-exchange on a second origin after it reused the idle connection of the first
- WHEN a POST goes to the first origin
- THEN the layer closes the marked connection, opens another and the POST is answered there

### Requirement: No host in the crate

io-http SHALL have no `std` feature and no dependency building a host (sockets, TLS, proxy): the crate SHALL stay no_std whatever its features, and its defaults SHALL be `["client"]`. Its tests SHALL run the commands on test catalogues over scripted modules, never on io-free-hosts, which depends on io-http.

#### Scenario: An application on io-free-hosts
- GIVEN an application whose catalogue names io-free-hosts' net module
- WHEN it builds with io-http
- THEN one io-http is in its graph, io-free-hosts' `CONNECT` and the commands sharing it

## MODIFIED Requirements

### Requirement: Debug output redacts secrets

The `Debug` of a request and of a response SHALL redact the URL's userinfo and query values and the values of the sensitive headers, show a `Location` header as `HttpUrlLog` shows it (a path starting with a single `/` keeping its path, any other relative reference redacted whole), and print a body as its length. Without the `url` feature, `HttpUrlLog` SHALL parse no URL: an absolute URL SHALL be redacted whole, as any reference that is not a path. The `Debug` of `HttpRedirect` and of `HttpWellKnownOutput` SHALL show their URL redacted the same way, their fields keeping it whole. Bearer and basic credentials SHALL keep their secret in a `SecretString`, redacted from their `Debug`.

#### Scenario: A response setting a cookie
- GIVEN a response with `Set-Cookie: sid=abc123` and a token in its body
- WHEN it is printed with `{:?}`
- THEN neither `abc123` nor the token appears, the content type and the body length do

#### Scenario: A redirect to a URL carrying secrets
- GIVEN a `302` to `https://alice:hunter2@other.example.com/x?token=s3cr3t`
- WHEN the response, its `HttpRedirect` and the well-known output of a probe answered with it are printed with `{:?}`
- THEN neither `hunter2` nor `s3cr3t` appears, `other.example.com/x` does

#### Scenario: An absolute URL without the url feature
- GIVEN io-http built without `url`
- WHEN `HttpUrlLog("https://alice:hunter2@example.com/x")` is shown
- THEN it reads `[REDACTED]`

### Requirement: An application holding only the network group

`http_layer` SHALL run a coroutine over `Http`, pinned by its caller, inside a coroutine over any vocabulary holding io-free's network requests, an `app!` catalogue's included, its reads going to the host's own buffers, and `HttpLayer` SHALL outlive it so that its connections serve the next run. `HttpLayer::answer` SHALL answer one request of `Http`, for a host writing its own loop.

#### Scenario: Two runs on a catalogue
- GIVEN an `app!` catalogue whose net module keeps its connection alive
- WHEN two runs lent one layer each send a request to one origin
- THEN they share one connection

### Requirement: A failure of the exchange is found in any error chain

`coroutine::http_send_error` SHALL give the `HttpSendError` found in an error or its source chain, an `HttpClientError` met on the way answering with its own `http_send_error` (its `Send`), and SHALL give `None` for a refused request (`is_refused`) and for a chain holding no exchange error. The errors of the API crates SHALL call it, handing it the inner error of a transparent variant.

#### Scenario: Behind a client error
- GIVEN an API error holding an `HttpClientError::Send` of a `Net(Eof)`
- WHEN the walk runs on it
- THEN it gives the `Net` error, while a refused `UrlMissingHost` in the same place gives `None`

## REMOVED Requirements

The capability std-client goes whole: the crate ships commands, no client.

### Requirement: The trait pair runs coroutines over Http

Replaced by "Commands extend the runners": an application runs the coroutines on its catalogue (`Run`, `RunAsync`), with no `run` of its own to implement.

### Requirement: The std client answers with the layer over NetHost

Replaced by "Commands extend the runners": the layer is lent to each command, the host is the catalogue's net module.

### Requirement: The std client has a read deadline

The deadlines are the net module's (io-free-hosts' view), no longer io-http's.

### Requirement: Server-sent events over the std client

Replaced by "Server-sent events as a value".

### Requirement: HTTP/1.0 on a connection of its own

Replaced by the requirement of the same name in client.md, on `http10_send`.

### Requirement: The std client closes its connections on demand

Replaced by "Connections closed on demand".

### Requirement: The std client shows no credential

No client holds TLS or proxy settings any more; the layer's ALPN default stays in layer.md.

### Requirement: The client module splits by concern

Replaced by the requirement of the same name in client.md.
