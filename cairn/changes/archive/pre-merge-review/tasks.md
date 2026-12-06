---
cairn: tasks
change: pre-merge-review
---

# Tasks

- [x] Errors written by hand in src/coroutine.rs, src/client.rs, src/rfc1945/send.rs, src/rfc3986/path.rs, src/rfc6750/bearer.rs, src/rfc7617/basic.rs, src/rfc8615/well_known.rs, src/rfc9110/request.rs, src/rfc9112/{chunk,chunk_stream,read_headers,send}.rs and src/sse/frame.rs; the test errors of src/coroutine.rs and src/layer.rs too; thiserror removed from Cargo.toml
- [x] The `http_send_error` doc example written without thiserror
- [x] Test `no_error_message_repeats_its_source` (src/coroutine.rs), seen failing on the code before ("HTTP send failed: connect: Network request failed" above "Network request failed")
- [x] Resend paragraph in the `HttpClient` doc, `HttpClientAsync` naming it
- [x] io-proxy pinned on `coroutine-v2`, allowed in deny.toml; Cargo.lock and fuzz/Cargo.lock re-locked (io-free, io-proxy, pimalaya-stream on their pushed heads)
- [x] `rust-version` raised to 1.92 in Cargo.toml (no other file names the MSRV)
- [x] CHANGELOG `[Unreleased]`: an entry for the errors and one for the MSRV, every item opening with a past-tense summary
- [x] Spec folded (std-client.md, exchange.md), log written, change archived
