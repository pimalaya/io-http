---
cairn: log
change: safe-resend
landed: 2026-12-06
---

# Only safe requests go again on a lost connection

The owner ruled on 2026-12-06 the question the webdav-methods change left open: the layer resends a request lost with a reused connection (the connection failing after the request was written, before any byte of its response) only when its method is safe, as Go's net/http does. The set is GET, HEAD, OPTIONS, TRACE (RFC 9110 §9.2.1), PROPFIND (RFC 4918 §9.1) and REPORT (RFC 3253 §3.6, registered safe by RFC 7237 §3). PUT and DELETE left it: a write whose first attempt may have landed answered its resend misleadingly (a 404 to a landed DELETE, a 412 to a landed guarded PUT), and now fails with the error that lost it, `Send(Eof)` or `Net`, which `http_send_error` finds, so that its caller decides knowing what happened. The resend and the redirect asking of `http_redirect_follow` read one constant, `HTTP_SAFE_METHODS`, so the two sets cannot drift.

Every API crate's coroutines go through the layer: a PUT or a DELETE lost in the keep-alive race now fails instead of going again, and the crates whose docs promised a 404 or a 412 after a resend update them. With `HttpLayer::probe` off, a write on a connection the server closed while idle now fails too.

Capabilities moved: layer ("A request lost with a reused connection goes again" modified, its set the safe methods, a scenario for a lost PUT or DELETE added; "A redirect is followed only as the host decides" names the shared set).

Verified by tests: `put_and_delete_on_a_lost_reused_connection_fail_with_the_network_error`, seen failing on the code before (the layer reconnected to resend the PUT); `every_safe_method_on_a_lost_reused_connection_is_retried` pins the six safe methods; every test of the code before passes unchanged, none renamed.

Left open: the API crates' docs; whether a precondition or an idempotency key changes the rule of its method, the owner's.
