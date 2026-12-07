---
cairn: change
id: family-rulings-2026-12-07
status: landed
created: 2026-12-07
---

# The family rulings of 2026-12-07

## Why

The owner reviewed io-smtp on 2026-12-07 and ruled for the whole family (io-free cairn/changes/family-migration, section "Owner rulings, 2026-12-07 (io-smtp review)"); io-smtp is the reference. Four of them reach io-http: the test layout, the client split, memchr for the byte searches, and the layout guard.

## What

- Tests (ruling 1): src/ keeps only the unit tests of private items. src/script.rs and tests/script/mod.rs merge into tests/scripted/mod.rs (the strict `script` with its `Step`s, the lenient `exchange`, `exchange_fixed`, `exchange_with`, `run`, `run_with`). Every test going through the public API moves to tests/, grouped by source module (the top level of the file named after it, else a nested module): tests/coroutine.rs (new: the vocabulary, redirects, error chains, the well-known probe), tests/messages.rs (new: RFC 9110 types, the HTTP/1.1 head, bearer, basic, URL building and redaction), tests/layer.rs, tests/rfc1945.rs, tests/rfc9112.rs, tests/sse.rs. Five tests stay in src: `HttpResponseBuilder` (four, src/rfc9110/response.rs) and `UrlDebug` (one, src/rfc3986/redact.rs), both crate-private. A struct literal over private fields (`HttpLayer`, `SseFrameParser`, `Http11ChunksReadStream`) becomes a default plus a field assignment; no item is widened.
- Client split (ruling 3, as io-smtp a148a84): client.rs keeps its header, the `HttpClient` and `HttpClientAsync` traits and `IO`; client/error.rs holds `HttpClientError`; client/std.rs holds `HttpClientStd`, `SseStream`, `HTTP_READ_TIMEOUT` and the pumps. No re-export. Breaking paths: `client::HttpClientError` is `client::error::HttpClientError`, `client::HttpClientStd` is `client::std::HttpClientStd`, `client::SseStream` is `client::std::SseStream`, `client::HTTP_READ_TIMEOUT` is `client::std::HTTP_READ_TIMEOUT`.
- No client/connect.rs and no `connect` feature: io-http has no connect step. `HttpClientStd::new` takes a ready `NetHost`, and the connection per origin is the layer's, whose runtime-free parts already live outside the client (`layer::http_endpoint`, `HttpLayer::default` for the ALPN list). What the std client adds is the pumping, the one-shot HTTP/1.0 connection and the SSE glue, none of it a preparation a tokio client would share before its own pump.
- memchr (ruling 4): src/scan.rs goes. The chunk size and trailer lines find their CRLF with `memchr::memmem::find`, the extension separator with `memchr`; the SSE line end with `memchr2(CR, LF)`, the field colon with `memchr`. `memchr` joins the `client` feature, `default-features = false`.
- Guard (ruling 5): every module opens with `//! # Title`, and the items follow crate-010 (src/coroutine.rs, src/layer.rs, src/rfc9110/{response,send}.rs, src/rfc9112/{body,chunk_stream,read_headers,send}.rs, src/sse/frame.rs, tests/{alloc,coroutine,rfc1945,rfc9112}.rs), so `check-rust-layout.sh` exits 0.

The API crates (io-jmap, io-gmail, io-msgraph, io-gcal, io-gpeople, io-gtasks, io-oauth, io-webdav) import `HttpClientError`, `HttpClientStd` and `HTTP_READ_TIMEOUT` from `client`: they move with the next family step. io-pim-discovery does not use `client`.
