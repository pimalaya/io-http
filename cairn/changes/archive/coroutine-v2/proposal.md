---
cairn: change
id: coroutine-v2
status: landed
created: 2026-12-05
---

# io-http on io-free, and the HTTP layer

## Why

io-http has its own coroutine model: an `HttpCoroutine` trait resumed with the bytes read, `HttpYield` and `HttpSendYield` (with `WantsRedirect`), the `http_try!` macro, and an `HttpClient`/`HttpClientAsync` pair with `run` and `run_send`. io-smtp and io-imap moved to io-free on their `coroutine-v2` branches, and the owner ruled on 2026-12-05 (io-free cairn/changes/family-migration, "Owner rulings, 2026-12-05 evening") that every crate makes the full port, that applications are io-free hosts, and, for HTTP (P1), that io-http defines an exchange request `HttpSend` (the request and its `NetProfile` up, an owned response back) and a layer answering it over the network requests with one connection per origin, a redirect coming back as a value, never followed.

Nine API crates embed `Http11Send` today (io-jmap, io-webdav, io-msgraph, io-gmail, io-gcal, io-gpeople, io-gtasks, io-oauth, io-pim-discovery), each naming the same byte yields its own way and handling keep-alive, redirects and the bytes past a response by hand. With `HttpSend`, they ask one request and a host answers HTTP once for all of them.

## What

1. Every coroutine becomes an `async fn` over io-free requests: `http11_send` and `http10_send` (with `HttpSendOptions`), `http11_headers_read`, `http11_chunks_read`, `Http11ChunksReadStream::next`. A response is framed in the host's read buffer: the body moves out as it is read, copied once, and the bytes past it stay there (`remaining` goes). A 3xx is returned like any response; `HttpRedirect::from_response` tells where it points.
2. The exchange request `HttpSend` (`HttpSendParams`: request, profile, body bound; reply `Result<HttpResponse, HttpSendError>`), and the streaming requests `HttpStreamOpen`, `HttpStreamRead`, `HttpStreamClose` for bodies too large to hold or without end (SSE, large downloads), on io-imap's `ImapMessageBodyChunk` precedent but pulled by the coroutine. They form the `Http` vocabulary; each forwards as is (`Forward` through `forward::owned`) and fails with a network error (`NetFallible`).
3. `HttpLayer` and `http_layer`: one connection per origin (scheme, host, port, profile), probed before reuse, reopened when the server closed it or refused reuse, the endpoint (TCP, or TLS with `http/1.1` through ALPN) derived from the URL. `HttpLayer::answer` answers one request for a host writing its own loop; a host with its own HTTP stack answers `HttpSend` itself.
4. The SSE parser has no I/O: it becomes `feed` and `next_frame`. The well-known probe asks `HttpSend`.
5. `HttpClient`/`HttpClientAsync` keep the pair with one `run` over `Http`, every command a default method (owner ruling P5); `HttpClientStd` answers with the layer over pimalaya-stream's `NetHost`, with a read deadline (`HTTP_READ_TIMEOUT`, as io-imap's `IMAP_READ_TIMEOUT`). The TLS features go: the application picks the provider on pimalaya-stream.
6. io-free and pimalaya-stream come through `[patch.crates-io]` git pins on their `coroutine-v2` branches, allowed by deny.toml.

Consumers moved: the nine API crates (their port follows, onto `Yields<HttpSend>` and the streaming requests), carillon (`HttpClientStd::default_alpn` only, kept), and every application driving them, in wave 4.

## Decisions

1. HTTP/1.1 only in the layer: `HttpSend` carries no version. HTTP/1.0 stays a coroutine over the network requests (`http10_send`) and a method of `HttpClientStd`, no longer a command of the trait pair.
2. `HttpSendParams` carries `max_body_len` beside the request and the profile: io-jmap bounds its blob downloads per request today, and the bound must hold before the body is read.
3. Reuse is checked by a probe: a peek, then a read asking `HTTP_LAYER_PROBE_TIMEOUT`, zero, which io-free defines as a read of only what is already there (no timer tick). It finds a connection the server closed, and bytes nobody asked for, before the request is written, which RFC 9112 §9.3.1.1 asks before any retry of a non-idempotent request. A server closing between the probe and the write is the keep-alive race: an idempotent request lost before any byte of its response came is sent again once on a new connection, never another (fresh review, 2026-12-05). `HttpLayer::probe` turns the read off for a host whose reads cannot time out, relying on that retry.
4. A chunked body, whole or streamed, moves out of the host's buffer as the bytes arrive, never a whole chunk held there; only the last byte of a chunk waits for its CRLF, so a chunk as large as the buffer completes.

## Stop criteria

- A test of master dropped without a reason in tasks.md.
- Client code over +15 % of master, the layer apart (capped near 800 lines).
- io-free's allocation rule broken in tests/alloc.rs.
