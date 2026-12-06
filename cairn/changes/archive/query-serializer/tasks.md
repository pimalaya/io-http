---
cairn: tasks
change: query-serializer
---

# Tasks

- [x] `serde` feature and optional dependency (`default-features = false`, `alloc`), serde with `derive` as a dev-dependency; deny.toml unchanged (`cargo-deny check` passes), MSRV unchanged (1.92)
- [x] `rfc3986::query` (src/rfc3986/query.rs) from io-gmail's copy: `http_query_serialize`, `http_query_field_serialize`, `http_query_append`, `http_query_is_false`, `HttpQuerySerializeError`
- [x] The four other copies diffed against io-gmail's, each difference and its outcome written in the proposal
- [x] tests/query.rs: the tests of the five copies merged, 16 tests. A new module, so they could not compile before it; the refusals assert `Err(UnsupportedShape)` where two copies asserted the empty list of the swallow
- [x] Gate with the feature on (`--all-features`, `--no-default-features --features serde`) and off (default, `--no-default-features`)
- [x] Spec folded (messages.md), CHANGELOG, lib.rs header and README, log written, change archived

## Left

- [ ] io-gmail, io-gcal, io-gpeople, io-gtasks and io-msgraph drop their query.rs and its tests for `rfc3986::query`, and Himalaya follows: the mapping and the call sites that now fail are in the proposal.
- [ ] The three questions of the proposal (the name of `http_query_is_false`, the bare `?` of io-gmail's list URLs, the signature of io-gpeople's `to_field_mask`).
