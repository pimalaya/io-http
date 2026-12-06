---
cairn: tasks
change: webdav-methods
---

# Tasks

- [x] `HTTP_SAFE_METHODS` (src/coroutine.rs) asked by `http_redirect_follow`, each method's RFC section quoted in its doc; the docs of `HttpRedirectDecide`, `HttpRedirectDecideParams::method` and `http_redirect_follow` name the safe methods
- [x] `HTTP_IDEMPOTENT_METHODS` (src/layer.rs) gains PROPFIND and REPORT, their RFC sections quoted in its doc; the WebDAV writes named as left out pending the owner question on resending writes, LOCK and PATCH as not idempotent
- [x] Tests in src/coroutine.rs: `redirect_follow_on_a_propfind_asks_and_keeps_its_body` and `redirect_follow_on_every_safe_method_asks`, both seen failing on the code before (the PROPFIND and OPTIONS redirects asked nothing); `redirect_follow_on_an_unsafe_method_never_asks` (PUT, DELETE, PATCH, the WebDAV writes, a lowercase `propfind`, every redirect status) pins the rule kept; `redirect_follow_on_a_post_never_asks` unchanged
- [x] Tests in src/layer.rs: `propfind_on_a_lost_reused_connection_is_retried` (the retry written byte for byte, body included) and `webdav_safe_methods_on_a_lost_reused_connection_are_retried` (PROPFIND, REPORT), seen failing on the code before (steps never asked: no reconnect); `methods_left_out_on_a_lost_reused_connection_are_not_retried` (the WebDAV writes, LOCK, PATCH, a lowercase `propfind`) pins the methods left out; `post_on_a_lost_reused_connection_is_not_retried` unchanged
- [x] CHANGELOG `[Unreleased]`: the Added entries of `HttpRedirectDecide` and of the layer name the new sets
- [x] Spec folded (layer.md), log written, change archived

## Left

- [ ] Owner question: whether the layer resends writes at all (PUT and DELETE today; the WebDAV writes PROPPATCH, MKCOL, COPY, MOVE, UNLOCK, MKCALENDAR left out pending it), a landed write answering its resend with a misleading 404 or 412.
- [ ] Owner question, unchanged here: whether a request carrying a precondition (`If-Match`, `If-None-Match`) changes the resend or the redirect rule of its method.
- [ ] io-webdav: its ignored tests `a_discovery_request_is_resent_too` and `a_coroutine_the_caller_runs_is_resent_too` and `follow_redirects_asks_no_decision_for_a_propfind` move once it takes this io-http.
