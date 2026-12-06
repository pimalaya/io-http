---
cairn: change
id: safe-resend
status: landed
created: 2026-12-06
---

# Only safe requests go again on a lost connection

## Why

The webdav-methods change left an owner question open: whether the layer resends writes at all. The layer sent again, once, a request lost with a reused connection (the connection failing after the request was written, before any byte of its response) for GET, HEAD, PUT, DELETE, OPTIONS, TRACE, PROPFIND and REPORT. A PUT or a DELETE lost so may have landed: the server took it, then the connection broke. Its resend then answers misleadingly, a 404 to a landed DELETE, a 412 to a landed guarded PUT, and the API crates' docs had to warn their callers about it.

The owner ruled on 2026-12-06: the layer resends only a request whose method is safe, as Go's net/http does. A write lost so fails with its network error, the `HttpSendError` that `http_send_error` finds, so that the caller decides knowing what happened.

## What

- The layer's resend set becomes the safe methods: GET, HEAD, OPTIONS, TRACE (RFC 9110 §9.2.1, "the GET, HEAD, OPTIONS, and TRACE methods are defined to be safe"), PROPFIND (RFC 4918 §9.1, "This method is both safe and idempotent") and REPORT (RFC 3253 §3.6, postcondition `DAV:no-modification`; registered safe by RFC 7237 §3). PUT and DELETE leave it.
- The resend and the redirect asking of `http_redirect_follow` read one constant, `coroutine::HTTP_SAFE_METHODS` (crate-private), so the two sets cannot drift; `layer::HTTP_IDEMPOTENT_METHODS` (private) is gone.
- A PUT or a DELETE lost with a reused connection fails with the error that lost it: `HttpSendError::Send(Http11SendError::Eof)` for the end of the stream, `HttpSendError::Net` for a reset at the read or a failed write. Nothing else changes: a request lost on a new connection, after a byte of its response, by a timeout or an interruption still never goes again.
- With `HttpLayer::probe` off, a host finds a closed connection only by the request it sends on it, so a write on a connection the server closed while idle now fails where it used to go again.

Every API crate's coroutines go through the layer, so this moves them all: a PUT or a DELETE lost in the keep-alive race now fails with `Net` or `Send(Eof)` instead of being resent. The crates whose docs say a landed PUT or DELETE reads a 404 or a 412 after a resend update them. Capability: layer.
