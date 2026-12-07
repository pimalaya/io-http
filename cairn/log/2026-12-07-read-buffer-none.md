---
cairn: log
change: read-buffer-none
landed: 2026-12-07
---

# The pumps over Http hold no read buffer

A cleanup from the coroutine-v2 audit of 2026-12-06. The `Http` vocabulary has no read request, every reply of it being owned, yet each pump over it was given a `ReadBuffer::new(1, 1)` no byte ever reached. io-free has `buffer::ReadBufferNone` for such a pump since 840cad1, which allocates nothing: `http_layer` (src/layer.rs), `HttpClientStd` (src/client.rs), the example of src/coroutine.rs, examples/tokio_client.rs and the test pumps of src/coroutine.rs (its `Outer` vocabulary too) and src/rfc8615/well_known.rs now run over `ReadBufferNone::default()`. The pumps over the network requests keep their buffers. Cargo.lock takes io-free 840cad1 for the type; the fuzz crate, which pumps the network requests only, keeps its lock.

Capabilities moved: none. No behaviour changed, so no test was added: `cargo test --all-features` passes as it did.
