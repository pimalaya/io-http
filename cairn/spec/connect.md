---
cairn: spec
capability: connect
status: current
---

# CONNECT tunnel

How a tunnel is opened through an HTTP proxy: `rfc9112::connect::http11_connect` (`connect` feature), the HTTP/1.1 `CONNECT` handshake on a stream the caller opened to the proxy, built on the head reader and `HttpAuthBasic`. Plaintext forward proxying (absolute-URI request lines) and proxy authentication other than Basic (Digest, NTLM, Negotiate) are out of scope.

### Requirement: CONNECT request

`rfc9112::connect::http11_connect` SHALL send an authority-form `CONNECT host:port HTTP/1.1` request (RFC 9110 §9.3.6, RFC 9112 §3.2.3) carrying a matching `Host` header, on a stream the caller opened to the proxy, asking only reads and writes of its host. When `HttpAuthBasic` credentials are given it SHALL add a `Proxy-Authorization: Basic` header (RFC 7617) built from them.

#### Scenario: A tunnel to an IMAP server
- GIVEN the host `imap.example.com` and the port 993, no credentials
- WHEN `http11_connect` runs
- THEN it writes `CONNECT imap.example.com:993 HTTP/1.1`, `Host: imap.example.com:993` and a blank line, nothing else

### Requirement: Target host validation

`http11_connect` SHALL accept as host only a non-empty registered name of RFC 3986 §3.2.2 (unreserved characters, percent-encoded octets and sub-delimiters, which covers IPv4 literals) or an IPv6 literal, bare or bracketed, and SHALL fail with `Http11ConnectError::InvalidHost` otherwise, before asking anything of its host. It SHALL write an IPv6 literal between brackets, adding them when missing.

#### Scenario: A bare IPv6 literal
- GIVEN the host `2001:db8::1` and the port 443
- WHEN `http11_connect` runs
- THEN the request line is `CONNECT [2001:db8::1]:443 HTTP/1.1`, the same as for the host `[2001:db8::1]`

#### Scenario: A host holding a line break
- GIVEN a host holding a CR, a LF, a space, a `/`, an `@`, a `:` outside an IPv6 literal, a byte outside ASCII, or an empty host
- WHEN `http11_connect` runs
- THEN it fails with `InvalidHost` and nothing is written

### Requirement: Response handling

`http11_connect` SHALL read the response head with `http11_headers_read`, bounded to `HTTP_DEFAULT_MAX_HEADERS_LEN` (64 KiB) terminator included, which consumes the head and no further, skips interim `1xx` responses (101 excepted) and reads the status from the head alone. It SHALL treat any 2xx status as an open tunnel, ignoring a `Content-Length` or a `Transfer-Encoding` it carries, and fail with `Refused` carrying the status code otherwise. The end of the stream inside the head SHALL fail with `Eof`, a host failure with `Net`, and any other failure of the head (a head that does not parse, one over the bound, too many interim responses) with `Head`, the head reader's error kept as its source.

#### Scenario: A refusal followed by more bytes
- GIVEN one read bringing a `407` head and, past its blank line, a `200` one
- WHEN `http11_connect` reads
- THEN it fails with `Refused(407)` and the bytes past the first head stay unread

#### Scenario: An interim response first
- GIVEN one read bringing `HTTP/1.1 100 Continue`, then a `200` head, then tunnel bytes
- WHEN `http11_connect` reads
- THEN the tunnel is open and the tunnel bytes stay unread

#### Scenario: The head bound
- GIVEN a head whose blank line ends at byte 64 KiB, or one byte later
- WHEN `http11_connect` reads
- THEN the first opens the tunnel, the second fails with `Head` holding `TooLarge`

### Requirement: Credential redaction

`http11_connect` SHALL render the request when it writes it, handing it to its host, and SHALL never log it. The request SHALL be sized exactly before the encoded credentials go in (`HttpAuthBasic::authorization_len`), and they SHALL be written into it directly (`HttpAuthBasic::write_authorization`), so that the one buffer holding them is the one handed to the host, whose it is to wipe.

#### Scenario: A request with credentials
- GIVEN credentials `user` and `pass`
- WHEN the request is rendered
- THEN its capacity equals its length
