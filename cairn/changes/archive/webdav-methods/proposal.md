---
cairn: change
id: webdav-methods
status: landed
created: 2026-12-06
---

# The safe WebDAV methods in the redirect and resend sets

## Why

The io-webdav port onto io-free found two gaps in io-http, both from method sets holding only RFC 9110's methods:

- `http_redirect_follow` asked the host's decision (`HttpRedirectDecide`) only for a `GET` or a `HEAD`. A WebDAV discovery is a `PROPFIND`, so its redirect never asked, and a host could not decide it as the owner's ruling 7b of io-free's cairn/changes/family-alignment intends. The ruling's reason for the restriction is that a non-idempotent call is never replayed; the safe methods meet it, whichever RFC defines them.
- The layer sent again, once, a request lost with a reused connection only for RFC 9110's idempotent methods (`HTTP_IDEMPOTENT_METHODS`: GET, HEAD, PUT, DELETE, OPTIONS, TRACE). Master io-webdav resent any method once on a closed connection, so a `PROPFIND` or a `REPORT` lost in the keep-alive race now failed where it used to succeed.

## What

- `http_redirect_follow` asks for the safe methods: GET, HEAD, OPTIONS, TRACE (RFC 9110 §9.2.1), PROPFIND (RFC 4918 §9.1, "This method is both safe and idempotent") and REPORT (RFC 3253 §3.6, whose postcondition `DAV:no-modification` reads "The REPORT method MUST NOT have changed the content or dead properties of any resource"; RFC 7237 §3 registers it safe). Any other method still never asks and never follows, whatever the status: a 307 or 308 on a PUT, a PROPPATCH or a POST fails as before.
- The layer's resend set adds the safe WebDAV methods only, PROPFIND and REPORT, with the same RFC sections (RFC 7237 §3 registering REPORT idempotent too).
- The WebDAV writes stay out of the resend set, though their RFCs state most of them idempotent: PROPPATCH, MKCOL, COPY, MOVE and UNLOCK (RFC 4918 §9.2, §9.3, §9.8, §9.9 and §9.11, each "This method is idempotent, but not safe") and MKCALENDAR (RFC 4791 §5.3.1 silent, registered idempotent by RFC 7237 §3). The reviews of the API ports showed that resending a write whose first attempt landed hands the caller a misleading answer (a 404 to its own landed DELETE, a 412 to its own landed guarded PUT), so whether io-http should resend writes at all, PUT and DELETE included, is an open owner question; the write set does not widen meanwhile. LOCK (RFC 4918 §9.10, "This method is neither idempotent nor safe") and PATCH (RFC 5789 §2, "PATCH is neither safe nor idempotent") would stay out whatever the answer. Methods stay matched case-sensitively (RFC 9110 §9.1).
- Unchanged on purpose: a request carrying a precondition (`If-Match`) follows the same rule as any request of its method; whether a precondition should change it is an open owner question.

Every API crate's coroutines go through the layer and `http_redirect_follow`, so this moves them all: a PROPFIND or a REPORT lost in the keep-alive race now goes again, and a WebDAV discovery's redirect now reaches the host. A host leaving `HttpRedirectDecide` to the layer sees the coroutine's proposal, so io-webdav's discovery, which proposes `Stop`, keeps master's behaviour through the layer. The other API crates send none of the added methods. Capability: layer.
