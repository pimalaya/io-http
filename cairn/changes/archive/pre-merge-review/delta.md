---
cairn: delta
change: pre-merge-review
---

## ADDED Requirements

### Requirement: An error message says its own level once

Every error SHALL be written by hand, with its own `Display` and `Error`. A `Display` SHALL never print the error it wraps, which `source()` alone returns, so that a chain walked through `source()` says each level once; a variant holding only a cause opaque to the caller (a parser's message) MAY print it. A transparent variant SHALL show its inner error's message and hand on its inner error's source.

#### Scenario: A connection refused
- GIVEN an exchange whose connect fails with a network error
- WHEN its error chain is walked through `source()`
- THEN it reads "HTTP send failed: cannot connect", then "Network request failed", then the system's cause, none repeating the next

## MODIFIED Requirements

### Requirement: The trait pair runs coroutines over Http

`HttpClient` and `HttpClientAsync` SHALL each require one `run` method, running a coroutine over the `Http` vocabulary, and SHALL give every command as a default method over it: `send` and `send_with`. `send` SHALL give the response, a redirect included, never refusing it. The async twin SHALL return `Send` futures, so that a command moves onto a spawned task. The pair, `HttpClientError` and `IO` SHALL build under the `client` feature, without std. Their docs SHALL say that the host stamps the profile, that the coroutines read with no deadline of their own, that a host hands a 3xx back unchanged, answering `HttpRedirectDecide` to decide one, and that a host resends only a safe request, a write lost with a reused connection failing with its network error, sent once.

## REMOVED Requirements
