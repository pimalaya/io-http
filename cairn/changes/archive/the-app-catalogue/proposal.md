---
cairn: change
id: the-app-catalogue
status: landed
created: 2026-12-09
---

# The app catalogue, io-http's line

## Why

io-free's change the-app-catalogue (io-free cairn/changes/the-app-catalogue, owner rulings of 2026-12-09) moves the proxy decision into the net module's coroutine of io-free-hosts, and the handshakes to the protocol level: SOCKS5 to a new crate io-socks, HTTP `CONNECT` into io-http, on its own head reader and `HttpAuthBasic`. io-proxy is retired (io-proxy cairn/changes/retired-for-io-socks). The net module serves every application, so the handshake it calls must not pull `url` (about 25 crates, idna and icu among them) into each of them, while `url` sits under ten modules of io-http today. Libraries also stop shipping std clients: each extends io-free's `Run` instead.

io-http was still on io-free's paths before modules-by-concern and named-request-params, and before the out-of-step rule went per stream (io-free 17b1daf).

## What

First half, this pass:

- Port onto io-free master: `NetProfile` and `NetEndpoint` from `net::connect`, `NetTlsUpgrade` from `net::tls`, hosts reading `NetReadParams` and `NetWriteParams` by name. No behaviour of io-http changes: a run dropped mid-exchange marks the streams it touched, and the layer already closes such a connection at its next call, the one request io-free never refuses on a marked stream.
- `rfc9112::connect::http11_connect` and `Http11ConnectError`, moved from io-proxy 6d05b53 (`http::connect::http_connect`, `HttpConnectError`). The method is RFC 9110's, but the request line in authority form and the head reader are HTTP/1.1's (RFC 9112 §3.2.3), and io-http names an item tied to a wire format `Http11`, as `http11_headers_read` and `http11_send`. Bound by `Yields<NetRead> + Yields<NetWrite>` on a stream the caller opened to the proxy; the head bound is `HTTP_DEFAULT_MAX_HEADERS_LEN` (64 KiB, io-proxy's private `MAX_HEAD_SIZE` had the same value), and the bytes past the head stay unread.
- Two features below `client`, each pulling a crate (GUIDELINES crate-003): `connect` (io-free) gates the head reader, the response builder it needs and `http11_connect`; `url` (url) gates what holds a `Url`: `HttpRequest`, the HTTP/1.0 and HTTP/1.1 serialisers and `http_url_build`. `client` implies both, so every crate asking `client` or `std` builds as before; `serde` implies `url`, the query appending to a `Url`. The modules already behind `client` keep that single gate. Without `url`, `HttpUrlLog` parses no URL: a reference that is not a path is redacted whole, never shown.
- The default features stay `["client", "std"]`.
- io-proxy's scripted tests moved to tests/connect.rs, its live ones to tests/proxy.rs with tests/proxy.sh (3proxy HTTP only), run by CI as io-proxy's were; a feature matrix in CI.

Second half, once io-free's phase 2 lands: client/std.rs and the pimalaya-stream dependency removed, `HttpRun` and `HttpRunAsync` generated with io-free's extension-trait macro, the git pin moved to io-free master holding 17b1daf.

Second half, as it landed (io-free master dabf772):

- `HttpRun` and `HttpRunAsync` are bound by io-free's `NetIo`, not by an io-http capability trait: the commands run the layer and the HTTP/1.0 exchange over the network requests, which is all they ask. The session value passed from command to command is the `HttpLayer` itself, already a no_std value holding the connections, lent as `&mut`. Commands: `http_send(layer, request)`, `http_send_with(layer, params)`, `http10_send(params)`, `http_sse_open`, `http_sse_read`, `http_sse_close`, `http_connections_close(layer)`.
- The event stream held the client; it becomes `client::sse::SseStream`, a value with `open`, `read` and `close` coroutines over a lent layer, and loses its `Iterator`. `HttpClientError` loses `Transport` and `Http11Send`, which nothing in io-http produces any more.
- The read deadline (`HTTP_READ_TIMEOUT`, `read_timeout`) and the `Debug` hiding the host's settings go with the client: deadlines and TLS belong to the net module's view.
- io-free's out-of-step mark per stream reaches the layer in one case the first half missed: a run dropped after it reused an idle connection leaves that connection marked in the pool. With the probe on, the probe's refused read already finds it closed; with the probe off, the refused write of a non-safe request failed with the refusal. The layer now reopens on a `NetOutOfStep` refusal whatever the method, nothing having been written.
- io-http never depends on io-free-hosts, not even for tests (io-free-hosts depends on io-http for `http11_connect`, and a dev cycle builds two io-http): the tests run the commands on test catalogues over a scripted net module, and the two examples using the client write their own net module (blocking with rustls, tokio with tokio-rustls).

## Consumers

- The API crates (io-jmap, io-webdav, io-msgraph, io-gmail, io-gcal, io-gpeople, io-gtasks, io-oauth, io-pim-discovery) ask `client` (or `std`), which keeps `url`: no change for them. Checked against this tree with `--no-default-features` and with `client`: their io-http use compiles; io-msgraph and io-pim-discovery fail only on io-free paths of their own (`net::NetProfile`, `net::NetConnect`), the re-pin pass's.
- A crate building io-http with `default-features = false` and no feature loses `HttpRequest`, its serialisers and `http_url_build`: none in the family does.
- io-free-hosts' net module depends on io-http with `default-features = false, features = ["connect"]` and calls `http11_connect`.
- Second half: every API crate's manifest names `io-http/std` in its own `std` feature, and Cargo refuses to resolve a dependency feature that no longer exists whatever features are asked, so each crate fails to resolve until its own pass drops that entry with its std client; io-oauth's does the same to io-webdav and the four Google crates through their git dependency on it. With the entry dropped (checked on copies, `--lib --no-default-features --features client`, io-oauth patched to its copy), io-jmap, io-webdav, io-gmail, io-gcal, io-gpeople, io-gtasks and io-oauth compile against this tree; io-msgraph and io-pim-discovery still fail only on their own io-free paths. Their tests need their pimalaya-stream dev-dependency, whose io-proxy does not build on io-free master: their own pass. None names `HttpClientError::Transport`, `Http11Send` or `client::IO`; io-jmap, io-msgraph and io-gmail import `HTTP_READ_TIMEOUT` in their std-gated connect module only.
