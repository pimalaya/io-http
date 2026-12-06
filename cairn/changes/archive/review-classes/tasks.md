---
cairn: tasks
change: review-classes
---

# Tasks

- [x] `HttpSendError::is_refused` with its tests: `is_refused_tells_a_refusal_from_a_failure` (src/coroutine.rs, every variant) and `a_refusal_is_told_from_a_failure_of_the_exchange` (src/layer.rs, an `ftp://` URL, a header breaking the head, a refused connect, a connection reset mid-exchange and a response that does not parse, through the layer). A new method, so these tests could not compile on the code before; the API crates' tests of the same round were seen failing first
- [x] Test first: `debug_redacts_the_redirect_userinfo_and_query` of src/rfc9110/send.rs and src/rfc8615/well_known.rs, a 302 to `https://alice:hunter2@other.example.com/x?token=s3cr3t`, seen failing on the code before; the second also failed on the response's `Location` header
- [x] Test first: `debug_redacts_the_location_userinfo_and_query` (src/rfc9110/response.rs: an absolute, a path and a network-path location), seen failing on the code before
- [x] Hand-written `Debug` for `HttpRedirect` and `HttpWellKnownOutput` through `UrlDebug`; the header list's `Debug` shows a `Location` through `UrlRefDebug`
- [x] CHANGELOG, spec folded (layer.md, messages.md, exchange.md), log written

## Review findings left for the owner

- [ ] `HttpUrlBuildError::InvalidBaseUrl` and `HttpWellKnownError::InvalidBaseUrl` keep the base URL that failed to parse as a `String`, printed whole by their message and their `Debug`: a configured URL holding a password and a typo would show it. It is the caller's own configuration, not a server's answer, and a text that does not parse has no reliable userinfo to cut; left as it is.
- [ ] Only `Location` is shown redacted among the URL-carrying headers; `Content-Location`, `Link` and `Refresh` print whole.
