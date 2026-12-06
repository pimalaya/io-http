---
cairn: log
change: http-url-log
landed: 2026-12-06
---

# One public URL redaction, and the documentation drifts of 2026-12-06

The cross-crate API review of 2026-12-06 found four URL redaction helpers under three policies across io-http, io-jmap, io-gmail and io-msgraph, and none in io-oauth. `rfc3986::redact::HttpUrlLog<'a>(pub &'a str)` makes io-http's policy public, in `Display` and `Debug`: the userinfo marked `[REDACTED]@`, each query value redacted behind its key, the fragment dropped, a path reference keeping its path and any other relative reference redacted whole. The crate-private `UrlDebug` (over a parsed `Url`) and `HttpUrlLog` share one writer, which also escapes the control characters, quotes and backslashes of a reference that is not a URL; `UrlRefDebug` is gone, the header list's `Debug` showing a `Location` through `HttpUrlLog`. It takes a `&str` because io-jmap and io-msgraph hold their URLs as strings and a `Location` may be a relative reference.

The documentation review of the same day: the CHANGELOG no longer says `HttpYield` was removed (it names the `Http` vocabulary's request sum), names the removed `Http11ChunksReadStreamYield`, and gains the Added entries of the port's public items (`client::IO`, `HttpClientStd::layer` and `Default`, the coroutine helpers, `HttpStreamIo`, `HttpYielding`, `HttpStream`, `HttpStreamHead`, the methods and fields of `HttpLayer`). The spec now says which relative `Location` keeps its path, and that `send_streaming` refuses a body whose coding is not `chunked` alone: the code was right, the layer streaming a `gzip, chunked` body still compressed.

Capabilities moved: messages gained "A URL is shown redacted for a log line" and names `HttpUrlLog` in "Debug output redacts secrets"; std-client's "Server-sent events over the std client" names the refused codings, a scenario added.

Verified by tests: six in src/rfc3986/redact.rs and a doctest for the new type (they could not compile before it), `same_as_the_parsed_url_debug` holding the two entry points to one policy, the redaction tests of request.rs, response.rs, send.rs and well_known.rs unchanged and passing; `rejects_compressed_chunked_response` (tests/sse.rs) pins the spec to the code.

Left open: io-jmap, io-gmail and io-msgraph move onto `HttpUrlLog` when next touched.
