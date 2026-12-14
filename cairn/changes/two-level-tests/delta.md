---
cairn: delta
change: two-level-tests
---

## ADDED Requirements

## MODIFIED Requirements

### Requirement: No host in the crate

io-http SHALL have no `std` feature and no dependency building a host (sockets, TLS, proxy): the crate SHALL stay no_std whatever its features, and its defaults SHALL be `["client"]`. Its tests SHALL run on two levels (GUIDELINES tests-002): unit tests in src/, needing no network, a coroutine driven by hand (the peer's bytes in, the bytes it writes out, a failure or a timeout as the answer), the layer's failure policies (resend, reopen, probe verdict, discard, pool bookkeeping) as pure decisions; in tests/, the public coroutines driven by hand on the crate's one hand driver (tests/scripted/mod.rs, no socket, peer or stand-in module), the tests installing a process-global instrument alone in their binary (tests/alloc.rs, tests/log.rs), and integration tests against a real peer in a container (tests/proxy.rs on 3proxy). No test SHALL run on io-net-std, which depends on io-http.

#### Scenario: An application on io-net-std
- GIVEN an application whose catalogue names io-net-std as its net module
- WHEN it builds with io-http
- THEN one io-http is in its graph, io-net-std's `CONNECT` and the commands sharing it

## REMOVED Requirements
