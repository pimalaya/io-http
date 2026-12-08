---
cairn: change
id: basic-credentials-hardened
status: landed
created: 2026-12-08
---

# Basic credentials hardened

## Why

The owner review of 2026-12-08 rebuilds io-proxy's HTTP `CONNECT` on io-http's client side, `Proxy-Authorization` included. io-proxy's own credentials took more care than `HttpAuthBasic`: a password given as a `SecretString`, a username holding a colon refused (RFC 7617 §2), the `user:password` pair wiped once encoded, the value built at its exact size. `HttpAuthBasic::new` took the password as `impl Into<String>`, accepted any username, and `to_authorization` built the pair with `format!`, an unwiped copy of the password.

## What

- `HttpAuthBasic::new(username, password: SecretString)` returns a `Result` and refuses a username holding a colon with the new `HttpAuthBasicError::UsernameColon`.
- The pair is built in a `Zeroizing` buffer of exact capacity (secrecy's zeroize re-export, no new dependency); `from_authorization` wipes the decoded pair too.
- New `authorization_len` and `write_authorization`, so a caller writing the value into a request sized beforehand (io-proxy) holds no other copy; `to_authorization` builds on them at the exact size.
- `HttpAuthBasicError` derives `PartialEq` and `Eq`; `Http11HeadersReadError` derives `Clone`, so io-proxy's `HttpConnectError`, which carries it, stays `Clone`.

Consumers: every caller of `HttpAuthBasic::new` (calendula, cardamum, io-oauth, linux-old, neverest, io-jmap tests, io-webdav tests and example) passes a `SecretString` and handles the `Result`; the struct literals (carillon, journal, unfog) build unchecked as before.
