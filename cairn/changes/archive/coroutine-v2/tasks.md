---
cairn: tasks
change: coroutine-v2
---

## A. Read and snapshot

- [x] Read io-free cairn/spec (vocabulary, driver, requests, buffers), src/io.rs, src/vocab.rs, src/forward.rs, src/net.rs; io-imap's port (src/coroutine.rs, src/client.rs, src/coroutine/script.rs, src/rfc3501/fetch_stream.rs, its change report); io-jmap's send.rs and event source
- [x] Snapshot master: 227 tests (125 unit, 4 alloc, 1 log, 22 rfc1945, 60 rfc9112, 10 sse, 5 doc), clippy clean
- [x] Create cairn/ (spec, changes, log, AGENTS.md, verify.sh), the spec written for the crate after this change

## B. Core

- [x] `http11_headers_read`, `http11_chunks_read`, `Http11ChunksReadStream::next` as `async fn`s framing in the host's read buffer
- [x] The body reader shared by every framing (src/rfc9112/body.rs), the body moved out once
- [x] `http11_send` and `http10_send` with `HttpSendOptions`; `HttpRedirect::from_response`
- [x] `HttpSend`, the streaming requests and the `Http` vocabulary (src/coroutine.rs), `Forward` and `NetFallible` for each

## C. The layer and the other coroutines

- [x] `HttpLayer`, `http_layer`, `HttpLayer::answer` (src/layer.rs): one connection per origin, probe before reuse, close on refusal or failure, interrupted connections closed at the next exchange
- [x] `http_well_known` over `HttpSend`
- [x] `SseFrameParser::feed` and `next_frame`

## D. Clients, tests, docs

- [x] `HttpClient`/`HttpClientAsync` with `run` over `Http`, `send` and `send_with` default methods
- [x] `HttpClientStd` on `NetHost` with `HTTP_READ_TIMEOUT`, `send_http10`, `send_streaming` and `SseStream` through the layer
- [x] TLS features removed; io-free and pimalaya-stream by git pins, deny.toml allowing them
- [x] Every test of master kept under its name: unit tests on src/script.rs, integration tests on tests/script/mod.rs, tests/sse.rs on a loopback server
- [x] Tests for the new risks: tests in src/layer.rs (reuse, server close, refused reuse, bytes past a response, origins and profiles, redirect, invalid request, failure, interruption, streams), src/coroutine.rs (forwarding, host failure), tests/layer.rs (a real `NetHost`), tests/client.rs (reuse, read deadline, HTTP/1.0), tests/alloc.rs (`layer_body_held_once`, `streamed_body_never_held_whole`)
- [x] Examples ported: std_http10, std_http11, tokio_http11, tokio_client (the layer over tokio sockets, `HttpClientAsync`)
- [x] Fuzz target on the new coroutines, its chunk oracle comparing bytes (pieces follow the reads); corpus replayed, 1.4 million runs clean
- [x] CHANGELOG, README, lib.rs header

## Notes on master's tests

- Kept, all 227. Their assertions on yields became assertions on outputs: `WantsWrite` bytes are the host's written bytes, `WantsRead` is a second scripted read, `remaining` is the host's unread bytes, `WantsRedirect` is `HttpRedirect::from_response` on the returned 3xx. `incomplete_head_wants_read` checks the head completes on a second read; the doc example of src/rfc9112/send.rs moved lines.

## Left for the controller and the owner

- [x] Fresh review per area (exchange, chunked, layer, client), without this change's conclusions: two reviewers, 2026-12-05, fixes below
- [ ] The nine API crates' ports onto `Yields<HttpSend>` (report notes per crate)
- [x] pimalaya-stream: `NetHost::read` with a zero timeout reads without blocking (its change zero-timeout-read); the layer asks a zero timeout
- [x] pimalaya-stream: `NetHost` connect and write timeouts (its change connect-and-write-deadlines); `HttpClientStd` sets `read_timeout` as both on each request, so the connect, the TLS handshake and writes are bounded too: tests/client.rs `send_fails_on_a_silent_tls_server_at_the_read_timeout` (reviewer B's `review_read_timeout_misses_the_tls_handshake`, ported) and `send_fails_on_a_server_not_reading_at_the_read_timeout`, both failing on the code before (still blocked 2 s past a 100 ms read timeout, checked on 2026-12-06)
- [x] Retrying an idempotent request whose reused connection failed before any response byte (review fix 8)
- [x] Fold the delta into the spec (already written as current), log, archive

## Fresh review fixes, 2026-12-05

Each fix starts with a regression test seen failing on the code before it (reviewers' proofs ported under positive names).

- [x] 1. A 101 is never reusable (`HttpResponse::keep_alive`, read by the HTTP/1.1 head and `http10_send`): tests/rfc9112.rs and tests/rfc1945.rs `switching_protocols_never_reusable` (reviewer A's `switching_protocols_reported_reusable`)
- [x] 2. A chunk the size of a buffer that never grows completes: the decoder keeps back only the last byte of a chunk until its CRLF is checked. tests/rfc9112.rs `chunk_the_size_of_the_buffer_completes`, `streamed_chunk_the_size_of_the_buffer_completes` (reviewer A's `*_fails`), unit tests `chunk_as_large_as_a_fixed_buffer_completes` and `chunk_filling_a_fixed_buffer_comes_in_pieces`; both scripted hosts run with a fixed buffer (`exchange_fixed` in src/script.rs, `HostOptions::fixed_buffer` in tests/script/mod.rs)
- [x] 3. An HTTP/1.0 response carrying Transfer-Encoding, and one carrying Transfer-Encoding beside Content-Length, are not reusable (a lone `identity` counts as none, master's `body_content_length_on_lone_identity_transfer_coding` kept): tests/rfc9112.rs `http10_transfer_encoding_never_reusable` (reviewer A's `http10_transfer_encoding_reported_reusable`), `transfer_encoding_beside_content_length_never_reusable`, tests/rfc1945.rs `transfer_encoding_never_reusable`
- [x] 4. `HttpRedirect::from_response` takes 301, 302, 303, 307 and 308 only: tests/rfc9112.rs `redirect_only_from_redirect_statuses` (reviewer A's `redirect_from_304`)
- [x] 5. Guard: a 4 MiB request body goes in writes of at most `WRITE_CHUNK`, never copied whole, the host dropping each write: tests/alloc.rs `request_written_in_chunks_never_copied_whole` (passes before and after: a guard, not a fix)
- [x] 6. A dropped exchange leaves no connection: the layer records lent handles (`busy`) and closes those still lent at the next call or at `close`; a stale handle stays listed until its close is answered. `dropped_send_closes_its_connection_at_the_next`, `dropped_send_closes_its_connection_at_close` (reviewer B's `review_dropped_send_leaks_its_connection`)
- [x] 7. The probe asks a zero timeout (`HTTP_LAYER_PROBE_TIMEOUT`, io-free's contract of 2026-12-05), `HttpLayer::probe` turns it off: `reuse_probe_asks_a_zero_timeout`, `without_the_probe_a_closed_connection_is_found_by_its_request`; reviewer B's `review_probe_cost` measured 2.13 ms per reused request before, 34 µs after, against the local io-free and pimalaya-stream
- [x] 8. A reused connection lost before any byte of its response, for an idempotent method, is retried once on a new connection (send and stream open): tests/client.rs `reused_connection_lost_is_retried` (reviewer B's `review_reused_connection_lost_is_not_retried`), layer tests `reused_connection_lost_before_the_response_is_retried`, `reused_connection_reset_before_the_response_is_retried`, `reused_connection_failing_the_write_is_retried`, `stream_on_a_lost_reused_connection_is_retried`, `post_on_a_lost_reused_connection_is_not_retried`, `reused_connection_lost_after_the_first_response_byte_is_not_retried`, `fresh_connection_lost_is_not_retried`, `retry_lost_too_is_not_retried_again`
- [x] 9. `HttpSendError::Connect` for a failure before any request byte (connect, implicit TLS handshake, the reconnect after the probe or for a retry, `send_http10`'s connect): tests/client.rs `refused_and_lost_connections_differ` (reviewer B's `review_refused_and_lost_look_alike`), layer tests `refused_connection_fails_with_connect`, `reconnect_after_the_probe_fails_with_connect`, `retry_failing_to_connect_fails_with_connect`

## Review findings left for the owner

- [ ] An `http_group!` and a layer generic over a vocabulary embedding it. Trigger: a coroutine asking HTTP and other requests (io-pim-discovery's DNS plus `.well-known`, io-gmail's clock).
- [ ] `HttpSendParams` takes the request by value with no way to get it back. Trigger: a re-send after a 307/308 or a 401 refresh, which clones it today.
- [ ] The idle pool is unbounded, with no eviction and no `Drop`. Trigger: an application talking to many origins, or dropping a layer with connections open.
- [ ] Streams are never reclaimed when their coroutine bails out. Trigger: a coroutine returning early with a stream open, its connection held until `close`.
- [ ] No per-request read deadline. Trigger: an event stream with pings past 60 s, which must raise the client-wide `read_timeout`.
- [ ] What an interrupted close means: io-free does not say; the layer closes such handles again. Trigger: a host whose close can be interrupted and then answers a second close with an error.
- [ ] A TLS record split across the probe window is held inside rustls, the probe finding the connection alive. Trigger: a server sending a late byte as the probe reads.
- [ ] `SseStream::next_frame` gives `Err(UnexpectedEof)` instead of `None` on a TLS close without close_notify. Trigger: a server ending an event stream by dropping its TLS connection.
- [ ] Pooling ignores a request's own `Connection: close`. Trigger: a caller asking the server to close, the layer still probing and reusing.
- [ ] `alpn` accepts `h2` unchecked. Trigger: a caller offering `h2`, a server picking it, and the layer speaking HTTP/1.1 on it.
- [ ] `max_headers_len` above the read buffer's limit gives `BufferFull`. Trigger: a head limit raised past the host's buffer.
- [ ] `send_http10` always uses the default profile and maps errors differently (`HttpClientError::Http10Send`, its connect now `Connect`). Trigger: an HTTP/1.0 request needing another profile, or a caller matching errors across both versions.
- [ ] `next_stream` wraps. Trigger: 2^32 streams in one layer, an old stream number answering a new one.
- [ ] Chunk-size parsing accepts a leading space and `chunked, chunked`. Trigger: a strict-parsing audit (request smuggling class).
