---
cairn: delta
change: review-classes
---

## ADDED Requirements

### Requirement: A refusal is told from a failure of the exchange

`HttpSendError::is_refused` SHALL be `true` for a request refused before any byte of it was sent, no connection opened for it: a URL scheme other than `http` and `https` (`UrlUnsupportedScheme`), a URL with no host (`UrlMissingHost`), a head that cannot be serialised (`Send(InvalidRequest)`), a stream the host does not hold (`UnknownStream`). It SHALL be `false` for a failure of the exchange itself: `Connect`, `Net`, and any other `Send`. Sent again as it is, a refused request is refused again.

#### Scenario: Five failures through the layer
- GIVEN requests to `ftp://example.com/`, with a header value holding a line break, to an origin refusing the connect, to one resetting the connection after the request, and to one answering a response that does not parse
- WHEN each is sent through the layer
- THEN the first two read as refused, the other three (`Connect`, `Net`, `Send`) do not

## MODIFIED Requirements

### Requirement: Debug output redacts secrets

The `Debug` of a request and of a response SHALL redact the URL's userinfo and query values and the values of the sensitive headers, show a `Location` header with its userinfo and query values redacted (a relative reference keeping its path, one starting with `//` redacted whole), and print a body as its length. The `Debug` of `HttpRedirect` and of `HttpWellKnownOutput` SHALL show their URL redacted the same way, their fields keeping it whole. Bearer and basic credentials SHALL keep their secret in a `SecretString`, redacted from their `Debug`.

#### Scenario: A response setting a cookie
- GIVEN a response with `Set-Cookie: sid=abc123` and a token in its body
- WHEN it is printed with `{:?}`
- THEN neither `abc123` nor the token appears, the content type and the body length do

#### Scenario: A redirect to a URL carrying secrets
- GIVEN a `302` to `https://alice:hunter2@other.example.com/x?token=s3cr3t`
- WHEN the response, its `HttpRedirect` and the well-known output of a probe answered with it are printed with `{:?}`
- THEN neither `hunter2` nor `s3cr3t` appears, `other.example.com/x` does

### Requirement: No credential reaches a log line

The exchange SHALL log the request and response with the URL's userinfo and query values, the values of `Authorization`, `Proxy-Authorization`, `Cookie`, `Set-Cookie`, `WWW-Authenticate` and `Proxy-Authenticate`, the userinfo and query values of a `Location`, and every body redacted.

#### Scenario: A request carrying secrets
- GIVEN a request with a password in its URL, a token in its query and its `Authorization`, and a response setting a cookie
- WHEN it is exchanged with trace logging
- THEN no secret appears in the log lines, the names still do

## REMOVED Requirements
