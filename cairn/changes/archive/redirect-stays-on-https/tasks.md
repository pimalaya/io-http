---
cairn: tasks
change: redirect-stays-on-https
---

# Tasks

- [x] `http_redirect_follow` (src/coroutine.rs) returns `None` for an `https` request redirected to another scheme, before asking `HttpRedirectDecide`; its doc says so
- [x] Tests: `redirect_follow_leaving_https_never_asks` (to `http` on the same and another host, `ws`, `ftp`, every redirect status, the host deciding `FollowWithAuth`) fails with the guard removed; `redirect_follow_onto_https_asks` (`https` to `https`, `http` to `https`, `http` to `http`) fails with a guard refusing every change of scheme
- [x] Spec layer.md, log, CHANGELOG
