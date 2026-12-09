---
cairn: spec
capability: messages
status: current
---

# Messages and helpers

The version-agnostic pieces around the exchanges: requests and responses (RFC 9110), authorization values (RFC 6750, RFC 7617), authentication challenges, URL building and query parameters (RFC 3986), and well-known probes (RFC 8615).

### Requirement: Debug output redacts secrets

The `Debug` of a request and of a response SHALL redact the URL's userinfo and query values and the values of the sensitive headers, show a `Location` header as `HttpUrlLog` shows it (a path starting with a single `/` keeping its path, any other relative reference redacted whole), and print a body as its length. Without the `url` feature, `HttpUrlLog` SHALL parse no URL: an absolute URL SHALL be redacted whole, as any reference that is not a path. The `Debug` of `HttpRedirect` and of `HttpWellKnownOutput` SHALL show their URL redacted the same way, their fields keeping it whole. Bearer and basic credentials SHALL keep their secret in a `SecretString`, redacted from their `Debug`.

#### Scenario: A response setting a cookie
- GIVEN a response with `Set-Cookie: sid=abc123` and a token in its body
- WHEN it is printed with `{:?}`
- THEN neither `abc123` nor the token appears, the content type and the body length do

#### Scenario: A redirect to a URL carrying secrets
- GIVEN a `302` to `https://alice:hunter2@other.example.com/x?token=s3cr3t`
- WHEN the response, its `HttpRedirect` and the well-known output of a probe answered with it are printed with `{:?}`
- THEN neither `hunter2` nor `s3cr3t` appears, `other.example.com/x` does

#### Scenario: An absolute URL without the url feature
- GIVEN io-http built without `url`
- WHEN `HttpUrlLog("https://alice:hunter2@example.com/x")` is shown
- THEN it reads `[REDACTED]`

### Requirement: Basic credentials keep the password wrapped

`HttpAuthBasic::new` SHALL take the password as a `SecretString` and SHALL refuse a username holding a colon with `HttpAuthBasicError::UsernameColon` (RFC 7617 §2). The `user:password` pair SHALL be built in a buffer of exact capacity wiped on drop, and `to_authorization` SHALL build its value at its exact size; `write_authorization` SHALL not reallocate a buffer holding `authorization_len` bytes of room.

#### Scenario: A username holding a colon
- GIVEN the username `a:b`
- WHEN `HttpAuthBasic::new` builds credentials from it
- THEN it fails with `UsernameColon`

### Requirement: Header lookups ignore case

`HttpResponse::header` SHALL return the first header whose name matches, case-insensitively; response header names SHALL be stored lowercased.

#### Scenario: Two headers of one name
- GIVEN `X-Foo: first` then `x-foo: second`
- WHEN `x-foo` is looked up
- THEN it is `first`

### Requirement: Challenges are parsed whatever their shape

`HttpChallenge::parse_all` SHALL split a `WWW-Authenticate` value into challenges, telling a parameter from a new scheme by the `=` after its first token, keeping quoted commas, skipping `token68` blobs, and SHALL never return a scheme or a parameter without a name.

#### Scenario: Two challenges
- GIVEN `Basic realm="a, b", Bearer error="invalid_token"`
- WHEN it is parsed
- THEN it gives `basic` with realm `a, b`, and `bearer` with its error

### Requirement: URL segments are encoded one by one

`http_url_build` SHALL append each segment to a base URL encoded on its own, and SHALL refuse a dot segment, tabs and line breaks included, so that no segment climbs out of the base.

#### Scenario: A segment hiding a dot segment
- GIVEN a segment `.\t.`
- WHEN it is appended
- THEN the build fails

### Requirement: Query parameters are serialized or refused

Behind the `serde` feature, `rfc3986::query::http_query_serialize` SHALL flatten a struct into `(key, value)` pairs in field order, the keys being the serde field names: a scalar or a unit enum variant gives one pair, `None` and an empty sequence give none, a sequence gives one pair per element under its key, and a newtype is transparent. A value that is not such a struct, or a field that is not one of those, SHALL fail the whole call with `HttpQuerySerializeError::UnsupportedShape`, never give a shorter list. `http_query_field_serialize` SHALL apply the field rules to one value under a given key. `http_query_append` SHALL append the pairs to a URL percent-encoded, and SHALL leave the URL as it was when there is no pair or when the serialization fails.

#### Scenario: A page token beside a nested struct
- GIVEN a parameter struct holding a page token and a field that is itself a struct
- WHEN it is serialized
- THEN the call fails with `UnsupportedShape`, and no pair is returned

#### Scenario: Nothing set
- GIVEN a parameter struct whose options are all `None` and whose sequences are empty
- WHEN it is appended to `https://example.com/api/v1/colors`
- THEN the URL is unchanged, without a trailing `?`

### Requirement: A well-known probe tells its redirect

`http_well_known_request` SHALL build a GET on `/.well-known/{service}` keeping the base's scheme, host and port, and `http_well_known` SHALL send it with `HttpSend` and give the last response with the target of the last redirect and whether it keeps the probe's origin, when the probe was redirected. A redirect SHALL ask `HttpRedirectDecide` proposing `Stop`, so that through the layer the 3xx is the response; a host deciding to follow SHALL make the probe follow, `HTTP_WELL_KNOWN_MAX_REDIRECTS` (5) times at most, the next redirect then coming back unasked.

#### Scenario: A redirect to the service
- GIVEN a probe answered `301` with `Location: /caldav`
- WHEN it completes
- THEN its redirect URL ends in `/caldav`, same origin

#### Scenario: A host following every redirect
- GIVEN a server redirecting every request, and a host deciding `FollowWithAuth` each time
- WHEN the probe runs
- THEN the host is asked five times, and the sixth 301 comes back as the response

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

### Requirement: An invalid base URL is shown redacted

The `Display` and `Debug` of `HttpUrlBuildError::InvalidBaseUrl` and `HttpWellKnownError::InvalidBaseUrl` SHALL show the base URL as `HttpUrlLog` shows it, the field keeping it whole.

#### Scenario: A typo beside a password
- GIVEN the base `https://alice:hunter2@exa mple.com/`
- WHEN building a URL or a well-known request from it fails
- THEN neither the message nor the `Debug` holds `hunter2`
