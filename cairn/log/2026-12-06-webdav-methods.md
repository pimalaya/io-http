---
cairn: log
change: webdav-methods
landed: 2026-12-06
---

# The safe WebDAV methods in the redirect and resend sets

The io-webdav port onto io-free found that io-http's two method sets held only RFC 9110's methods. `http_redirect_follow` asked `HttpRedirectDecide` only for a `GET` or a `HEAD`, so a WebDAV discovery, a `PROPFIND`, never reached its host; it now asks for every safe method: GET, HEAD, OPTIONS, TRACE (RFC 9110 §9.2.1), PROPFIND (RFC 4918 §9.1) and REPORT (RFC 3253 §3.6, `DAV:no-modification`, registered safe by RFC 7237 §3). Any other method still never asks, whatever the status, so the owner's ruling 7b holds: a non-idempotent call is never replayed.

The layer sent again a request lost with a reused connection only for GET, HEAD, PUT, DELETE, OPTIONS and TRACE, where master io-webdav resent any method. Its set gains the safe WebDAV methods, PROPFIND and REPORT. The WebDAV writes stay out though their RFCs state most of them idempotent (PROPPATCH, MKCOL, COPY, MOVE, UNLOCK, RFC 4918 §9; MKCALENDAR, RFC 7237 §3): a resent write whose first attempt landed answers misleadingly (a 404 to a DELETE, a 412 to a guarded PUT), and whether to resend writes at all, PUT and DELETE included, is an open owner question. LOCK (RFC 4918 §9.10) and PATCH (RFC 5789 §2) are not idempotent. A request carrying a precondition follows its method's rule as before, another open owner question.

Capabilities moved: layer ("A request lost with a reused connection goes again" and "A redirect is followed only as the host decides" modified, a scenario added to each, the POST scenarios widened to the methods left out).

Verified by tests: `redirect_follow_on_a_propfind_asks_and_keeps_its_body`, `redirect_follow_on_every_safe_method_asks`, `propfind_on_a_lost_reused_connection_is_retried` and `webdav_safe_methods_on_a_lost_reused_connection_are_retried`, seen failing on the code before; `redirect_follow_on_an_unsafe_method_never_asks` and `methods_left_out_on_a_lost_reused_connection_are_not_retried` pin the methods left out; every test of the code before passes unchanged.

Left open: resending writes and the precondition question, both the owner's; io-webdav's ignored tests move once it takes this io-http.
