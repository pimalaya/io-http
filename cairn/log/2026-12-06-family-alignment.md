---
cairn: log
change: family-alignment
landed: 2026-12-06
---

# One API shape across the io-free family: io-http's part

The owner's rulings of 2026-12-06 on io-free's cairn/changes/family-alignment (items 3, 3a, 6, 7, 7b, 8, 9, 10 and 13) landed in io-http, the base the HTTP API crates align on next.

A host stamps the profile of an exchange with `HttpYield::set_profile`, and `HttpClientStd::send_http10` takes `HttpSendParams`, connecting with their profile. `HttpClientStd` bounds its reads with `NetHost::set_read_timeout` instead of rewriting each read. `coroutine::http_send_error` is the one source-chain walk telling a failed exchange from a refusal, `HttpClientError::http_send_error` applying it. A coroutine for which a redirect belongs to the protocol asks `HttpRedirectDecide`, a new entry of the `Http` vocabulary (`HttpRedirectDecideParams` up, `HttpRedirectDecision` back), through `http_redirect_follow`: only a `GET` or a `HEAD` asks, the credentials follow only on `FollowWithAuth`, and `HttpLayer::answer` replies the coroutine's proposal. `http_well_known` asks it proposing `Stop`, so its output through the layer is unchanged, and follows five redirects at most when its host decides to. The invalid base URL of `HttpUrlBuildError` and `HttpWellKnownError` now prints through `HttpUrlLog`, closing the finding review-classes left open. `HttpClientStd` gains `close_connections` and a redacting `Debug`, and takes its default ALPN from the layer's. The `client` module moved to the `client` feature, the trait pair building without std.

Capabilities moved: layer (intro, "An exchange is one request" and "A redirect is never followed" modified; "The host stamps the profile", "A redirect is followed only as the host decides" and "A failure of the exchange is found in any error chain" added), std-client (intro, "The trait pair runs coroutines over Http", "The std client has a read deadline" and "HTTP/1.0 on a connection of its own" modified; "The std client closes its connections on demand" and "The std client shows no credential" added), messages ("A well-known probe tells its redirect" modified; "An invalid base URL is shown redacted" added).

Verified by tests: twenty new tests and a doctest, listed in the change's tasks.md; the two `invalid_base_url_error_hides_its_password` seen failing on the code before. Every test of the code before kept its name and assertions; `a_layer_forwards_the_http_requests_as_they_are` gained the new vocabulary entry and checks it, and `send_http10_opens_and_closes_its_own_connection` builds the `HttpSendParams` the method now takes.

Left open: nothing added to src/script.rs, crate-private and test-only, so the API crates' copies of the layered test host stay theirs until the owner wants a public test-support module.
