---
cairn: delta
change: family-alignment
---

## ADDED Requirements

### Requirement: The host stamps the profile

A coroutine of the API crates SHALL ask its exchanges with the default `NetProfile`, and a host serving several backends SHALL set the profile of the backend whose coroutine it runs on each request before answering it. `HttpYield::set_profile` SHALL set the profile of `Send` and `StreamOpen` and leave the other requests as they are.

#### Scenario: Every request of the vocabulary
- GIVEN one request of each kind of `Http`
- WHEN the host sets profile 3 on each
- THEN the exchange and the stream opening carry profile 3, the other requests are unchanged

### Requirement: A redirect is followed only as the host decides

`HttpRedirectDecide` SHALL ask the host about a redirect a coroutine may follow (`HttpRedirectDecideParams`: status, method, the URL redirected and its target, whether the target keeps the origin, and the coroutine's proposal), its reply an `HttpRedirectDecision` (`Stop`, `FollowWithoutAuth`, `FollowWithAuth`). It SHALL belong to the `Http` vocabulary, and `HttpLayer::answer` SHALL reply the proposal, so that a host leaving it to the layer sees no change and a host matching it first decides. `http_redirect_follow` SHALL ask it only for a `GET` or a `HEAD` answered with a 301, 302, 303, 307 or 308 whose location resolves; a request of another method SHALL never ask and never follow, so that a request with a body is never sent again elsewhere. On a decision to follow, the next exchange SHALL be the one sent, to the target, its method, body, profile and body bound kept, its `Host` regenerated from the target, and its `Authorization` and `Cookie` kept only on `FollowWithAuth`; `Stop` SHALL leave the response as the answer. The coroutine SHALL keep its own bound on the redirects it follows whatever the host decides. The `Debug` of the params SHALL show both URLs redacted.

#### Scenario: The layer replies the proposal
- GIVEN a coroutine proposing `FollowWithAuth` for a same-origin 301, its host leaving the request to the layer
- WHEN the coroutine follows the redirect
- THEN the next request goes on the connection of the origin with its `Authorization`

#### Scenario: A host deciding without the credentials
- GIVEN a GET carrying `Authorization`, `Cookie` and `Accept`, redirected to another origin, its host deciding `FollowWithoutAuth`
- WHEN the coroutine follows
- THEN the next request carries `Accept`, neither `Authorization` nor `Cookie`

#### Scenario: A host stopping
- GIVEN a coroutine proposing `FollowWithAuth`, its host deciding `Stop`
- WHEN the coroutine asks
- THEN it follows nothing

#### Scenario: A POST redirected
- GIVEN a POST answered with a 301, 302, 303, 307 or 308
- WHEN the coroutine looks at the response
- THEN the host is never asked and nothing is followed

### Requirement: A failure of the exchange is found in any error chain

`coroutine::http_send_error` SHALL give the `HttpSendError` found in an error or its source chain, an `HttpClientError` met on the way answering with its own `http_send_error` (its `Send`, or the chain of its `Transport`), and SHALL give `None` for a refused request (`is_refused`) and for a chain holding no exchange error. The errors of the API crates SHALL call it, handing it the inner error of a transparent variant.

#### Scenario: Behind a transport box
- GIVEN an API error holding an `HttpClientError::Transport` boxing a `Net(Eof)`
- WHEN the walk runs on it
- THEN it gives the `Net` error, while a refused `UrlMissingHost` in the same place gives `None`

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

### Requirement: An invalid base URL is shown redacted

The `Display` and `Debug` of `HttpUrlBuildError::InvalidBaseUrl` and `HttpWellKnownError::InvalidBaseUrl` SHALL show the base URL as `HttpUrlLog` shows it, the field keeping it whole.

#### Scenario: A typo beside a password
- GIVEN the base `https://alice:hunter2@exa mple.com/`
- WHEN building a URL or a well-known request from it fails
- THEN neither the message nor the `Debug` holds `hunter2`

## MODIFIED Requirements

### Requirement: An exchange is one request

`HttpSend` SHALL ask a request, the `NetProfile` its connection opens with and the bound of the response body (`HttpSendParams`), and its reply SHALL be an owned `Result<HttpResponse, HttpSendError>`. A coroutine needing HTTP SHALL bound its vocabulary by `Yields<HttpSend>`, plus `Yields<HttpRedirectDecide>` when a redirect belongs to its protocol, so that a host answers it with the layer or with an HTTP stack of its own. A host SHALL be able to fail it with a network error (`NetFallible`), its own error kept as the source; a layer SHALL pass it down as it is (`Forward`).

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

### Requirement: The trait pair runs coroutines over Http

`HttpClient` and `HttpClientAsync` SHALL each require one `run` method, running a coroutine over the `Http` vocabulary, and SHALL give every command as a default method over it: `send` and `send_with`. `send` SHALL give the response, a redirect included, never refusing it. The async twin SHALL return `Send` futures, so that a command moves onto a spawned task. The pair, `HttpClientError` and `IO` SHALL build under the `client` feature, without std. Their docs SHALL say that the host stamps the profile, that the coroutines read with no deadline of their own, and that a host hands a 3xx back unchanged, answering `HttpRedirectDecide` to decide one.

#### Scenario: A tokio client
- GIVEN a client implementing `HttpClientAsync::run` with the layer over tokio sockets
- WHEN `send` is spawned on a tokio task
- THEN it compiles and completes, a redirect coming back as its response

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

### Requirement: A well-known probe tells its redirect

`http_well_known_request` SHALL build a GET on `/.well-known/{service}` keeping the base's scheme, host and port, and `http_well_known` SHALL send it with `HttpSend` and give the last response with the target of the last redirect and whether it keeps the probe's origin, when the probe was redirected. A redirect SHALL ask `HttpRedirectDecide` proposing `Stop`, so that through the layer the 3xx is the response; a host deciding to follow SHALL make the probe follow, `HTTP_WELL_KNOWN_MAX_REDIRECTS` (5) times at most, the next redirect then coming back unasked.

#### Scenario: A redirect to the service
- GIVEN a probe answered `301` with `Location: /caldav`
- WHEN it completes
- THEN its redirect URL ends in `/caldav`, same origin

#### Scenario: A host following every redirect
- GIVEN a server redirecting every request, and a host deciding `FollowWithAuth` each time
- WHEN the probe runs
- THEN the host is asked five times, and the sixth 301 comes back as the response

## REMOVED Requirements
