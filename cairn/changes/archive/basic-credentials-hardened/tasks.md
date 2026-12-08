---
cairn: tasks
change: basic-credentials-hardened
---

# Tasks

- [x] src/rfc7617/basic.rs: fallible `new` taking a `SecretString`, `UsernameColon`, wiped pair, `authorization_len` and `write_authorization`, `// NOTE:` comment dropped
- [x] tests/messages.rs: `username_with_colon_is_refused` (does not compile against the old infallible `new`, which accepted `a:b`), `to_authorization_is_sized_exactly` and `write_authorization_fills_its_room` (guards: the old value was already exact, its leak was the unwiped `format!` pair), calls moved to the new `new`
- [x] Fold into cairn/spec/messages.md, log, CHANGELOG
