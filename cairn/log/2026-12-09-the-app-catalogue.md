---
cairn: log
change: the-app-catalogue
landed: 2026-12-09
---

# The app catalogue, first half

First half of io-http's line in io-free's the-app-catalogue (phase 4); the change stays active for the second half (client/std.rs and pimalaya-stream removed, `HttpRun` and `HttpRunAsync` generated).

io-http follows io-free master as of 17b1daf: `NetProfile` and `NetEndpoint` come from `io_free::net::connect`, `NetTlsUpgrade` from `io_free::net::tls`, and the scripted host, the examples, the fuzz target and the send docs read `NetReadParams` and `NetWriteParams` by name. The out-of-step mark per stream changes nothing io-http does: the layer already closes a connection left by a dropped exchange at its next call, and a close is never refused. The manifest keeps its git pin on io-free master; the lockfile still holds 840cad1 until 17b1daf is pushed, and the builds ran against a snapshot of 17b1daf, with local snapshots of stream 52145cb and io-proxy 2afd563 for the `std` feature (the pushed stream and io-proxy are on older io-free paths).

`rfc9112::connect::http11_connect` and `Http11ConnectError` moved from io-proxy 6d05b53 (`http_connect`, `HttpConnectError`), renamed for the HTTP/1.1 wire format they are tied to, as `http11_headers_read` is. io-proxy's 17 scripted tests moved to tests/connect.rs with three more (a failed write, a 2xx carrying a `Content-Length`, the error message), its live 3proxy tests to tests/proxy.rs and tests/proxy.sh, run by CI as io-proxy's were, beside a clippy feature matrix.

Two features below `client`: `connect` (io-free) builds the head reader, the response builder and `http11_connect`; `url` gates `HttpRequest`, its serialisers and `http_url_build`. `client` implies both and `serde` implies `url`, so the API crates, which all ask `client` or `std`, build unchanged (checked: io-jmap, io-webdav, io-gmail, io-gcal, io-gpeople, io-gtasks and io-oauth compile against this tree, io-msgraph and io-pim-discovery fail only on io-free paths of their own). A `connect` build depends on base64-codec, httparse, io-free, log and secrecy only. Without `url`, `HttpUrlLog` redacts an absolute URL whole.

Tests: 342 to 363 with all features, 326 to 347 with the defaults, 61 to 39 with none (the `url` modules' tests moved to the `url` set, 61 there), 64 with `connect` alone.

Capabilities moved: connect (new), packaging (new), messages (Debug output redacts secrets).
