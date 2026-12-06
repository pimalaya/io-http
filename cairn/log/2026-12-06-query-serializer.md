---
cairn: log
change: query-serializer
landed: 2026-12-06
---

# One query serializer for the API crates

The coroutine-v2 audit of 2026-12-06 found one serde serializer copied in io-gmail, io-gcal, io-gpeople, io-gtasks and io-msgraph (about 400 lines each), turning a flat parameter struct into URL query pairs. Four of the copies swallowed a failure into an empty list, so a parameter struct that could not be flattened sent its request without its query (no page token, no sync token) and without an error; io-gmail's returned a `Result`. The owner ruled the same day: one copy, in io-http, behind a feature bringing serde as an optional dependency.

`rfc3986::query` holds it, behind the new `serde` feature (off by default, `serde` with `default-features = false` and `alloc`, which gives `Serializer::collect_str` its default body): `http_query_serialize` (a struct to pairs), `http_query_field_serialize` (one value under a key), `http_query_append` (pairs onto a URL, untouched when there is none, as io-gcal's and io-gtasks's `append_query_pairs`), `http_query_is_false` and `HttpQuerySerializeError`, an enum of `UnsupportedShape` and `Custom(String)`. The three functions that serialize return a `Result`. It started from io-gmail's copy; the differences of the four others and what was kept of each are in the proposal, with three questions left to the owner. io-gpeople's `to_field_mask` stays there: a comma-joined mask is one API's format.

Capabilities moved: messages gained "Query parameters are serialized or refused".

Verified by tests: 16 in tests/query.rs, the tests of the five copies merged (they could not compile before the module); the refusals assert the error where io-gcal's and io-gtasks's asserted the empty list. Gate green with the feature on and off, `cargo-deny check` included.

Left open: the five API crates and Himalaya still carry and call their copies. The proposal gives the mapping and the 48 call sites whose error handling changes.
