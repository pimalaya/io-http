---
cairn: spec
capability: exchange
status: current
---

# Exchange

How one HTTP/1.0 or HTTP/1.1 request is sent and its response received on a stream the caller opened: `http10_send` and `http11_send`, `async fn`s asking io-net's network reads and writes, the response framed in the host's read buffer.

### Requirement: Nothing is written for a request that cannot be serialised

An exchange SHALL refuse a request whose method or a header name is not a token, whose header value holds a CR, a LF or a NUL, or which sets a transfer encoding, with `InvalidRequest`, before writing anything. The serialiser SHALL regenerate `Content-Length` from the body, dropping any copy the caller set, and HTTP/1.1 SHALL generate `Host` from the URL when the caller set none, its port omitted when it is the scheme's default.

#### Scenario: A header value smuggling a line
- GIVEN a request whose header `X-A` holds `1\r\nX-Injected: 2`
- WHEN it is sent
- THEN the exchange fails with `InvalidRequest(InvalidHeaderValue("X-A"))` and the host receives no write

### Requirement: The body is framed by the response head

A response to HEAD, and a 1xx, 204 or 304 response, SHALL have no body. Over HTTP/1.1, a response whose final transfer coding is `chunked` SHALL be read chunked, codings before it kept; a lone `identity` coding SHALL be ignored, and any other final coding SHALL fail with `UnsupportedTransferCoding`. HTTP/1.0 responses and requests SHALL ignore transfer codings. Otherwise a `Content-Length` SHALL frame the body, its repeated equal values accepted and differing or invalid ones failing with `InvalidContentLength`, and a response with neither SHALL be read until the connection closes.

#### Scenario: Chunked after gzip
- GIVEN a response with `Transfer-Encoding: gzip, chunked`
- WHEN it is read
- THEN its chunks are decoded and the body keeps its gzip coding

#### Scenario: Two lengths
- GIVEN a response with `Content-Length: 2` and `Content-Length: 5`
- WHEN it is read
- THEN the exchange fails with `InvalidContentLength("2, 5")`

### Requirement: Interim responses are skipped, within a bound

An exchange SHALL skip 1xx responses other than 101 before the final one, at most `HTTP11_MAX_INTERIM_RESPONSES` (8), failing with `TooManyInterimResponses` past them. A 101 SHALL be final, its bytes past the head left unread.

#### Scenario: A server sending 102 forever
- GIVEN a server answering every read with `HTTP/1.1 102 Processing`
- WHEN the exchange reads
- THEN it fails with `TooManyInterimResponses(8)` after nine of them

### Requirement: Heads and bodies are bounded

The head SHALL be bounded by `HttpSendOptions::max_headers_len` (64 KiB by default), failing with `HeadersTooLarge`; the trailer section of a chunked body by the same bound; a chunk size line by `HTTP11_MAX_CHUNK_LINE_LEN` (4 KiB). The body SHALL be bounded by `HttpSendOptions::max_body_len` (256 MiB by default) whatever its framing, failing with `BodyTooLarge` before reading a length or a chunk announced past it. The head SHALL be parsed when it ends, when it cannot grow, and each time it doubles, not at every read.

#### Scenario: A head read byte by byte
- GIVEN a head of about 8 KiB arriving one byte per read
- WHEN the exchange reads it
- THEN it makes fewer than 200 allocations

### Requirement: The response is framed in the host's read buffer

The head and the body SHALL be consumed from the host's read buffer as they are read: the body SHALL be copied once, out of the buffer, into the response, reserving an announced length or chunk size first, and the bytes past the response SHALL stay in the buffer. A request SHALL be written in chunks of at most io-net's `NET_WRITE_CHUNK`, its body never copied whole beside the request.

#### Scenario: A body of 4 MiB
- GIVEN a response of 4 MiB with its length, or in one chunk, read 16 KiB at a time
- WHEN the exchange completes
- THEN the peak of live memory stays under 4.5 MiB

#### Scenario: A request body of 4 MiB
- GIVEN a PUT whose body is 4 MiB, the host dropping each write once taken
- WHEN the exchange completes
- THEN no write is larger than `NET_WRITE_CHUNK` and the peak of live memory stays under 256 KiB

#### Scenario: A second response in the same read
- GIVEN a read bringing a whole response and the start of another
- WHEN the exchange completes
- THEN the start of the other is still unread in the host's buffer

### Requirement: The end of a stream is no spin

An exchange SHALL complete a read-to-close body at the end of the stream, and SHALL fail with `Eof` when the stream ends inside a head, a length body or a chunked body, asking no read once it saw the end of the stream. A host failure SHALL fail it with `Net`, the stream then inside the exchange.

#### Scenario: A short length body
- GIVEN `Content-Length: 11` and five bytes before the end of the stream
- WHEN the exchange reads
- THEN it fails with `Eof`

### Requirement: Same outcome however the response is split

An exchange SHALL complete with the same response, keep-alive and error whatever the reads its bytes come in.

#### Scenario: Byte by byte
- GIVEN any response of the test corpus
- WHEN it comes whole, byte by byte, cut at any point or in random reads
- THEN every run gives the same outcome

### Requirement: Keep-alive follows the response

An exchange SHALL report the connection reusable unless the response says `Connection: close` (an option among others too), over HTTP/1.0 only when it says `Connection: keep-alive`, and never after a read-to-close body. It SHALL never report reusable a 101 (the connection went to another protocol), an HTTP/1.0 response carrying Transfer-Encoding (RFC 9112 §6.1), nor one carrying Transfer-Encoding beside Content-Length (RFC 9112 §6.3, a framing that may smuggle another response); a lone `identity` coding, ignored by the framing, counts as none.

#### Scenario: HTTP/1.0 keep-alive then read to close
- GIVEN an HTTP/1.0 response with `Connection: keep-alive` and no length
- WHEN it is read to the end of the stream
- THEN the connection is reported not reusable

#### Scenario: A 101 then nothing
- GIVEN a response `101 Switching Protocols` with `Connection: Upgrade`
- WHEN the exchange completes
- THEN the connection is reported not reusable

#### Scenario: Both framings
- GIVEN an HTTP/1.1 response carrying `Transfer-Encoding: chunked` and `Content-Length: 5`
- WHEN the exchange completes
- THEN the body is read chunked, and the connection is reported not reusable

### Requirement: A redirect is a response

An exchange SHALL complete with a 3xx response as with any other. `HttpRedirect::from_response` SHALL give the target of a 301, 302, 303, 307 or 308 whose `Location` resolves against the request URL, and whether it stays on the same scheme, host and port; none for any other response, a 300, 304 or 305 carrying a location included.

#### Scenario: A relative location
- GIVEN a request to `http://example.com/old` answered `301` with `Location: /new`
- WHEN the caller asks the redirect
- THEN it is `http://example.com/new`, same origin

### Requirement: No credential reaches a log line

The exchange SHALL log the request and response with the URL's userinfo and query values, the values of `Authorization`, `Proxy-Authorization`, `Cookie`, `Set-Cookie`, `WWW-Authenticate` and `Proxy-Authenticate`, the userinfo and query values of a `Location`, and every body redacted.

#### Scenario: A request carrying secrets
- GIVEN a request with a password in its URL, a token in its query and its `Authorization`, and a response setting a cookie
- WHEN it is exchanged with trace logging
- THEN no secret appears in the log lines, the names still do

### Requirement: An error message says its own level once

Every error SHALL be written by hand, with its own `Display` and `Error`. A `Display` SHALL never print the error it wraps, which `source()` alone returns, so that a chain walked through `source()` says each level once; a variant holding only a cause opaque to the caller (a parser's message) MAY print it. A transparent variant SHALL show its inner error's message and hand on its inner error's source.

#### Scenario: A connection refused
- GIVEN an exchange whose connect fails with a network error
- WHEN its error chain is walked through `source()`
- THEN it reads "HTTP send failed: cannot connect", then "Network request failed", then the system's cause, none repeating the next
