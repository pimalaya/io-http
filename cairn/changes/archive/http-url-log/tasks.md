---
cairn: tasks
change: http-url-log
---

# Tasks

- [x] `rfc3986::redact::HttpUrlLog` over the shared writer, `UrlDebug` moved beside it, `UrlRefDebug` gone (the header list's `Debug` shows a `Location` through `HttpUrlLog`)
- [x] Tests in src/rfc3986/redact.rs: `userinfo_query_values_and_fragment_redacted`, `url_without_secrets_kept`, `same_as_the_parsed_url_debug` (one policy for both entry points), `path_reference_keeps_its_path`, `other_references_redacted_whole`, `control_characters_of_a_reference_escaped`; a doctest. A new type, so they could not compile on the code before; the existing redaction tests of request.rs, response.rs, send.rs and well_known.rs pass unchanged
- [x] `rejects_compressed_chunked_response` (tests/sse.rs): a `gzip, chunked` event stream fails with `StreamingNotChunked`, pinning the spec to the code (passes on the code before, which was right)
- [x] CHANGELOG: `HttpYield` line, `Http11ChunksReadStreamYield`, the Added entries of `client::IO`, `HttpClientStd::layer`, `Default`, the coroutine helpers and `HttpStreamIo`, `HttpYielding`, `HttpStream`, `HttpStreamHead`, the methods and fields of `HttpLayer`, `HttpUrlLog`
- [x] Spec folded (messages.md, std-client.md), log written, change archived

## Left

- [ ] io-jmap (`JmapUrlLog`), io-gmail (`GmailUrlLog`) and io-msgraph (`MsgraphUrlLog`) move onto `HttpUrlLog` when next touched; their policy drops the whole query and the userinfo, so their log lines change shape.
