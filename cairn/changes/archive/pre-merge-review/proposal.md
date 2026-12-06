---
cairn: change
id: pre-merge-review
status: landed
created: 2026-12-06
---

# Pre-merge review fixes

## Why

The coherence review of 2026-12-06, run before `coroutine-v2` is squashed into master, found three things in io-http. Its seven network error variants printed the network error they wrapped, which `source()` returned too, so every HTTP chain read "Network request failed" twice (GUIDELINES crate-009), and the crate still derived its errors with thiserror (crate-008). The `HttpClient` trait doc did not say which requests a host resends, a rule only cairn/spec/layer.md held. And the crate did not pin io-proxy, which pimalaya-stream's `net` feature needs from its `coroutine-v2` branch: the next re-lock resolved crates.io io-proxy 0.3.0 and failed to build.

## What

- Every error is written by hand, with its own `Display` and `Error`, `From` only where `?` or a former `#[from]` needs it; thiserror leaves Cargo.toml. No `Display` prints the error it wraps: `HttpSendError::Connect` reads "HTTP send failed: cannot connect", `HttpSendError::Net` "HTTP send failed", and the `Net`, `InvalidRequest`, `ReadChunks` and `Send` variants of the coroutine errors name their own level only. A transparent variant (`HttpSendError::Send`, every `HttpClientError` variant but `StreamingNotChunked`) shows its inner error's message and hands on its inner error's source, as thiserror's `transparent` did, which `http_send_error` relies on.
- The `HttpClient` doc says that a host resends only a safe request, and that a write lost with a reused connection fails with its network error, sent once; `HttpClientAsync` points at it.
- io-proxy is pinned on `coroutine-v2` in `[patch.crates-io]`, its git source allowed in deny.toml, and the lock files (fuzz/Cargo.lock included) re-locked on the family's pushed heads.
- The minimum supported Rust version rises from 1.89 to 1.92, one MSRV for the whole family (owner ruling of 2026-12-06), the threshold io-imap's and io-smtp's async clients need.
- The CHANGELOG `[Unreleased]` items open with a past-tense summary.

Every API crate's chain moves with the messages: a caller printing only the top message of an error sees less, a caller walking `source()` sees each level once. Capabilities: std-client, exchange.
