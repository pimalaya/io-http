---
cairn: log
change: review-classes
landed: 2026-12-06
---

# A refusal told apart, and redirect URLs out of Debug

The fresh reviews of io-gmail and io-msgraph on 2026-12-06 found two classes shared by the API crates on `HttpSend`, both rooted here. `HttpSendError::is_refused` tells a request refused before any byte of it was sent (`UrlUnsupportedScheme`, `UrlMissingHost`, `UnknownStream`, `Send(InvalidRequest)`) from a failure of the exchange (`Connect`, `Net`, any other `Send`); io-jmap, io-gmail and io-msgraph give `None` from their `http_send_error` for a refused error in the same round. The `Debug` of `HttpRedirect` and `HttpWellKnownOutput` is written by hand and redacts its URL's userinfo and query values as a request's does, and the `Debug` of a header list (a request's, a response's, so every exchange's trace line) shows a `Location` the same way, a relative reference keeping its path and one starting with `//` redacted whole.

Capabilities moved: layer gained "A refusal is told from a failure of the exchange"; messages ("Debug output redacts secrets", a redirect scenario added) and exchange ("No credential reaches a log line") now name the `Location`.

Verified by tests: `is_refused_tells_a_refusal_from_a_failure` and `a_refusal_is_told_from_a_failure_of_the_exchange` for the new method; `debug_redacts_the_redirect_userinfo_and_query` (send.rs, well_known.rs) and `debug_redacts_the_location_userinfo_and_query` (response.rs) seen failing on the code before.

Left open: the two `InvalidBaseUrl` errors print the base that failed to parse whole, and `Content-Location`, `Link` and `Refresh` are not redacted (the change's tasks.md).
