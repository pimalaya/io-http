---
cairn: delta
change: safe-resend
---

## ADDED Requirements

## MODIFIED Requirements

### Requirement: A request lost with a reused connection goes again

A request whose reused connection was lost before any byte of its response came (its write failed, or its first read met the end of the stream or a host failure such as a reset with nothing read) SHALL be sent again once, on a new connection, when its method is safe, the request not copied, as Go's net/http does. The methods sent again SHALL be the safe ones, matched case-sensitively, the same set `http_redirect_follow` asks about, held in one constant so that the two cannot drift: GET, HEAD, OPTIONS and TRACE (RFC 9110 §9.2.1), PROPFIND (RFC 4918 §9.1, "both safe and idempotent") and REPORT (RFC 3253 §3.6, read-only by its `DAV:no-modification` postcondition, registered safe by RFC 7237 §3). A write SHALL never be sent again, idempotent or not: PUT and DELETE (idempotent by RFC 9110 §9.2.2), the WebDAV writes (PROPPATCH, MKCOL, COPY, MOVE and UNLOCK, idempotent by RFC 4918 §9.2, §9.3, §9.8, §9.9 and §9.11; MKCALENDAR, RFC 7237 §3), LOCK (RFC 4918 §9.10, "neither idempotent nor safe"), PATCH (RFC 5789 §2) and POST. Its first attempt may have landed, and a resend would answer misleadingly (a 404 to a landed DELETE, a 412 to a landed guarded PUT): it SHALL fail with the error that lost it, `Send(Eof)` for the end of the stream and `Net` for a host failure, which `http_send_error` finds, so that its caller decides knowing what happened. A request lost on a new connection, a request lost after a byte of its response came, a timeout and an interruption SHALL never be sent again. The same SHALL hold for `HttpStreamOpen`.

#### Scenario: The keep-alive race
- GIVEN a server closing a kept-alive connection as the next GET arrives
- WHEN the layer finds the end of the stream before any byte of the response
- THEN it closes the connection and sends the GET on a new one; so it does for a HEAD, an OPTIONS and a TRACE

#### Scenario: A PROPFIND lost
- GIVEN the same race for a PROPFIND carrying a body
- WHEN the layer finds the end of the stream
- THEN it sends the PROPFIND, its body included, on a new connection; so it does for a REPORT

#### Scenario: A PUT lost
- GIVEN the same race for a PUT or a DELETE, the connection lost at the end of the stream, a reset at the read or a failed write
- WHEN the layer finds the connection lost
- THEN the request fails with `Send(Eof)` or `Net`, which `http_send_error` finds, written once and no new connection opened for it

#### Scenario: A POST lost
- GIVEN the same race for a POST, a PATCH, a lowercase `propfind`, or a WebDAV write (PROPPATCH, MKCOL, COPY, MOVE, LOCK, UNLOCK, MKCALENDAR)
- WHEN the layer finds the end of the stream
- THEN the request fails with `Eof`, never sent twice

### Requirement: A redirect is followed only as the host decides

`HttpRedirectDecide` SHALL ask the host about a redirect a coroutine may follow (`HttpRedirectDecideParams`: status, method, the URL redirected and its target, whether the target keeps the origin, and the coroutine's proposal), its reply an `HttpRedirectDecision` (`Stop`, `FollowWithoutAuth`, `FollowWithAuth`). It SHALL belong to the `Http` vocabulary, and `HttpLayer::answer` SHALL reply the proposal, so that a host leaving it to the layer sees no change and a host matching it first decides. `http_redirect_follow` SHALL ask it only for a request of a safe method answered with a 301, 302, 303, 307 or 308 whose location resolves, the safe methods being, matched case-sensitively, GET, HEAD, OPTIONS and TRACE (RFC 9110 §9.2.1), PROPFIND (RFC 4918 §9.1, "both safe and idempotent") and REPORT (RFC 3253 §3.6, `DAV:no-modification`, registered safe by RFC 7237 §3), the set the layer resends a request lost with a reused connection with; a request of any other method SHALL never ask and never follow, idempotent or not, so that a request changing the server's state is never sent again elsewhere. On a decision to follow, the next exchange SHALL be the one sent, to the target, its method, body, profile and body bound kept, its `Host` regenerated from the target, and its `Authorization` and `Cookie` kept only on `FollowWithAuth`; `Stop` SHALL leave the response as the answer. The coroutine SHALL keep its own bound on the redirects it follows whatever the host decides. The `Debug` of the params SHALL show both URLs redacted.

#### Scenario: The layer replies the proposal
- GIVEN a coroutine proposing `FollowWithAuth` for a same-origin 301, its host leaving the request to the layer
- WHEN the coroutine follows the redirect
- THEN the next request goes on the connection of the origin with its `Authorization`

#### Scenario: A host deciding without the credentials
- GIVEN a GET carrying `Authorization`, `Cookie` and `Accept`, redirected to another origin, its host deciding `FollowWithoutAuth`
- WHEN the coroutine follows
- THEN the next request carries `Accept`, neither `Authorization` nor `Cookie`

#### Scenario: A WebDAV discovery redirected
- GIVEN a PROPFIND carrying a body, answered with a 301 to another origin, its host deciding `FollowWithoutAuth`
- WHEN the coroutine looks at the response
- THEN the host is asked once with the method `PROPFIND`, and the next request is a PROPFIND to the target with the same body, without the credentials

#### Scenario: A host stopping
- GIVEN a coroutine proposing `FollowWithAuth`, its host deciding `Stop`
- WHEN the coroutine asks
- THEN it follows nothing

#### Scenario: A POST redirected
- GIVEN a POST, or a PUT, DELETE, PATCH, PROPPATCH, MKCOL, COPY, MOVE, LOCK, UNLOCK, MKCALENDAR or lowercase `propfind`, answered with a 301, 302, 303, 307 or 308
- WHEN the coroutine looks at the response
- THEN the host is never asked and nothing is followed

## REMOVED Requirements
