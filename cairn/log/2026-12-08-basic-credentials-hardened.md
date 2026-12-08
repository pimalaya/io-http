---
cairn: log
change: basic-credentials-hardened
landed: 2026-12-08
---

# Basic credentials hardened

`HttpAuthBasic::new` takes the password as a `SecretString` and refuses a username holding a colon (`HttpAuthBasicError::UsernameColon`). The `user:password` pair is built in a wiped buffer of exact capacity, the decoded pair of `from_authorization` is wiped too, and the value is written at its exact size through the new `authorization_len` and `write_authorization`, which io-proxy's `CONNECT` uses to keep a single copy of the encoded credentials.

Capabilities moved: messages (Basic credentials keep the password wrapped).
