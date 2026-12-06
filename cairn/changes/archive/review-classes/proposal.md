---
cairn: change
id: review-classes
status: landed
created: 2026-12-06
---

# A refusal told apart, and redirect URLs out of Debug

## Why

The fresh reviews of io-gmail and io-msgraph on 2026-12-06 found two classes shared by the API crates on `HttpSend` (io-jmap, io-gmail, io-msgraph), both rooted in io-http:

1. A request refused before any byte of it was sent (an unsupported URL scheme, a URL with no host, a head that cannot be serialised) fails with an `HttpSendError` beside the failures of the exchange (`Connect`, `Net`, a `Send` reading the response), and nothing tells a caller which is which: the three crates' `http_send_error` gave `Some` for a refusal, which a caller retrying on a network failure would retry for ever.
2. A redirect URL a server answered may carry a password or a token. io-http's own `HttpRedirect` and `HttpWellKnownOutput` derived `Debug`, printing it whole, and the `Debug` of a response (logged at trace by every exchange) printed its `Location` header whole.

## What

- `HttpSendError::is_refused`: `true` for `UrlUnsupportedScheme`, `UrlMissingHost`, `UnknownStream` and `Send(InvalidRequest)`, no connection opened and no byte written for them; `false` for every failure of the exchange. The API crates' `http_send_error` give `None` for a refused error.
- A hand-written `Debug` for `HttpRedirect` and `HttpWellKnownOutput`, their URL shown as a request's is (userinfo and query values redacted, no fragment), and the `Location` header of a response or a request shown the same way, a relative reference keeping its path, one starting with `//` redacted whole.

This moves the API crates (io-jmap, io-gmail and io-msgraph adopt `is_refused` in the same round); the others gain the method without change. Capabilities: layer (the refusal), messages (`Debug`), exchange (the log line).
