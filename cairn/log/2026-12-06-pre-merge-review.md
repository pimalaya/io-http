---
cairn: log
change: pre-merge-review
landed: 2026-12-06
---

# Pre-merge review fixes

The coherence review of 2026-12-06 found io-http's network error variants at the bottom of every HTTP chain printing the network error they also returned as `source()`, so a refused connect read "Network request failed" twice, three times through an API crate. Every error is now written by hand (GUIDELINES crate-008, thiserror removed) and says its own level only (crate-009): `HttpSendError::Connect` reads "HTTP send failed: cannot connect", `Net` "HTTP send failed". Transparent variants keep thiserror's behaviour, which `http_send_error` relies on.

The `HttpClient` doc now says which requests a host resends: a safe one only, a write lost with a reused connection failing once with its network error. io-proxy is pinned on `coroutine-v2` and allowed in deny.toml, since pimalaya-stream's `net` code needs its branch and a dependent's re-lock otherwise resolves crates.io io-proxy 0.3.0 and fails to build; the locks were re-locked on the family's pushed heads. The minimum supported Rust version rose to 1.92, the family's single MSRV.

Capabilities moved: exchange ("An error message says its own level once" added), std-client ("The trait pair runs coroutines over Http" names the resend rule in the trait docs).

Verified by tests: `no_error_message_repeats_its_source`, seen failing on the code before; every other test passes unchanged, none renamed.
