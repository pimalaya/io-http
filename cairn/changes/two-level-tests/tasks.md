---
cairn: tasks
change: two-level-tests
---

# Tasks

Ordered so that the gate stays green after each step and each test binary's count moves visibly (record before and after counts per binary in the log entry: 350 tests in tests/ and 6 in src/ before). Steps marked with a question wait on its answer. Carried out on 2026-12-14 (log 2026-12-14-two-level-tests.md); what is left waits on the owner questions.

## Rulings

- [x] Family Q6 answered by ruling 10 (2026-12-14): the H tests stay in tests/ on one shared hand driver
- [ ] Owner answers Q1 (tests/proxy.rs target and host loop), Q2 (integration host in tests/ or in io-net-std), Q3 (`Send` check without a fake catalogue), Q4 (`SseStream` over the `Http` vocabulary), Q5 (H sequencing tests kept beside P1 to P4)

## Deletions

- [x] Delete the 27 D tests, each after checking its covering test is kept by this plan (tests/rfc1945.rs 8, tests/rfc9112.rs 9, tests/sse.rs 6, tests/coroutine.rs 2, tests/layer.rs 1, tests/client.rs 1); every cover is in this repository, none in another

## Pure moves (U already pure)

- [x] tests/messages.rs (58) into the test modules of src/rfc9110/challenge.rs, request.rs, response.rs, send.rs, status.rs, src/rfc9112/request.rs, src/rfc6750/bearer.rs, src/rfc7617/basic.rs, src/rfc3986/path.rs, src/rfc3986/redact.rs, keeping their feature gates (`url`, `client`, `not(url)`)
- [x] tests/query.rs (16) into src/rfc3986/query.rs, gated on `serde`
- [x] tests/sse.rs parser tests (27) into src/sse/frame.rs
- [x] tests/coroutine.rs pure tests (10: `is_refused`, `set_profile`, `http_send_error`, the decide params Debug, the error chains, the 5 `http_well_known_request` tests) and `HttpWellKnownOutput` Debug on a value built directly (1) into src/coroutine.rs and src/rfc8615/well_known.rs (the error chains test stays one test, in src/coroutine.rs)
- [x] tests/rfc9112.rs `redirect_only_from_redirect_statuses` (1) into src/rfc9110/send.rs

## New unit tests (U from driven tests)

- [x] `HttpRedirect::from_response` (src/rfc9110/send.rs): the 5 other rfc9112 redirect tests
- [x] `HttpRequest::validate` and `to_http_11_vec`: the 4 request-head tests of tests/rfc9112.rs
- [x] `http_connect_request`, `http_authority`, `is_reg_name`, `Http11ConnectError` (src/rfc9112/connect.rs): 6 tests of tests/connect.rs
- [x] `HttpOrigin::new`, `HttpOrigin::endpoint`, `http_endpoint` (src/layer.rs, src/client.rs): scheme refusal, ALPN, origin equality
- [ ] The `Send` check of `send_runs_as_a_send_future` as ruled in Q3 (Q3 open: the test stays in tests/client.rs, alone, with the fake it needs)

## Fake-module tests (F) and the fake

- [x] tests/client.rs `http10_send_opens_and_closes_a_connection_of_its_own`: the `http10_send` command body extracted as `http10_exchange`, a private `async fn` over `NetIo` in src/client.rs (behaviour unchanged), driven by hand in its test module
- [x] tests/sse.rs `mod client`: the 6 F tests rewritten by hand on `SseStream::open`/`read` over `NetIo` with a lent `HttpLayer`, on the shared driver (the API as it is; Q4 open)
- [x] tests/client.rs emptied but for the Q3 test: its `blocking` catalogue gone, its other tests deleted (D, P) or moved (U, F)
- [ ] Delete tests/scripted/net.rs (Q3 open): detached from the shared driver (`pub mod net;` gone), declared by tests/client.rs alone with `#[path]`; the sentence at src/layer.rs:48 is gone

## Hand-driver tests (H), as ruled in family Q6

- [x] They stay: tests/scripted/mod.rs keeps the driver only (no net module), and nothing else moves

## Global instruments (G)

- [x] tests/alloc.rs (7) and tests/log.rs (1) stay, each alone in its binary, driving by hand on the shared driver

## Policies (P)

- [x] Extract P1 `http_layer_after_error`, P2 `http_layer_probe_verdict`, P3 the pool bookkeeping (`take_idle`, `keep`, `end_stream`, `leave_stale`, `retire`, `retire_busy`), P4 `http_layer_discard` in src/layer.rs, behaviour unchanged (the 35 driven tests of tests/layer.rs and the 7 of tests/client.rs passed against the refactor before they went)
- [x] Table-driven unit tests for P1 to P4 replacing the P tests (tests/layer.rs 25, tests/client.rs 2), each old test mapped in the log entry
- [ ] The H sequencing tests of tests/layer.rs kept or widened per Q5 (Q5 open: the 6 H tests kept, and the 2 P tests of the resend and probe-off branches kept beside the tables until Q5 rules)

## Integration (I and gaps)

- [x] tests/proxy.rs, tests/proxy.sh and the `proxy-tests` CI job kept as they are
- [ ] Its target changed if Q1 asks (G7)
- [ ] The std host for integration tests as ruled in Q2 (tests/ with rustls as a dev-dependency, or io-net-std's tests/)
- [ ] G1 and G2 on a Radicale container (exchange, reuse, `Connection: close`, `http10_send`, a server closing an idle connection), with a CI job starting it as tests/proxy.sh does (Q2; new container)
- [ ] G3 and G4 on Stalwart's HTTPS listener in a container and Fastmail's public well-known URIs (Q2; new container, no live suite in this repository)
- [ ] G5 on Stalwart's JMAP event source with a container test user (Q2; new container)
- [ ] G6 in io-net-std's integration tests or as Q2 and Q3 rule

## Close

- [x] src/lib.rs:10 reworded ("in-memory tests")
- [x] Gate: `cargo fmt --check`, clippy `-D warnings` over the CI feature sets, `cargo test` with default, all, none, `connect`, `url` features, `cargo deny check`, cairn/verify.sh; counts per binary before and after, every disappearing test named with its reason (D cover, P row)
- [x] Delta for cairn/spec/packaging.md (requirement "No host in the crate": the scripted-modules sentence replaced by the two levels), folded into spec/, log entry cairn/log/2026-12-14-two-level-tests.md, CHANGELOG line under Unreleased
- [ ] Archive this change as landed once Q1 to Q5 are ruled and their rows done
