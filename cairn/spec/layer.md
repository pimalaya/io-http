---
cairn: spec
capability: layer
status: current
---

# Exchange requests and the layer

How the API crates ask HTTP of their host: the requests of the `Http` vocabulary (`HttpSend`, the streaming requests and `HttpRedirectDecide`), and `HttpLayer`, which answers them over io-net's network requests with one connection per origin.

### Requirement: An exchange is one request

`HttpSend` SHALL ask a request, the `NetProfile` its connection opens with and the bound of the response body (`HttpSendParams`), and its reply SHALL be an owned `Result<HttpResponse, HttpSendError>`. A coroutine needing HTTP SHALL bound its vocabulary by `Yields<HttpSend>`, plus `Yields<HttpRedirectDecide>` when a redirect belongs to its protocol, so that a host answers it with the layer or with an HTTP stack of its own. A host SHALL be able to fail it with a network error (`Fallible`, its error a `NetError`), its own error kept as the source; a layer SHALL pass it down as it is (`Forward`).

#### Scenario: A platform HTTP stack
- GIVEN a host answering `HttpSend` with its own stack
- WHEN a coroutine sends a request
- THEN the coroutine receives the host's response, and no network request is asked

#### Scenario: A host failure
- GIVEN a host failing `HttpSend` with an error of its own
- WHEN the coroutine reads the reply
- THEN it gets `HttpSendError::Net`, whose source downcasts to the host's error

### Requirement: A redirect is never followed

The layer SHALL answer a 3xx response as any other, opening no connection for its target. A host SHALL hand a 3xx back to the coroutine unchanged and never follow it itself; it SHALL answer `HttpRedirectDecide` to decide one a coroutine may follow.

#### Scenario: A 302 to another host
- GIVEN a server answering `302` with `Location: http://other.example/`
- WHEN a coroutine sends through the layer
- THEN it receives the 302, and no connection to `other.example` is opened

### Requirement: One connection per origin, reused while alive

The layer SHALL keep at most one idle connection per origin (scheme, host, port, profile), and SHALL send a request on its origin's idle connection when one is alive. Before reusing one, it SHALL check it: a connection holding unread bytes, at the end of its stream, or, when `HttpLayer::probe` is on (the default), bringing a byte or the end of the stream to a read asking `HTTP_LAYER_PROBE_TIMEOUT` SHALL be closed and a new one opened, so that no byte left past a response answers the next exchange; that read timing out SHALL find it alive. The timeout SHALL be zero, io-net's read of only what is already there, so that a reuse costs no timer tick. A host whose reads cannot time out SHALL be able to turn the read off, relying on the retry below. A response refusing reuse (`Connection: close`, HTTP/1.0 without keep-alive, a read-to-close body) SHALL close its connection.

#### Scenario: Two requests to one origin
- GIVEN a server keeping its connection alive
- WHEN a coroutine sends two requests to the same origin
- THEN the host opens one connection

#### Scenario: A server closing an idle connection
- GIVEN a connection kept alive, then closed by the server
- WHEN the next request goes to its origin
- THEN the layer closes it and opens another before writing

#### Scenario: Bytes past a response
- GIVEN a response followed by bytes nobody asked for
- WHEN the next request goes to its origin
- THEN the connection holding them is closed, and the request goes on a new one

#### Scenario: The check of an idle connection
- GIVEN a connection kept alive
- WHEN the next request goes to its origin
- THEN the layer reads it asking a zero timeout, and reuses it once the read times out

### Requirement: A request lost with a reused connection goes again

A request whose reused connection was lost before any byte of its response came (its write failed, or its first read met the end of the stream or a host failure such as a reset with nothing read) SHALL be sent again once, on a new connection, when its method is safe, the request not copied, as Go's net/http does. The methods sent again SHALL be the safe ones, matched case-sensitively, the same set `http_redirect_follow` asks about, held in one constant so that the two cannot drift: GET, HEAD, OPTIONS and TRACE (RFC 9110 §9.2.1), PROPFIND (RFC 4918 §9.1, "both safe and idempotent") and REPORT (RFC 3253 §3.6, read-only by its `DAV:no-modification` postcondition, registered safe by RFC 7237 §3). A write SHALL never be sent again, idempotent or not: PUT and DELETE (idempotent by RFC 9110 §9.2.2), the WebDAV writes (PROPPATCH, MKCOL, COPY, MOVE and UNLOCK, idempotent by RFC 4918 §9.2, §9.3, §9.8, §9.9 and §9.11; MKCALENDAR, RFC 7237 §3), LOCK (RFC 4918 §9.10, "neither idempotent nor safe"), PATCH (RFC 5789 §2) and POST. Its first attempt may have landed, and a resend would answer misleadingly (a 404 to a landed DELETE, a 412 to a landed guarded PUT): it SHALL fail with the error that lost it, `Send(Eof)` for the end of the stream and `Net` for a host failure, which `http_send_error` finds, so that its caller decides knowing what happened. A request lost on a new connection, a request lost after a byte of its response came, a timeout and an interruption SHALL never be sent again. The same SHALL hold for `HttpStreamOpen`.

#### Scenario: The keep-alive race
- GIVEN a server closing a kept-alive connection as the next GET arrives
- WHEN the layer finds the end of the stream before any byte of the response
- THEN it closes the connection and sends the GET on a new one; so it does for a HEAD, an OPTIONS and a TRACE

#### Scenario: A PROPFIND lost
- GIVEN the same race for a PROPFIND carrying a body
- WHEN the layer finds the end of the stream
- THEN it sends the PROPFIND, its body included, on a new connection; so it does for a REPORT

#### Scenario: A PUT lost
- GIVEN the same race for a PUT or a DELETE, the connection lost at the end of the stream, a reset at the read or a failed write
- WHEN the layer finds the connection lost
- THEN the request fails with `Send(Eof)` or `Net`, which `http_send_error` finds, written once and no new connection opened for it

#### Scenario: A POST lost
- GIVEN the same race for a POST, a PATCH, a lowercase `propfind`, or a WebDAV write (PROPPATCH, MKCOL, COPY, MOVE, LOCK, UNLOCK, MKCALENDAR)
- WHEN the layer finds the end of the stream
- THEN the request fails with `Eof`, never sent twice

### Requirement: A connection that could not open fails apart

A failure before any byte of the request was written (the connect, the TLS handshake of an implicit TLS endpoint, the connect after the check of an idle connection or for a retry) SHALL fail with `HttpSendError::Connect`, apart from `Net` and `Send`, which fail an exchange under way.

#### Scenario: A refused connection
- GIVEN no server listening on the origin
- WHEN a coroutine sends a request
- THEN it gets `Connect`, while a server resetting the connection after reading the request gives `Net`

### Requirement: A refusal is told from a failure of the exchange

`HttpSendError::is_refused` SHALL be `true` for a request refused before any byte of it was sent, no connection opened for it: a URL scheme other than `http` and `https` (`UrlUnsupportedScheme`), a URL with no host (`UrlMissingHost`), a head that cannot be serialised (`Send(InvalidRequest)`), a stream the host does not hold (`UnknownStream`). It SHALL be `false` for a failure of the exchange itself: `Connect`, `Net`, and any other `Send`. Sent again as it is, a refused request is refused again.

#### Scenario: Five failures through the layer
- GIVEN requests to `ftp://example.com/`, with a header value holding a line break, to an origin refusing the connect, to one resetting the connection after the request, and to one answering a response that does not parse
- WHEN each is sent through the layer
- THEN the first two read as refused, the other three (`Connect`, `Net`, `Send`) do not

### Requirement: A dropped exchange leaves no connection behind

The layer SHALL record each connection lent to an exchange until the exchange keeps it alive, closes it or gives it to a stream. A connection still lent when the next call of the layer comes, or when `HttpLayer::close` comes, belongs to an exchange dropped mid-way (a `select!`, a timeout dropping its future) and SHALL be closed first. A handle SHALL stay recorded until its close is answered.

#### Scenario: A send dropped mid-response
- GIVEN a send whose run was dropped while it read the response
- WHEN the next request goes through the layer
- THEN the layer closes the dropped send's connection before opening another

### Requirement: The endpoint comes from the URL

The layer SHALL connect `http` URLs over TCP and `https` URLs over TLS offering `HttpLayer::alpn` (`http/1.1` by default), the host being the certificate name, the port the URL's or the scheme's default, an IPv6 host without brackets. Any other scheme SHALL fail with `UrlUnsupportedScheme`, and an invalid request with `InvalidRequest`, before any connection.

#### Scenario: Several origins
- GIVEN requests to `http://example.com/`, `https://example.com/`, `http://[::1]:8080/`, and `http://example.com/` with profile 1
- WHEN a coroutine sends them
- THEN the host opens four connections: TCP port 80, TLS port 443 offering `http/1.1`, TCP to `::1` port 8080, and TCP port 80 with profile 1

### Requirement: A failed exchange closes its connection

An exchange failing on its connection SHALL close it. When the host interrupted it, the layer SHALL ask nothing more and close it before the next exchange.

#### Scenario: An interrupted read
- GIVEN a host interrupting the read of a response
- WHEN the coroutine gets `Net(Interrupted)` and sends again
- THEN the layer closes the first connection, then opens a new one

### Requirement: A body streams piece by piece

`HttpStreamOpen` SHALL send a request and reply with the head of its response and a stream; each `HttpStreamRead` SHALL reply with the next piece of the body as it came, moved out of the host's buffer, and `None` once the body ended, its connection then kept alive or closed as for an exchange. `HttpStreamClose` SHALL end a stream early, closing its connection unless the body was read whole. `HttpSendParams::max_body_len` SHALL bound the whole streamed body. A stream unknown or ended SHALL fail with `UnknownStream`.

#### Scenario: A body of 4 MiB streamed
- GIVEN a response of 4 MiB with its length, or in one chunk, read 16 KiB at a time
- WHEN a coroutine streams it to its end, dropping each piece
- THEN the peak of live memory stays under 256 KiB

### Requirement: An application holding only the network group

`http_layer` SHALL run a coroutine over `Http`, pinned by its caller, inside a coroutine over any vocabulary holding io-net's network requests, an `app!` catalogue's included, its reads going to the host's own buffers, and `HttpLayer` SHALL outlive it so that its connections serve the next run. `HttpLayer::answer` SHALL answer one request of `Http`, for a host writing its own loop.

#### Scenario: Two runs on a catalogue
- GIVEN an `app!` catalogue whose net module keeps its connection alive
- WHEN two runs lent one layer each send a request to one origin
- THEN they share one connection

### Requirement: The host stamps the profile

A coroutine of the API crates SHALL ask its exchanges with the default `NetProfile`, and a host serving several backends SHALL set the profile of the backend whose coroutine it runs on each request before answering it. `HttpYield::set_profile` SHALL set the profile of `Send` and `StreamOpen` and leave the other requests as they are.

#### Scenario: Every request of the vocabulary
- GIVEN one request of each kind of `Http`
- WHEN the host sets profile 3 on each
- THEN the exchange and the stream opening carry profile 3, the other requests are unchanged

### Requirement: A redirect is followed only as the host decides

`HttpRedirectDecide` SHALL ask the host about a redirect a coroutine may follow (`HttpRedirectDecideParams`: status, method, the URL redirected and its target, whether the target keeps the origin, and the coroutine's proposal), its reply an `HttpRedirectDecision` (`Stop`, `FollowWithoutAuth`, `FollowWithAuth`). It SHALL belong to the `Http` vocabulary, and `HttpLayer::answer` SHALL reply the proposal, so that a host leaving it to the layer sees no change and a host matching it first decides. `http_redirect_follow` SHALL ask it only for a request of a safe method answered with a 301, 302, 303, 307 or 308 whose location resolves, the safe methods being, matched case-sensitively, GET, HEAD, OPTIONS and TRACE (RFC 9110 §9.2.1), PROPFIND (RFC 4918 §9.1, "both safe and idempotent") and REPORT (RFC 3253 §3.6, `DAV:no-modification`, registered safe by RFC 7237 §3), the set the layer resends a request lost with a reused connection with; a request of any other method SHALL never ask and never follow, idempotent or not, so that a request changing the server's state is never sent again elsewhere. It SHALL also never ask and never follow a redirect from an `https` request to a target of any other scheme, whatever the coroutine proposes and the host would decide, so that neither the credentials nor the request leave in clear; `https` to `https` and `http` to `https` SHALL ask as any other redirect. On a decision to follow, the next exchange SHALL be the one sent, to the target, its method, body, profile and body bound kept, its `Host` regenerated from the target, and its `Authorization` and `Cookie` kept only on `FollowWithAuth`; `Stop` SHALL leave the response as the answer. The coroutine SHALL keep its own bound on the redirects it follows whatever the host decides. The `Debug` of the params SHALL show both URLs redacted.

#### Scenario: The layer replies the proposal
- GIVEN a coroutine proposing `FollowWithAuth` for a same-origin 301, its host leaving the request to the layer
- WHEN the coroutine follows the redirect
- THEN the next request goes on the connection of the origin with its `Authorization`

#### Scenario: A host deciding without the credentials
- GIVEN a GET carrying `Authorization`, `Cookie` and `Accept`, redirected to another origin, its host deciding `FollowWithoutAuth`
- WHEN the coroutine follows
- THEN the next request carries `Accept`, neither `Authorization` nor `Cookie`

#### Scenario: A WebDAV discovery redirected
- GIVEN a PROPFIND carrying a body, answered with a 301 to another origin, its host deciding `FollowWithoutAuth`
- WHEN the coroutine looks at the response
- THEN the host is asked once with the method `PROPFIND`, and the next request is a PROPFIND to the target with the same body, without the credentials

#### Scenario: A host stopping
- GIVEN a coroutine proposing `FollowWithAuth`, its host deciding `Stop`
- WHEN the coroutine asks
- THEN it follows nothing

#### Scenario: A POST redirected
- GIVEN a POST, or a PUT, DELETE, PATCH, PROPPATCH, MKCOL, COPY, MOVE, LOCK, UNLOCK, MKCALENDAR or lowercase `propfind`, answered with a 301, 302, 303, 307 or 308
- WHEN the coroutine looks at the response
- THEN the host is never asked and nothing is followed

#### Scenario: A redirect leaving https
- GIVEN a GET to an `https` URL answered with a redirect to an `http` URL, its host deciding `FollowWithAuth` to anything it is asked
- WHEN the coroutine looks at the response
- THEN the host is never asked and nothing is followed

### Requirement: A failure of the exchange is found in any error chain

`coroutine::http_send_error` SHALL give the `HttpSendError` found in an error or its source chain, an `HttpClientError` met on the way answering with its own `http_send_error` (its `Send`), and SHALL give `None` for a refused request (`is_refused`) and for a chain holding no exchange error. The errors of the API crates SHALL call it, handing it the inner error of a transparent variant.

#### Scenario: Behind a client error
- GIVEN an API error holding an `HttpClientError::Send` of a `Net(Eof)`
- WHEN the walk runs on it
- THEN it gives the `Net` error, while a refused `UrlMissingHost` in the same place gives `None`

### Requirement: A connection left out of step is reopened

A reused connection on which the pump refused the request, a dropped run having left it out of step (`NetError::Failed` holding `NetOutOfStep`, refused unseen by the host before any byte went), SHALL be closed and the request sent on a new connection whatever its method. The refusal of the probe's read SHALL find the connection closed alike, so that a marked connection is never handed to an exchange.

#### Scenario: A POST after a dropped run
- GIVEN the probe off, and a run dropped mid-exchange on a second origin after it reused the idle connection of the first
- WHEN a POST goes to the first origin
- THEN the layer closes the marked connection, opens another and the POST is answered there
