---
cairn: tasks
change: safe-resend
---

# Tasks

- [x] `HTTP_SAFE_METHODS` (src/coroutine.rs) made crate-private and read by both `http_redirect_follow` and the layer's resend (`is_safe`, src/layer.rs); `HTTP_IDEMPOTENT_METHODS` and `is_idempotent` removed; docs of the module, `HttpLayer::probe`, the exchange and `is_safe` name the safe methods and why a write is not resent
- [x] Test `put_and_delete_on_a_lost_reused_connection_fail_with_the_network_error` (end of the stream, reset at the read, failed write; the error kind, `http_send_error` finding it, the request line written once), seen failing on the code before (the layer reconnected to resend the PUT)
- [x] Test `every_safe_method_on_a_lost_reused_connection_is_retried` (GET, HEAD, OPTIONS, TRACE, PROPFIND, REPORT), passing on the code before and after: it pins the shared set
- [x] Kept unchanged: `reused_connection_lost_before_the_response_is_retried`, `reused_connection_reset_before_the_response_is_retried`, `reused_connection_failing_the_write_is_retried`, `stream_on_a_lost_reused_connection_is_retried`, `propfind_on_a_lost_reused_connection_is_retried`, `webdav_safe_methods_on_a_lost_reused_connection_are_retried`, `post_on_a_lost_reused_connection_is_not_retried`, `without_the_probe_a_closed_connection_is_found_by_its_request`; `methods_left_out_on_a_lost_reused_connection_are_not_retried` keeps its name and body, its doc no longer names the open question
- [x] CHANGELOG `[Unreleased]`: the layer's Added entry amended
- [x] Spec folded (layer.md), log written, change archived

## Left

- [ ] The API crates update their docs that say a landed PUT or DELETE reads a 404 or a 412 after a resend.
- [ ] Owner question, unchanged here: whether a request carrying a precondition (`If-Match`, `If-None-Match`) or an idempotency key changes the resend or the redirect rule of its method.
