---
cairn: change
id: redirect-stays-on-https
status: landed
created: 2026-12-07
---

# A redirect never leaves https

## Why

`http_redirect_follow` asked the host about any redirect of a safe request, an `https` request redirected to `http` included. A host answering `FollowWithAuth` to such a hop sent the next request, its `Authorization` and `Cookie` with it, in clear; one answering `FollowWithoutAuth` still sent its URL and body in clear. Through the layer nothing leaked, the cross-origin proposal being `Stop`, but a host deciding itself was exposed. The fresh reviews of 2026-12-07 found it twice: io-jmap's blob download now refuses the downgrade on its own, and its `jmap_session_get` does not. The owner asked for the refusal in io-http, once for every coroutine.

## What

`http_redirect_follow` follows no redirect from `https` to another scheme, and does not ask the host about it, whatever the coroutine proposes and the host would decide: the 3xx stays the answer, as for an unsafe method. `http` to `https` and `https` to `https` ask as before. No public API changes: the function already answers `None` for a redirect it does not follow.

This moves every API crate asking `HttpRedirectDecide` (io-jmap's session discovery and blob download, io-webdav's discovery, io-oauth and io-pim-discovery's well-known probes through `http_well_known`): a host that followed an `https` to `http` redirect now gets the 3xx, which each crate reads as its unexpected-redirect error.
