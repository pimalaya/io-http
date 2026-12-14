# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- **BREAKING**: `rfc7617::basic::HttpAuthBasic::new` takes the password as a `SecretString` and returns a `Result`, refusing a username holding a colon with the new `HttpAuthBasicError::UsernameColon` (RFC 7617 §2). The `user:password` pair is wiped once encoded, and the new `authorization_len` and `write_authorization` write the value into a buffer sized beforehand. `HttpAuthBasic::new("user", "pass")` becomes `HttpAuthBasic::new("user", SecretString::from("pass"))?`.
- `rfc9112::read_headers::Http11HeadersReadError` derives `Clone`.

- **BREAKING**: Ported the coroutines onto [io-free](https://github.com/pimalaya/io-free). Every coroutine is now an `async fn(io, handle, ...)` asking io-free's network reads and writes that a host answers, in place of `HttpCoroutine::resume` with the bytes read and the `HttpYield`/`HttpSendYield` yields: `Http11Send::new(request)` is `rfc9112::send::http11_send(io, handle, &request, opts)`, `Http10Send` is `rfc1945::send::http10_send`, `Http11HeadersRead` is `rfc9112::read_headers::http11_headers_read`, `Http11ChunksRead` is `rfc9112::chunk::http11_chunks_read` (limits in `Http11ChunksReadOptions`), and `Http11ChunksReadStream` keeps its name with an `async fn next`. The limits of an exchange moved to `rfc9110::send::HttpSendOptions`; the errors keep their names and gain a `Net` variant for host failures.
- **BREAKING**: Responses are framed in the host's read buffer: the body moves out as it is read, copied once, and the bytes past a response stay in the buffer for the next coroutine on the stream. The `remaining` fields of `HttpSendOutput` and `Http11HeadersReadOutput` are gone, and so is `Http11ChunksReadOutput`.
- **BREAKING**: A redirect is returned as its 3xx response, never yielded: `HttpSendYield::WantsRedirect` is gone, and `rfc9110::send::HttpRedirect::from_response` gives the target and whether it stays on the same origin. Only a 301, 302, 303, 307 or 308 redirects: a 300, 304 or 305 carrying a location no longer does.
- **BREAKING**: `Http11ChunksReadStream::next` gives the chunk data as it comes, a whole chunk when it is there, else the part read so far, so that no chunk needs to fit the read buffer; only the last byte of a chunk waits for its CRLF.
- **BREAKING**: `sse::frame::SseFrameParser` takes bytes with `feed` and gives events with `next_frame`; `SseFrameParserYield` is gone.
- **BREAKING**: The well-known probe asks `HttpSend`: `Http11WellKnown` is `rfc8615::well_known::http_well_known`, `prepare_request` is `http_well_known_request`, and `Http11WellKnownOutput`/`Http11WellKnownError` are `HttpWellKnownOutput` (without `keep_alive`) and `HttpWellKnownError`.
- **BREAKING**: Removed the client: `HttpClientStd`, its `SseStream` iterator, `HTTP_READ_TIMEOUT`, the `HttpClient` and `HttpClientAsync` traits and `client::IO` are gone. The crate builds no host: an application declares its catalogue with io-free's `app!`, its net module from io-net-std, and runs the commands of `client::HttpRun` (blocking) or `client::HttpRunAsync` (`Send` futures) on it, lending each an `HttpLayer` that keeps the connections from command to command. `client.send(request)` is `app.http_send(&mut layer, request)`, `send_with(params)` is `http_send_with(&mut layer, params)`, `send_http10(request)` is `http10_send(HttpSendParams::new(request))` on a connection of its own opened with the profile of the params, `send_streaming(request)` is `http_sse_open(&mut layer, request)`, giving a `client::sse::SseStream` value read with `http_sse_read(&mut layer, &mut stream)` and ended with `http_sse_close`, and `close_connections()` is `http_connections_close(&mut layer)`. The read, connect and write deadlines are the net module's. `http_send` and `http_send_with` fail with `HttpSendError`; `client::error::HttpClientError` keeps `Http10Send`, `Send`, `StreamingNotChunked` and `SseFrameParser`, losing `Io`, `Tls`, `UrlMissingHost`, `UrlUnsupportedScheme`, `UnexpectedRedirect`, `ChunkStream`, `Http11Send` and `Transport`.
- **BREAKING**: Removed the `std`, `rustls-ring`, `rustls-aws`, `native-tls` and `vendored` features, and the `anyhow` and pimalaya-stream dependencies: the crate picks no TLS provider and stays no_std whatever the features. The defaults are `["client"]`; `client` pulls io-free.
- **BREAKING**: Removed the `coroutine::HttpCoroutine` trait, `HttpCoroutineState`, `HttpSendYield`, `rfc9112::chunk_stream::Http11ChunksReadStreamYield` and the `http_try!` macro. `coroutine::HttpYield` keeps its name for another type: the request sum of the `coroutine::Http` vocabulary (`Send`, `StreamOpen`, `StreamRead`, `StreamClose`, `RedirectDecide`), answered with an `HttpOutput`.
- **BREAKING**: The `coroutine::Http` vocabulary gains `RedirectDecide(HttpRedirectDecide)`. A host matching `HttpYield` or `HttpOutput` arm by arm answers it: a host handing the request to `HttpLayer::answer` replies the coroutine's proposal and sees no change, a host deciding redirects itself matches it first. A vocabulary forwarding the `Http` requests one level down (`HttpYield::forward`) yields it too.
- **BREAKING**: `rfc8615::well_known::http_well_known` asks `HttpRedirectDecide` before following a redirect, so its vocabulary is bound by `Yields<HttpSend> + Yields<HttpRedirectDecide>`, which `coroutine::Http` satisfies. It proposes `Stop`: through the layer, its output is unchanged. A host deciding to follow makes it follow, `HTTP_WELL_KNOWN_MAX_REDIRECTS` (5) times at most, `response` then holding the last response and `redirect_url` the last redirect target.
- **BREAKING**: Wrote every error by hand: the crate no longer depends on thiserror, and no error message repeats the message of the error it wraps, which `source()` alone returns, so a caller prints the whole cause by walking the source chain. `HttpSendError::Connect` reads "HTTP send failed: cannot connect", and `HttpSendError::Net` "HTTP send failed", above their network error.
- The `client` feature depends on `memchr` (no default features) for its byte searches, in place of a hand-written one.
- Raised the minimum supported Rust version from 1.89 to 1.92, the family's single MSRV, the threshold io-imap's and io-smtp's async clients need.
- **BREAKING**: Followed io-free master: its modules by concern (`NetProfile` and `NetEndpoint` from `io_free::net::connect`), its named request params (a host reads `NetReadParams` and `NetWriteParams` by name) and its out-of-step mark per stream.
- **BREAKING**: Made the `url` dependency optional, behind the new `url` feature, which `client` and `serde` imply: `rfc9110::request::HttpRequest`, the HTTP/1.0 and HTTP/1.1 serialisers and `rfc3986::path` need it. A build with no feature keeps the response types, the status codes, the challenges and the authorization helpers.

  Without `url`, `rfc3986::redact::HttpUrlLog` parses no URL: an absolute URL is redacted whole, as any reference that is not a path.

- Moved `rfc9112::read_headers` from the `client` feature to the new `connect` one, which `client` implies.
- **BREAKING**: Moved onto io-net, io-free holding no request since its split of 2026-12-13: the coroutines ask io-net's network requests, whose types come from `io_net` instead of `io_free::net` (`io_net::NetError`, `io_net::NetIo`, `io_net::connect::NetProfile` in the public signatures), `Handle` from `io_free::buffer`. The HTTP requests (`HttpSend`, `HttpStreamOpen`, `HttpStreamRead`, `HttpStreamClose`) implement `io_free::vocab::Fallible` with `NetError` as their error in place of `NetFallible`, so a host fails them with `answer.fail::<HttpSend>(err)` as before. The `connect` feature pulls io-net beside io-free.
- The tests run on two levels (GUIDELINES tests-002): the pure tests and the layer's failure policies, now pure decisions, as unit tests in src/, the coroutines driven by hand in tests/; no behaviour changed.

### Added

- Added `rfc9112::connect::http11_connect`, the HTTP/1.1 `CONNECT` handshake opening a tunnel through a proxy, and its `Http11ConnectError`.

  Moved from io-proxy's `http::connect::http_connect`: it reads the head with `http11_headers_read`, bounded to `HTTP_DEFAULT_MAX_HEADERS_LEN`, leaves the tunnel's bytes unread and authenticates with `HttpAuthBasic`, its one copy of the credentials handed to the host.

- Added the `connect` feature, building the response head reader and `http11_connect` with io-free and io-net as their only added dependencies, without `url` nor std.

- Added `coroutine::HttpSend`, the exchange request of the API crates: a request, its `NetProfile` and a body bound up (`HttpSendParams`), an owned `Result<HttpResponse, HttpSendError>` back. `HttpStreamOpen`, `HttpStreamRead` and `HttpStreamClose` stream a body piece by piece. Together they form the `coroutine::Http` vocabulary, each forwarding as is through a layer and failing with a network error.
- Added `layer::HttpLayer` and `layer::http_layer`, answering the `Http` vocabulary over the network requests: one connection per origin (scheme, host, port, profile), checked before reuse and reopened when the server closed it or refused reuse, TCP or TLS offering `http/1.1` from the URL.

  The check reads the idle connection asking a zero timeout (`layer::HTTP_LAYER_PROBE_TIMEOUT`), which io-net defines as a read of only what is already there, so a reuse costs no timer tick; `HttpLayer::probe` turns it off for a host whose reads cannot time out. A request of a safe method lost with a reused connection before any byte of its response came (the server closing it as the request went) is sent again once on a new connection, as Go's net/http does: GET, HEAD, OPTIONS and TRACE (RFC 9110), and the WebDAV PROPFIND (RFC 4918) and REPORT (RFC 3253), the set `http_redirect_follow` asks about. A write never goes twice, idempotent or not (PUT, DELETE, PATCH, POST and the WebDAV writes PROPPATCH, MKCOL, COPY, MOVE, LOCK, UNLOCK, MKCALENDAR): its first attempt may have landed, so it fails with the error that lost it (`HttpSendError::Send(Http11SendError::Eof)` or `HttpSendError::Net`, which `coroutine::http_send_error` finds) rather than reading a resend's 404 or 412. An exchange dropped mid-way (a `select!`, a timeout) leaves its connection to the layer, which closes it at its next call or at `close`.

- Added `coroutine::HttpSendError::Connect`, the failure of a connection that could not open (the connect, an implicit TLS handshake): no byte of the request was written, apart from `Net`, a failure mid-exchange.
- Added `coroutine::HttpSendError::is_refused`, `true` for a request refused before any byte of it was sent (an unsupported URL scheme, a URL with no host, a head that cannot be serialised, an unknown stream), so that a caller tells it from a failure of the exchange (`Connect`, `Net`, any other `Send`), which may succeed once sent again.
- Added `coroutine::http_send`, `http_stream_open`, `http_stream_read` and `http_stream_close`, each asking one request of the `Http` vocabulary, their future named `coroutine::HttpYielding`; `HttpStream` names a stream the host opened and `HttpStreamHead` holds it with the response head; `coroutine::HttpStreamIo` bounds a coroutine asking the three streaming requests.
- Added `HttpLayer::answer`, answering one request of the `Http` vocabulary, and `send`, `stream_open`, `stream_read` and `stream_close`, each answering its own, for a host pumping the vocabulary itself; `HttpLayer::close` closes every connection, the streams' too. The fields `HttpLayer::alpn` (`http/1.1` by default) and `HttpLayer::max_headers_len` set the protocols an `https` connection offers and the limit of a response head.
- Added `client::HttpRun` and `client::HttpRunAsync`, io-free's `Run` and `RunAsync` extended with the HTTP commands by `run_traits!`, implemented for every catalogue whose vocabulary answers the network requests (`NetIo`), and `client::sse::SseStream`, a server-sent event stream kept between commands, whose `open`, `read` and `close` coroutines run over a lent `HttpLayer`.
- Added the `serde` feature, off by default, bringing serde as an optional dependency.
- Added `rfc3986::query::http_query_serialize`, flattening a parameter struct into URL query pairs through serde (`serde` feature).

  A value it cannot flatten fails with `rfc3986::query::HttpQuerySerializeError`, and gives no pair.

- Added `rfc3986::query::http_query_field_serialize`, the same for one value under a given key.
- Added `rfc3986::query::http_query_append`, appending the pairs of a parameter struct to a URL, which stays untouched when there is none.
- Added `rfc3986::query::http_query_is_false`, the `skip_serializing_if` predicate of a flag that only appears when set.
- Added `rfc3986::redact::HttpUrlLog`, a URL or a URL reference shown with its secrets redacted, for a log line or an error message, in `Display` and `Debug`: its userinfo marked `[REDACTED]@`, each query value redacted behind its key, the fragment dropped, the control characters of a reference escaped. It shows a URL as the `Debug` of a request, a response's `Location` and `HttpRedirect` do, so that the API crates log and print the URLs a server answered under the same policy.
- Added `coroutine::HttpYield::set_profile`, setting the profile of an exchange (`Send`, `StreamOpen`) and leaving the other requests alone: a host serving several backends stamps the profile of the backend whose coroutine it runs, the coroutines of the API crates asking the default one.
- Added `coroutine::HttpRedirectDecide`, the request a coroutine asks before following a redirect that belongs to its protocol (a well-known URI, a session or metadata discovery): `HttpRedirectDecideParams` (`status`, `method`, `from`, `to`, `same_origin`, `proposed`, its `Debug` redacting both URLs) up, an `HttpRedirectDecision` (`Stop`, `FollowWithoutAuth`, `FollowWithAuth`) back. `http_redirect_decide` asks it; `http_redirect_follow` asks it for a response that is a redirect of a safe method (`GET`, `HEAD`, `OPTIONS`, `TRACE`, and the WebDAV `PROPFIND` and `REPORT`, so that a WebDAV discovery's redirect reaches the host), proposing what the coroutine's policy gives, and builds the next exchange, its `Authorization` and `Cookie` kept only on `FollowWithAuth`. A request of another method never asks and never follows, idempotent or not.
- Added `coroutine::http_send_error`, the one walk of a source chain finding the `HttpSendError` of an exchange that failed, a refusal (`is_refused`) giving `None`, for the API crates' errors to call; `HttpClientError::http_send_error` applies it.
- Added `rfc8615::well_known::HTTP_WELL_KNOWN_MAX_REDIRECTS`, the bound on the redirects the well-known probe follows.

### Fixed

- Reopened an idle connection a dropped run left out of step: io-free refuses any request on it unseen by the host, and the layer took that refusal for a lost connection, failing a write with it when the probe was off. It now closes the connection and sends the request, whatever its method, on a new one, nothing of it having been written.
- Stopped `coroutine::http_redirect_follow` from following, or asking the host about, a redirect from an `https` request to another scheme, whatever the host would decide: a host answering `FollowWithAuth` to such a hop sent the next request and its `Authorization` and `Cookie` in clear. The 3xx stays the answer, as for an unsafe method.
- Fixed the connection to a URL whose host is an IPv6 address: it goes to the address, not to its bracketed form.
- Stopped reporting a 101 response reusable, its connection having gone to another protocol.
- Stopped reporting reusable an HTTP/1.0 response carrying Transfer-Encoding, and a response carrying Transfer-Encoding beside Content-Length (RFC 9112 §6.1 and §6.3). A lone `identity` coding still counts as none.
- Fixed a chunk about the size of the host's read buffer failing with `BufferFull`: only its last byte waits for its CRLF.
- Redacted the userinfo and the query values of the URL in the `Debug` of `HttpRedirect` and `HttpWellKnownOutput`, and of a `Location` header in a request or a response (so the exchange's trace line): a server may put a password or a token there.
- Redacted the base URL in the `Display` and `Debug` of `HttpUrlBuildError::InvalidBaseUrl` and `HttpWellKnownError::InvalidBaseUrl`: a base URL that does not parse shows as `HttpUrlLog` shows it, so a password in it stays out of the message.

## [0.9.0] - 2026-11-21

### Changed

- **BREAKING**: Renamed the `client` feature, which gated the blocking client, to `std`.

  A consumer naming it moves to the new name:

  ```toml
  # before
  io-http = { version = "0.8", default-features = false, features = ["client"] }
  # after
  io-http = { version = "0.9", default-features = false, features = ["std"] }
  ```

- **BREAKING**: Changed the `client` feature to gate the coroutines (`coroutine`, `sse`, `rfc8615`, `rfc1945::send`, `rfc9110::send`, `rfc9112::send`, `rfc9112::read_headers`, `rfc9112::chunk` and `rfc9112::chunk_stream`).

  It is on by default and implied by `std` and the TLS features. The vocabulary (request, response, status, headers, challenges, authorization values, URL building) stays compiled under no feature. A consumer turning default features off to drive the coroutines itself adds it:

  ```toml
  # before
  io-http = { version = "0.8", default-features = false }
  # after
  io-http = { version = "0.9", default-features = false, features = ["client"] }
  ```

- **BREAKING**: Changed the TLS features (`rustls-ring`, `rustls-aws`, `native-tls`) to imply `std`.

## [0.8.0] - 2026-11-13

### Changed

- **BREAKING**: Changed the pimalaya-stream dependency to 0.4.

  Its `tls::Tls` moved the trusted certificate from `cert` to `server`, and gained `client`, the certificate presented when the server asks for one (mutual TLS).

## [0.7.0] - 2026-11-13

### Added

- Added `max_line_len` to `sse::frame::SseFrameParser`, 64 KiB by default.
- Added `max_event_len` to `sse::frame::SseFrameParser`, 1 MiB by default.
- Added `sse::frame::SseFrameParserError`.
- Added the event stream parser to the `response` fuzz target.
- Added a split against whole comparison to the `response` fuzz target.
- Added the challenge parser to the `response` fuzz target.
- Added `rfc9110::status::HttpStatusCode::is_informational`.
- Added `rfc9110::request::HttpRequestError`.
- Added `rfc3986::path::http_url_build`.

  It appends path segments to a base URL, each percent-encoded on its own, and refuses an empty segment, a dot segment and a segment holding a tab or a line break.

- Added `max_trailers_len` to `rfc9112::chunk::Http11ChunksRead`, 64 KiB by default.
- Added `max_trailers_len` to `rfc9112::chunk_stream::Http11ChunksReadStream`, 64 KiB by default.
- Added `rfc9112::read_headers::HTTP11_MAX_INTERIM_RESPONSES`.

### Changed

- **BREAKING**: Changed `sse::frame::SseFrameParser` to fail with `LineTooLarge` and `EventTooLarge`.

  Its `Return` is now `Result<Infallible, SseFrameParserError>` instead of `Infallible`.

- **BREAKING**: Changed `client::HttpClientError` to fail with `SseFrameParser`.
- **BREAKING**: Changed `rfc9112::chunk::Http11ChunksReadError` to fail with `InvalidChunkTerminator` and `TrailersTooLarge`.
- **BREAKING**: Changed `rfc9112::chunk_stream::Http11ChunksReadStreamError` to fail with `InvalidChunkTerminator` and `TrailersTooLarge`.
- **BREAKING**: Changed `rfc9112::send::Http11SendError` to fail with `UnsupportedTransferCoding`, `TooManyInterimResponses` and `InvalidRequest`.

  A final transfer coding other than `chunked` fails the exchange, a lone `identity` is ignored. Codings before `chunked` stay applied to the body.

- **BREAKING**: Changed `rfc1945::send::Http10SendError` to fail with `TooManyInterimResponses` and `InvalidRequest`.
- **BREAKING**: Changed `rfc9112::read_headers::Http11HeadersReadError` to fail with `TooManyInterimResponses`.
- **BREAKING**: Changed `HttpRequest::to_http_10_vec` and `HttpRequest::to_http_11_vec` to return a `Result`.

  They fail with `HttpRequestError` on a method or a header name that is not a token, a header value holding CR, LF or NUL, and a `Transfer-Encoding` header.

- Changed `rfc9112::read_headers::Http11HeadersRead` to skip up to 8 interim 1xx responses, 101 excepted.
- Changed HTTP/1.0 responses to be kept alive only on the `keep-alive` connection option.
- Changed the debug output of `rfc9110::response::HttpResponse` to print the body as its length.
- Changed the debug output of `rfc9110::request::HttpRequest` to hide the userinfo and the query values of its URL.

### Removed

- **BREAKING**: Removed the `Display` implementation of `rfc6750::bearer::HttpAuthBearer`.

  It wrote the raw token. Use `to_authorization` or `expose_secret`.

### Fixed

- Fixed sensitive response header values being written to the trace log.

  The head reader now logs the response through its redacting debug output.

- Fixed a quoted challenge parameter holding a space starting a new challenge.

  `rfc9110::challenge::HttpChallenge::parse_all` also accepts blanks around the equal sign.

- Fixed a fixed-length or single-chunk body peaking at three times its size in memory.
- Fixed the response head being parsed again at each read.

- Fixed event stream lines and events being buffered without bound.

  A server exceeding a limit now fails the parser, and ends `client::SseStream` with the error.

- Fixed a method, a header name or a header value adding lines to the request.

  `Http10Send` and `Http11Send` fail their first resume with `InvalidRequest`, before any write.

- Fixed chunk data being accepted without its CRLF.
- Fixed trailer fields being left unread after a chunked body.

  They are read and dropped, so they no longer start the next response of a reused connection.

- Fixed interim 1xx responses being returned as the final response.
- Fixed replies to HEAD requests waiting for a body.
- Fixed `chunked` being missed as the last of several transfer codings.
- Fixed `close` being missed among several connection options.
- Fixed `keep_alive` being true after a body read to EOF.
- Fixed conflicting content length values being accepted.

  They fail with `InvalidContentLength`. Repeated identical values are accepted.

- Fixed response heads over 64 headers failing to parse.

  The head size limit is now the only limit on the number of headers.

## [0.6.0] - 2026-11-03

### Added

- Added `max_headers_len` and `max_body_len` to `rfc1945::send::Http10Send` and `rfc9112::send::Http11Send`.

  They default to `rfc9112::read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN` (64 KiB) and `rfc9110::send::HTTP_DEFAULT_MAX_BODY_LEN` (256 MiB).

- Added `max_len` to `rfc9112::read_headers::Http11HeadersRead`, 64 KiB by default.
- Added `max_body_len` to `rfc9112::chunk::Http11ChunksRead`, 256 MiB by default.
- Added `max_chunk_len` to `rfc9112::chunk_stream::Http11ChunksReadStream`, 256 MiB by default.
- Added a `response` fuzz target, run from the `fuzz` devShell.

### Changed

- **BREAKING**: Changed `rfc1945::send::Http10SendError` and `rfc9112::send::Http11SendError` to fail with `HeadersTooLarge` and `BodyTooLarge`.
- **BREAKING**: Changed `rfc9112::read_headers::Http11HeadersReadError` to fail with `TooLarge`.
- **BREAKING**: Changed `rfc9112::chunk::Http11ChunksReadError` to fail with `Eof`, `ChunkLineTooLarge` and `BodyTooLarge`.
- **BREAKING**: Changed `rfc9112::chunk_stream::Http11ChunksReadStreamError` to fail with `Eof`, `ChunkLineTooLarge` and `ChunkTooLarge`.
- **BREAKING**: Changed the base64 dependency to [base64-codec](https://crates.io/crates/base64-codec).

  `rfc7617::basic::HttpAuthBasicError::InvalidBase64` carries no error any more. `HttpAuthBasic::from_authorization` now accepts missing padding, non-zero trailing bits and blanks, and still refuses any other byte outside the alphabet.

- Changed the minimum Rust version to 1.89.

- Changed `sse::frame::SseFrameParser` to read buffered lines in place.

  Each line is found in one pass and consumed bytes are dropped once a resume, so a resume carrying many events or a long line runs up to 6 times faster.

- Changed `rfc9112::chunk::Http11ChunksRead` and `rfc9112::chunk_stream::Http11ChunksReadStream` to read buffered chunks in place.

  Consumed bytes are dropped once a resume instead of once a chunk, up to 8 times faster on small chunks.

### Removed

- Removed the `memchr` dependency.

### Fixed

- Fixed a chunk size near `usize::MAX` panicking the chunk readers.

  A hostile server could crash the client with `FFFFFFFFFFFFFFFF`. It now fails the exchange.

- Fixed response heads, bodies and chunk size lines being buffered without bound.

  A server exceeding a limit now fails the exchange with one of the `*TooLarge` errors.

- Fixed the send and chunk coroutines waiting forever on a connection closed mid-body.

  They now fail with `Eof`.

- Fixed `Content-Length` and chunk sizes accepting a leading `+`.
- Fixed `sse::frame::SseFrameParser` stripping a byte order mark after the first line.

## [0.5.0] - 2026-08-15

### Changed

- Bumped pimalaya-stream to 0.3, whose `Read` and `Write` retry a stream reporting it is not ready. **Behaviour change.**

  A blocking socket is not supposed to report `EAGAIN`, yet callers saw one surface mid-exchange and end the exchange with a bare `Resource temporarily unavailable (os error 35)`, macOS especially and the more readily the longer the exchange ran. The transport now retries such a failure for a minute before giving up with a `TimedOut` naming the budget, and arms a socket read deadline at connect time so a server going silent on a healthy connection stops blocking the caller forever.

  Its `StreamStd` is renamed `stream::Stream` and its connects take a per-transport options struct, which is what `HttpClientStd::connect` now calls. The `Tls` type that method takes comes from that version too, so a consumer must move with it.

## [0.4.0] - 2026-08-15

### Added

- Added the `client::HttpClient` and `client::HttpClientAsync` traits, turning the coroutines every client drives identically into defaulted methods.

  Two pumps are required rather than one: `run` for the plain read/write coroutines, `run_send` for the request ones, whose `HttpSendYield::WantsRedirect` is a policy the implementor owns. The async trait returns `impl Future<..> + Send` so its defaults survive `tokio::spawn`; the blocking one carries no `Send` bound, leaving room for a thread-affine client such as a JNI bridge.

- Added the tokio client example, implementing `HttpClientAsync` over a tokio socket and tokio-rustls.

### Changed

- Moved `run`, `send` and `send_http10` off `HttpClientStd` onto the `HttpClient` trait. **Breaking.**

  Callers add `use io_http::client::HttpClient;`. `send_streaming` stays inherent, since consuming the client for an `SseStream` iterator is a runtime-specific choice.

- Renamed `client::HttpClientStdError` to `client::HttpClientError` and gave it a `Transport` variant. **Breaking.**

  It is the error type of both traits now, and `Transport` boxes an error for implementors whose I/O is not `std::io::Error`.

- Bumped pimalaya-stream to 0.2, which drops its SASL module. The `Tls` type `HttpClientStd::connect` takes comes from that version.
- Bumped base64 to 0.23.
- Raised the minimum supported Rust version from 1.87 to 1.88.

## [0.3.0] - 2026-07-15

### Changed

- Renamed the verb-first coroutines to the target-first naming convention: `Http11ReadHeaders` is now `Http11HeadersRead`, `Http11ReadChunks` is now `Http11ChunksRead` and `Http11ReadChunksStream` is now `Http11ChunksReadStream`, their `Error`/`Output`/`Yield` companions along.
- Prefixed the header name constants with `HTTP_` (`HTTP_HOST`, `HTTP_AUTHORIZATION`, `HTTP_SENSITIVE_HEADERS`, ...); moved challenge parsing onto `HttpChallenge::parse_all` (was the free `parse_challenges`) and the default ALPN onto `HttpClientStd::default_alpn` (was the free `default_alpn`); the character constants module is no longer public.
- Aligned logging with the Pimalaya guidelines: send coroutines log their request preparation as a debug plus a data trace, body-reading state changes were promoted from trace to debug, and the SSE parser no longer logs at the top of every resume.
- Bumped pimalaya-stream to 0.1.

## [0.2.0] - 2026-07-13

### Added

- Added the rfc9110 challenge module: `parse_challenges` turns a `WWW-Authenticate` header value into its `HttpChallenge` list (lowercased scheme, auth parameters unquoted with quoted-comma and escape handling, `token68` blobs skipped), `HttpChallenge::param` looks parameters up case-insensitively, and `HttpResponse::challenges` gathers every `WWW-Authenticate` header of a response. This is the shared primitive behind io-pim-discovery's authentication probe (scheme discovery, PACC §5.4.2) and its RFC 9728 `resource_metadata` extraction, which previously each parsed the header themselves.

### Fixed

- Generated a `Host` header from the request URL in the HTTP/1.1 serialiser when the caller did not set one.

  RFC 9112 §3.2 requires `Host` on every HTTP/1.1 request, and servers commonly answer 400 without it (nginx does), which silently broke the RFC 8615 `.well-known` probe: posteo.net's carddav redirect was never seen and discovery fell back to the bare origin. The generated value keeps a non-default port and callers that set `Host` themselves (io-webdav) are untouched.

### Changed

- Renamed `BasicCredentials` to `HttpAuthBasic` and `BearerToken` to `HttpAuthBearer`.

  The credential types now carry the crate's `Http*` prefix so they read clearly when wrapped by higher-level crates (e.g. io-webdav's `WebdavAuth::Basic(HttpAuthBasic)`). The module paths (`rfc7617::basic`, `rfc6750::bearer`) and the `new` / `to_authorization` / `from_authorization` API are unchanged.

- Renamed the remaining public types that were missing the crate prefix: `StatusCode` to `HttpStatusCode`, `BasicError` to `HttpAuthBasicError`, `BearerError` to `HttpAuthBearerError`, and the RFC 8615 `WellKnown` / `WellKnownOutput` / `WellKnownError` coroutine types to `Http11WellKnown` / `Http11WellKnownOutput` / `Http11WellKnownError`.

  Every public type now carries the `Http` prefix (or `Http11` for HTTP/1.1-specific machinery): the auth error enums line up with their companion `HttpAuthBasic` / `HttpAuthBearer` structs, and `Http11WellKnown` reflects that it wraps `Http11Send`. The `Sse*` parser family keeps its own deliberate namespace. RFC module paths and the public API are otherwise unchanged.

- Replaced the per-iteration `State` trace dump with a descriptive `trace!` line emitted on each state transition, and dropped the `fmt::Display` impls on the private `State` enums.

  Send and chunked-body coroutines now log a readable line when they advance (e.g. "looking for body of length 42", "reading chunked body", "reading chunk of 6 bytes") instead of printing the state name on every `resume`. Messages no longer carry a protocol prefix, since the `log` target already records it.

## [0.1.1] - 2026-06-03

### Fixed

- Removed the `doc_auto_cfg` nightly feature gate from `lib.rs`. It was removed from rustc in 1.92.0 (merged into `doc_cfg`) and broke the docs.rs build for v0.1.0.

## [0.1.0] - 2026-06-03

### Added

- Added the `HttpCoroutine` trait mirroring `core::ops::Coroutine`.

  Composed of `Yield` and `Return` associated types and a two-variant `HttpCoroutineState<Y, R>` (`Yielded(Y)` and `Complete(R)`). Standard coroutines pick the shared `HttpYield { WantsRead, WantsWrite(Vec<u8>) }`; redirect-aware and streaming coroutines declare their own `Yield` (`HttpSendYield::WantsRedirect`, `Http11ReadChunksStreamYield::Frame`, `SseFrameParserYield::Frame`).

- Added the `http_try!` macro: coroutine equivalent of `?`.

  Advances one inner resume step, re-yields intermediate `Yielded(y)` (via `Into`), and short-circuits on `Complete(Err(_))`.

- Added I/O-free HTTP/1.0 request-response coroutine following RFC 1945.

  Same shape as `Http11Send` but without chunked transfer coding; connections close after each response unless the server returns `Connection: keep-alive`.

- Added I/O-free HTTP/1.1 request-response coroutine following RFC 9112.

  Serialises the request, drives the head parse via `Http11ReadHeaders`, then selects a body strategy from the response headers: chunked, content-length, or read-to-EOF. Surfaces `HttpSendYield::WantsRedirect` on 3xx responses with a parseable `Location`.

- Added I/O-free HTTP/1.X response-head parser following RFC 9112 §6.

  Extracted from `Http11Send` so downstream consumers can drive the response-head parse standalone. Both send coroutines and `HttpClientStd::send_streaming` delegate to it.

- Added I/O-free HTTP/1.1 chunked-transfer body decoder following RFC 9112 §7.1.

  `Http11ReadChunks` accumulates the whole body into a single `Vec<u8>`; `Http11ReadChunksStream` yields each decoded chunk as soon as its body bytes are available (suitable for SSE and other long-lived streaming responses).

- Added I/O-free Server-Sent Events frame parser following the W3C HTML Living Standard.

  `SseFrameParser` + `SseFrame` in `sse::frame`. Line-oriented and infallible (`Return = Infallible`); driver stops resuming when the underlying body stream closes.

- Added I/O-free `.well-known` URI discovery coroutine following RFC 8615.

  Wraps `Http11Send` and surfaces the resolved redirect URL as part of the terminal output.

- Added HTTP Basic credential helper following RFC 7617.

  `BasicCredentials::new(username, password)` + `to_authorization()` / `from_authorization()`. Password stored as `SecretString` (redacted in `Debug`, zeroed on drop).

- Added HTTP Bearer credential helper following RFC 6750.

  `BearerToken::new(token)` + `to_authorization()` / `from_authorization()`. Token stored as `SecretString`.

- Added the `client` cargo feature enabling `HttpClientStd::new(stream)`.

  Blocking light client wrapping any `Read + Write + Send` stream and exposing `send` (HTTP/1.1) / `send_http10` / `send_streaming` (SSE) / `run` (generic coroutine driver).

- Added `HttpClientStd::send_streaming(self, request) -> SseStream`.

  Consumes the client, sends the request, requires `Transfer-Encoding: chunked`, and returns a long-lived iterator of decoded `SseFrame` events. Pre-read body bytes are forwarded automatically.

- Added the `rustls-ring` cargo feature (default) enabling `HttpClientStd::connect(url, tls)`.

  Opens `http://` (plain TCP) or `https://` (implicit TLS) via [pimalaya/stream](https://github.com/pimalaya/stream) with rustls + ring crypto provider.

- Added the `rustls-aws` cargo feature.

  Same full client as `rustls-ring` but with the aws-lc-rs crypto provider.

- Added the `native-tls` cargo feature.

  Same full client backed by the platform's `native-tls` implementation.

- Added the `vendored` cargo feature.

  Compiles the underlying TLS dependencies in vendored mode (forwarded to `pimalaya-stream/vendored`).

### Changed

- Organised source into RFC-numbered folders (`rfc1945/`, `rfc6750/`, `rfc7617/`, `rfc8615/`, `rfc9110/`, `rfc9112/`).

- Normalised error messages to the uniform `"<protocol> <verb> failed: <detail>"` pattern across every coroutine error enum.

- Replaced every per-coroutine `*Result` enum with `HttpCoroutineState<Y, R>`; per-coroutine `Output` structs (`HttpSendOutput`, `Http11ReadChunksOutput`, `Http11ReadHeadersOutput`, `WellKnownOutput`) hold the previous `Ok { … }` fields. Shared `HttpSendOutput` and `HttpSendYield` moved to `rfc9110::send`, reused by both `Http10Send` and `Http11Send`.

- Each per-coroutine private `State` enum now implements `fmt::Display`; resume bodies emit a single `trace!("<proto> <verb>: {state}")` per iteration in place of the previous scattered per-branch traces.

- Tightened inline documentation across all modules: concise module headers with markdown RFC footnote links, one-line `///` per public type, struct-level coroutine examples moved up to module headers.

## [0.0.3] - 2025-10-24

### Added

- Add missing deny.toml

### Changed

- Bump dependencies

### Fixed

- Handle 204 response status code

## [0.0.2] - 2025-08-04

### Changed

- Clean the whole lib
- Release v0.0.2

## [0.0.1] - 2025-06-04

### Added

- Init HTTP 1.1 module with send coroutine

[unreleased]: https://github.com/pimalaya/io-http/compare/v0.9.0..HEAD
[0.9.0]: https://github.com/pimalaya/io-http/compare/v0.8.0..v0.9.0
[0.8.0]: https://github.com/pimalaya/io-http/compare/v0.7.0..v0.8.0
[0.7.0]: https://github.com/pimalaya/io-http/compare/v0.6.0..v0.7.0
[0.6.0]: https://github.com/pimalaya/io-http/compare/v0.5.0..v0.6.0
[0.5.0]: https://github.com/pimalaya/io-http/compare/v0.4.0..v0.5.0
[0.4.0]: https://github.com/pimalaya/io-http/compare/v0.3.0..v0.4.0
[0.3.0]: https://github.com/pimalaya/io-http/compare/v0.2.0..v0.3.0
[0.2.0]: https://github.com/pimalaya/io-http/compare/v0.1.1..v0.2.0
[0.1.1]: https://github.com/pimalaya/io-http/compare/v0.1.0..v0.1.1
[0.1.0]: https://github.com/pimalaya/io-http/compare/v0.0.3..v0.1.0
[0.0.3]: https://github.com/pimalaya/io-http/compare/v0.0.2..v0.0.3
[0.0.2]: https://github.com/pimalaya/io-http/compare/v0.0.1..v0.0.2
[0.0.1]: https://github.com/pimalaya/io-http/compare/root..v0.0.1
