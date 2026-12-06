---
cairn: delta
change: http-url-log
---

## ADDED Requirements

### Requirement: A URL is shown redacted for a log line

`rfc3986::redact::HttpUrlLog` SHALL show a URL or a URL reference with its userinfo marked `[REDACTED]@`, each query value redacted behind its key (a pair without `=` redacted whole) and no fragment, the scheme, host, port and path kept, the same way as the `Debug` of a request shows its URL. A reference that does not parse as a URL SHALL keep its path when it starts with a single `/`, and SHALL be redacted whole otherwise. Its `Display` SHALL print it bare and its `Debug` between quotes, the control characters, quotes and backslashes of a reference escaped.

#### Scenario: A URL holding a password and a token
- GIVEN `https://alice:hunter2@example.com:8443/a/b?token=s3cr3t&page=2&bare#frag`
- WHEN it is printed through `HttpUrlLog` with `{}` and `{:?}`
- THEN both show `https://[REDACTED]@example.com:8443/a/b?token=[REDACTED]&page=[REDACTED]&[REDACTED]`, the second between quotes

#### Scenario: References that are not URLs
- GIVEN `/x?token=s3cr3t#frag`, `//alice:hunter2@example.com/x` and `x?token=s3cr3t`
- WHEN each is printed through `HttpUrlLog`
- THEN the first shows `/x?token=[REDACTED]`, the other two `[REDACTED]`

## MODIFIED Requirements

### Requirement: Debug output redacts secrets

The `Debug` of a request and of a response SHALL redact the URL's userinfo and query values and the values of the sensitive headers, show a `Location` header as `HttpUrlLog` shows it (a path starting with a single `/` keeping its path, any other relative reference redacted whole), and print a body as its length. The `Debug` of `HttpRedirect` and of `HttpWellKnownOutput` SHALL show their URL redacted the same way, their fields keeping it whole. Bearer and basic credentials SHALL keep their secret in a `SecretString`, redacted from their `Debug`.

#### Scenario: A response setting a cookie
- GIVEN a response with `Set-Cookie: sid=abc123` and a token in its body
- WHEN it is printed with `{:?}`
- THEN neither `abc123` nor the token appears, the content type and the body length do

#### Scenario: A redirect to a URL carrying secrets
- GIVEN a `302` to `https://alice:hunter2@other.example.com/x?token=s3cr3t`
- WHEN the response, its `HttpRedirect` and the well-known output of a probe answered with it are printed with `{:?}`
- THEN neither `hunter2` nor `s3cr3t` appears, `other.example.com/x` does

### Requirement: Server-sent events over the std client

`HttpClientStd::send_streaming` SHALL open a stream for its request, unbounded, and SHALL fail with `StreamingNotChunked` when the response's `Transfer-Encoding` is not `chunked` alone: the layer streams a body with another coding (`gzip, chunked`) still coded, which the event parser cannot read. `SseStream::next_frame` SHALL parse the pieces of the body into events, and SHALL give `None`, then always, once the body ended or the connection closed, or after an error.

#### Scenario: An event split across two chunks
- GIVEN an event whose data line spans two chunks
- WHEN the stream is read
- THEN it gives the whole event

#### Scenario: A compressed event stream
- GIVEN a response with `Transfer-Encoding: gzip, chunked`
- WHEN the std client opens it with `send_streaming`
- THEN it fails with `StreamingNotChunked`

## REMOVED Requirements
