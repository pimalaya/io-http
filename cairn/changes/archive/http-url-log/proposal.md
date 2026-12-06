---
cairn: change
id: http-url-log
status: landed
created: 2026-12-06
---

# One public URL redaction, and the documentation drifts of 2026-12-06

## Why

The cross-crate API review of 2026-12-06 found four helpers redacting a URL for a log line under three policies: io-http's `UrlDebug` (crate-private, `Debug` only: userinfo marked, query keys kept with their values redacted, fragment dropped), io-jmap's `JmapUrlLog` and io-msgraph's `MsgraphUrlLog` (byte-identical, the whole query and the userinfo dropped), io-gmail's `GmailUrlLog` (over a `Url`, `Display` only). io-oauth redacts nothing: its `Redirect` errors print the URL a server answered whole, a password or a token included. The crates need one public helper with one policy, the one io-http already applies.

The documentation review of the same day found io-http's CHANGELOG and spec out of step with the code: `HttpYield` read as removed although it names the `Http` vocabulary's request sum, `Http11ChunksReadStreamYield` removed with no entry, public items of the port with no Added entry, the `Location` wording of messages.md naming any relative reference where only a path keeps its path, and std-client.md's `send_streaming` wording silent on a body with another coding than `chunked`.

## What

- `rfc3986::redact::HttpUrlLog<'a>(pub &'a str)`, public, with `Display` (bare) and `Debug` (quoted), written by the code that already redacts a request's URL and a `Location`: one policy, the crate-private `UrlDebug` (over a parsed `Url`, for the fields holding one) and `HttpUrlLog` sharing the same writer. It replaces the crate-private `UrlRefDebug`. Control characters, quotes and backslashes of a reference that is not a URL are escaped, so that a URL taken from a server cannot forge a log line (a parsed URL has them percent-encoded already).
- Over `&str` rather than `&Url`: io-jmap and io-msgraph hold their URLs as strings, io-oauth and io-gmail pass `url.as_str()`, and a `Location` may be a relative reference no `Url` can hold. The cost is one parse per print, paid only when a line is printed.
- CHANGELOG: the `HttpYield` line corrected, `Http11ChunksReadStreamYield` named, the Added entries of the port's public items, `HttpUrlLog` added.
- Spec: messages.md says which relative references keep their path and gains the `HttpUrlLog` requirement; std-client.md says `send_streaming` refuses a body whose coding is not `chunked` alone. The code is right there: the layer streams a `gzip, chunked` body still compressed, which the event parser cannot read.

No API crate moves with this change; io-oauth adopts `HttpUrlLog` in its own change of the same day, io-jmap, io-gmail and io-msgraph when next touched. Capabilities: messages, std-client.
