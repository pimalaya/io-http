---
cairn: tasks
change: the-app-catalogue
---

# Tasks

Driven by io-free's the-app-catalogue, phase 4, io-http line.

## First half

- [x] Port onto io-free master (modules by concern, named request params, out of step per stream at 17b1daf): src/layer.rs, src/coroutine.rs, the scripted host, the examples, the fuzz target, the send docs
- [x] src/rfc9112/connect.rs: `http11_connect`, `Http11ConnectError`, from io-proxy 6d05b53, on `http11_headers_read` and `HttpAuthBasic`
- [x] tests/connect.rs: io-proxy's 17 scripted tests, plus a failed write, a 2xx carrying a `Content-Length` and the error message; the exact-size unit test in the module
- [x] tests/proxy.rs and tests/proxy.sh: the live 3proxy tests (no auth, auth, wrong credentials), ignored by default, run by CI
- [x] `connect` and `url` features, `client` implying both and `serde` implying `url`; `HttpUrlLog` without `url`
- [x] fmt; clippy `-D warnings` over the default, all, none, `connect`, `url` and `client` sets; tests with the default, all, none and `connect` sets; doc `-D warnings` with all features
- [x] The API crates' io-http use checked against this tree
- [x] CHANGELOG, spec folded (connect.md, packaging.md, messages.md), log

## Second half (after io-free's phase 2)

- [ ] Remove src/client/std.rs and the pimalaya-stream dependency (and the `std` feature's examples and tests on it)
- [ ] Generate `HttpRun` and `HttpRunAsync` with io-free's extension-trait macro, in place of the `HttpClient` pair
- [ ] Re-pin on io-free master once 17b1daf and phase 2 are pushed; Cargo.lock with it
- [ ] Spec (std-client.md), log, CHANGELOG; archive this change
