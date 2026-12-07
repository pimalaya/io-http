---
cairn: log
change: redirect-stays-on-https
landed: 2026-12-07
---

# A redirect never leaves https

`http_redirect_follow` (src/coroutine.rs) no longer asks `HttpRedirectDecide` about a redirect from an `https` request to a target of another scheme, and never follows it: the 3xx stays the answer, whatever the coroutine proposes and the host would decide. Before, a host answering `FollowWithAuth` to such a hop sent the next request and its `Authorization` and `Cookie` in clear. Found by the fresh reviews of io-jmap on 2026-12-07 (its blob download refused the downgrade itself, its session discovery did not); fixed here once for every coroutine that asks about redirects (io-jmap, io-webdav's discovery, the well-known probes of io-oauth and io-pim-discovery). No public API changes.

Tests: `redirect_follow_leaving_https_never_asks` fails with the guard removed, `redirect_follow_onto_https_asks` with a guard refusing every change of scheme (both mutations run on a lane copy).

Capabilities moved: [layer](../spec/layer.md), *A redirect is followed only as the host decides* gains the https rule and its scenario.
