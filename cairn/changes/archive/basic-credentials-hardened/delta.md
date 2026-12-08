---
cairn: delta
change: basic-credentials-hardened
---

# Delta

## ADDED Requirements

### Requirement: Basic credentials keep the password wrapped

`HttpAuthBasic::new` SHALL take the password as a `SecretString` and SHALL refuse a username holding a colon with `HttpAuthBasicError::UsernameColon` (RFC 7617 §2). The `user:password` pair SHALL be built in a buffer of exact capacity wiped on drop, and `to_authorization` SHALL build its value at its exact size; `write_authorization` SHALL not reallocate a buffer holding `authorization_len` bytes of room.

## MODIFIED Requirements

## REMOVED Requirements
