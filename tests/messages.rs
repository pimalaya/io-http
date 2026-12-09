//! # Messages and helpers
//!
//! The version-agnostic pieces around the exchanges: requests, responses,
//! status codes and challenges (RFC 9110), the HTTP/1.1 head (RFC 9112),
//! authorization values (RFC 6750, RFC 7617), URL building and redaction
//! (RFC 3986).

extern crate alloc;

mod challenge {

    use io_http::rfc9110::challenge::HttpChallenge;

    #[test]
    fn single_challenge_with_params() {
        let challenges = HttpChallenge::parse_all(
            r#"Bearer resource_metadata="https://api.example.com/.well-known/oauth-protected-resource""#,
        );

        assert_eq!(challenges.len(), 1);
        assert_eq!(challenges[0].scheme, "bearer");
        assert_eq!(
            challenges[0].param("Resource_Metadata"),
            Some("https://api.example.com/.well-known/oauth-protected-resource"),
        );
    }

    #[test]
    fn multiple_challenges_share_the_comma_separator() {
        let challenges = HttpChallenge::parse_all(
            r#"Basic realm="carddav.example.com", Bearer, Digest qop="auth,auth-int""#,
        );

        assert_eq!(challenges.len(), 3);
        assert_eq!(challenges[0].scheme, "basic");
        assert_eq!(challenges[0].param("realm"), Some("carddav.example.com"));
        assert_eq!(challenges[1].scheme, "bearer");
        assert!(challenges[1].params.is_empty());
        // NOTE: the quoted comma does not split the digest parameter.
        assert_eq!(challenges[2].param("qop"), Some("auth,auth-int"));
    }

    #[test]
    fn token68_blobs_are_not_parameters() {
        let challenges = HttpChallenge::parse_all("Negotiate YWJjZGVmZw==, Basic realm=dav");

        assert_eq!(challenges.len(), 2);
        assert_eq!(challenges[0].scheme, "negotiate");
        assert!(challenges[0].params.is_empty());
        assert_eq!(challenges[1].param("realm"), Some("dav"));
    }

    #[test]
    fn quoted_space_past_first_parameter_stays_in_challenge() {
        let challenges = HttpChallenge::parse_all(
            r#"Bearer realm="example", error="invalid_token", error_description="The access token expired""#,
        );

        assert_eq!(challenges.len(), 1, "got {challenges:?}");
        assert_eq!(challenges[0].scheme, "bearer");
        assert_eq!(challenges[0].param("realm"), Some("example"));
        assert_eq!(challenges[0].param("error"), Some("invalid_token"));
        assert_eq!(
            challenges[0].param("error_description"),
            Some("The access token expired"),
        );
    }

    #[test]
    fn blanks_around_equal_sign_stay_in_challenge() {
        let challenges = HttpChallenge::parse_all(
            "Bearer realm = \"a b\", scope\t=\t\"openid profile\", Basic realm = dav",
        );

        assert_eq!(challenges.len(), 2, "got {challenges:?}");
        assert_eq!(challenges[0].param("realm"), Some("a b"));
        assert_eq!(challenges[0].param("scope"), Some("openid profile"));
        assert_eq!(challenges[1].scheme, "basic");
        assert_eq!(challenges[1].param("realm"), Some("dav"));
    }

    #[test]
    fn quoted_escapes_resolve() {
        let challenges = HttpChallenge::parse_all(r#"Basic realm="a \"quoted\" realm""#);
        assert_eq!(challenges[0].param("realm"), Some(r#"a "quoted" realm"#));
    }
}

#[cfg(feature = "url")]
mod request {
    use alloc::format;

    use io_http::rfc9110::request::*;
    use url::Url;

    #[test]
    fn get_method_and_empty_body() {
        let url = Url::parse("http://example.com/path").unwrap();
        let req = HttpRequest::get(url);
        assert_eq!(req.method, "GET");
        assert!(req.body.is_empty());
        assert!(req.headers.is_empty());
    }

    #[test]
    fn header_appended() {
        let url = Url::parse("http://example.com/").unwrap();
        let req = HttpRequest::get(url)
            .header("Host", "example.com")
            .header("Accept", "text/html");
        assert_eq!(req.headers.len(), 2);
        assert_eq!(req.headers[0], ("Host".into(), "example.com".into()));
        assert_eq!(req.headers[1], ("Accept".into(), "text/html".into()));
    }

    #[test]
    fn body_replaces() {
        let url = Url::parse("http://example.com/").unwrap();
        let req = HttpRequest::get(url).body(b"hello".to_vec());
        assert_eq!(req.body, b"hello");
    }

    #[test]
    fn debug_redacts_sensitive_headers() {
        let url = Url::parse("http://example.com/").unwrap();
        let req = HttpRequest::get(url)
            .header("Host", "example.com")
            .header("Authorization", "Bearer secret-token")
            .header("Cookie", "session=abc123");
        let debug = format!("{req:?}");
        assert!(debug.contains("[REDACTED]"), "expected redaction marker");
        assert!(
            !debug.contains("secret-token"),
            "token must not appear in debug"
        );
        assert!(
            !debug.contains("abc123"),
            "cookie value must not appear in debug"
        );
        assert!(
            debug.contains("example.com"),
            "non-sensitive header value must appear"
        );
    }

    #[test]
    fn debug_redacts_url_userinfo_and_query_values() {
        let url = "https://user:pw@example.com:8443/a/b?token=abc123&page=2&bare#frag";
        let req = HttpRequest::get(Url::parse(url).unwrap());
        let debug = format!("{req:?}");

        let url = "https://[REDACTED]@example.com:8443/a/b\
                   ?token=[REDACTED]&page=[REDACTED]&[REDACTED]";
        assert!(debug.contains(&format!("url: \"{url}\",")), "got {debug}");
    }

    #[test]
    fn debug_keeps_url_without_secrets() {
        let req = HttpRequest::get(Url::parse("http://example.com/a/b").unwrap());
        let debug = format!("{req:?}");

        assert!(
            debug.contains("url: \"http://example.com/a/b\","),
            "got {debug}"
        );
    }
}

mod response {
    use alloc::{format, vec};

    use io_http::rfc9110::{response::*, status::HttpStatusCode};

    #[test]
    fn header_case_insensitive() {
        let response = HttpResponse {
            status: HttpStatusCode(200),
            version: String::new(),
            headers: vec![("Content-Type".into(), "text/html".into())],
            body: vec![],
        };
        assert_eq!(response.header("content-type"), Some("text/html"));
        assert_eq!(response.header("CONTENT-TYPE"), Some("text/html"));
        assert_eq!(response.header("Content-Type"), Some("text/html"));
    }

    #[test]
    fn header_missing_returns_none() {
        let response = HttpResponse {
            status: HttpStatusCode(200),
            version: String::new(),
            headers: vec![],
            body: vec![],
        };
        assert_eq!(response.header("x-missing"), None);
    }

    #[test]
    fn header_returns_first_match() {
        let response = HttpResponse {
            status: HttpStatusCode(200),
            version: String::new(),
            headers: vec![
                ("X-Foo".into(), "first".into()),
                ("x-foo".into(), "second".into()),
            ],
            body: vec![],
        };
        assert_eq!(response.header("x-foo"), Some("first"));
    }

    #[test]
    fn debug_redacts_sensitive_headers_and_body() {
        let response = HttpResponse {
            status: HttpStatusCode(200),
            version: "HTTP/1.1".into(),
            headers: vec![
                ("set-cookie".into(), "sid=abc123".into()),
                ("content-type".into(), "application/json".into()),
            ],
            body: br#"{"access_token":"secret-token"}"#.to_vec(),
        };
        let debug = format!("{response:?}");

        assert!(!debug.contains("abc123"), "got {debug}");
        assert!(!debug.contains("secret-token"), "got {debug}");
        assert!(debug.contains("application/json"), "got {debug}");
        assert!(debug.contains("body: [31 bytes]"), "got {debug}");
    }

    /// A location, absolute or relative, keeps its host and path but not
    /// its userinfo nor its query values.
    #[cfg(feature = "url")]
    #[test]
    fn debug_redacts_the_location_userinfo_and_query() {
        let locations = [
            "https://alice:hunter2@other.example.com/x?token=s3cr3t#frag",
            "/x?token=s3cr3t",
            "//alice:hunter2@other.example.com/x",
        ];

        let shown = [
            "\"https://[REDACTED]@other.example.com/x?token=[REDACTED]\"",
            "\"/x?token=[REDACTED]\"",
            "\"[REDACTED]\"",
        ];

        for (location, shown) in locations.into_iter().zip(shown) {
            let response = HttpResponse {
                status: HttpStatusCode(302),
                version: "HTTP/1.1".into(),
                headers: vec![("location".into(), location.into())],
                body: Vec::new(),
            };
            let debug = format!("{response:?}");

            assert!(!debug.contains("hunter2"), "got {debug}");
            assert!(!debug.contains("s3cr3t"), "got {debug}");
            assert!(
                debug.contains(&format!("(\"location\", {shown})")),
                "got {debug}"
            );
        }
    }
}

#[cfg(feature = "client")]
mod send {
    use alloc::{format, vec, vec::Vec};

    use io_http::rfc9110::{response::HttpResponse, send::*, status::HttpStatusCode};
    use url::Url;

    /// A redirect to a URL holding a password and a token prints neither.
    #[test]
    fn debug_redacts_the_redirect_userinfo_and_query() {
        let location = "https://alice:hunter2@other.example.com/x?token=s3cr3t";
        let response = HttpResponse {
            status: HttpStatusCode(302),
            version: "HTTP/1.1".into(),
            headers: vec![("Location".into(), location.into())],
            body: Vec::new(),
        };

        let request_url = Url::parse("https://example.com/").unwrap();
        let redirect = HttpRedirect::from_response(&request_url, &response).unwrap();
        assert_eq!(redirect.url.as_str(), location);

        let debug = format!("{redirect:?}");
        assert!(!debug.contains("hunter2"), "{debug}");
        assert!(!debug.contains("s3cr3t"), "{debug}");
        assert!(debug.contains("other.example.com/x"), "{debug}");
    }
}

mod status {
    use io_http::rfc9110::status::*;

    #[test]
    fn success_range() {
        assert!(HttpStatusCode(200).is_success());
        assert!(HttpStatusCode(204).is_success());
        assert!(HttpStatusCode(299).is_success());
        assert!(!HttpStatusCode(199).is_success());
        assert!(!HttpStatusCode(300).is_success());
    }

    #[test]
    fn redirection_range() {
        assert!(HttpStatusCode(300).is_redirection());
        assert!(HttpStatusCode(301).is_redirection());
        assert!(HttpStatusCode(399).is_redirection());
        assert!(!HttpStatusCode(299).is_redirection());
        assert!(!HttpStatusCode(400).is_redirection());
    }
}

#[cfg(feature = "url")]
mod http11_request {
    use alloc::{format, string::String};

    use io_http::rfc9110::request::HttpRequest;
    use url::Url;

    fn serialize(req: &HttpRequest) -> String {
        String::from_utf8(req.to_http_11_vec().unwrap()).unwrap()
    }

    #[test]
    fn host_generated_from_url() {
        let req = HttpRequest::get(Url::parse("https://example.com/x").unwrap());
        assert!(serialize(&req).contains("host: example.com\r\n"));
    }

    #[test]
    fn host_keeps_non_default_port() {
        let req = HttpRequest::get(Url::parse("https://example.com:8843/").unwrap());
        assert!(serialize(&req).contains("host: example.com:8843\r\n"));
    }

    #[test]
    fn host_omits_default_port() {
        let req = HttpRequest::get(Url::parse("https://example.com:443/").unwrap());
        assert!(serialize(&req).contains("host: example.com\r\n"));
    }

    #[test]
    fn host_not_duplicated_when_set_by_caller() {
        let req = HttpRequest::get(Url::parse("https://example.com/").unwrap())
            .header("Host", "override.example");
        let message = serialize(&req);
        assert!(message.contains("Host: override.example\r\n"));
        assert!(!message.contains("host: example.com\r\n"));
    }

    #[test]
    fn no_char_adds_a_line_to_the_head() {
        let request = || {
            let url = Url::parse("https://example.com/").unwrap();
            HttpRequest::get(url).header("X-A", "1")
        };

        let line_ends = |bytes: &[u8]| bytes.iter().filter(|b| b"\r\n".contains(b)).count();
        let expected = line_ends(&request().to_http_11_vec().unwrap());

        for c in (0..=0xFFu8).map(char::from) {
            let mut method = request();
            method.method = format!("GE{c}T");
            let name = request().header(format!("X-{c}B"), "1");
            let value = request().header("X-B", format!("1{c}"));

            for (request, added) in [(method, 0), (name, 2), (value, 2)] {
                if let Ok(bytes) = request.to_http_11_vec() {
                    assert_eq!(line_ends(&bytes), expected + added, "{c:?}");
                }
            }
        }
    }
}

mod bearer {
    use alloc::format;

    use io_http::rfc6750::bearer::*;
    use secrecy::ExposeSecret;

    #[test]
    fn to_authorization_rfc_example() {
        let token = HttpAuthBearer::new("mF_9.B5f-4.1JqM");
        assert_eq!(token.to_authorization(), "Bearer mF_9.B5f-4.1JqM");
    }

    #[test]
    fn to_authorization_has_bearer_prefix() {
        let token = HttpAuthBearer::new("sometoken");
        assert!(token.to_authorization().starts_with("Bearer "));
    }

    #[test]
    fn from_authorization_roundtrip() {
        let original = HttpAuthBearer::new("eyJhbGciOiJSUzI1NiJ9.example");
        let header = original.to_authorization();
        let parsed = HttpAuthBearer::from_authorization(&header).unwrap();
        assert_eq!(parsed, original);
    }

    #[test]
    fn from_authorization_missing_prefix() {
        assert!(matches!(
            HttpAuthBearer::from_authorization("Basic dXNlcjpwYXNz"),
            Err(HttpAuthBearerError::MissingPrefix)
        ));
    }

    #[test]
    fn from_authorization_jwt_shaped_token() {
        let value = "Bearer header.payload.signature";
        let token = HttpAuthBearer::from_authorization(value).unwrap();
        assert_eq!(token.expose_secret(), "header.payload.signature");
    }

    #[test]
    fn debug_redacts_token() {
        let token = HttpAuthBearer::new("super-secret-token");
        let debug = format!("{token:?}");
        assert!(
            !debug.contains("super-secret-token"),
            "token must not appear in debug"
        );
        assert!(debug.contains("[REDACTED]"));
    }
}

mod basic {
    use alloc::format;

    use io_http::rfc7617::basic::*;
    use secrecy::{ExposeSecret, SecretString};

    fn basic(username: &str, password: &str) -> HttpAuthBasic {
        HttpAuthBasic::new(username, SecretString::from(password)).unwrap()
    }

    #[test]
    fn to_authorization_rfc_test_vector() {
        let creds = basic("Aladdin", "open sesame");
        assert_eq!(
            creds.to_authorization(),
            "Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ=="
        );
    }

    #[test]
    fn to_authorization_has_basic_prefix() {
        let creds = basic("user", "pass");
        assert!(creds.to_authorization().starts_with("Basic "));
    }

    /// The value is built at its exact size, so no reallocation left a
    /// copy of the encoded credentials behind.
    #[test]
    fn to_authorization_is_sized_exactly() {
        let value = basic("Aladdin", "open sesame").to_authorization();
        assert_eq!(value.capacity(), value.len());
    }

    /// With room for the value, the buffer it is appended to is not
    /// reallocated.
    #[test]
    fn write_authorization_fills_its_room() {
        let creds = basic("user", "pass");
        let mut out = Vec::with_capacity(creds.authorization_len());
        let room = out.capacity();
        creds.write_authorization(&mut out);
        assert_eq!(out.capacity(), room);
        assert_eq!(out, creds.to_authorization().as_bytes());
    }

    /// RFC 7617 §2: the user-id ends at the first colon, so a username
    /// cannot hold one.
    #[test]
    fn username_with_colon_is_refused() {
        let creds = HttpAuthBasic::new("a:b", SecretString::from("pass"));
        assert_eq!(creds.err(), Some(HttpAuthBasicError::UsernameColon));
    }

    #[test]
    fn to_authorization_empty_password() {
        let creds = basic("user", "");
        let value = creds.to_authorization();
        let decoded = HttpAuthBasic::from_authorization(&value).unwrap();
        assert_eq!(decoded.username, "user");
        assert_eq!(decoded.password.expose_secret(), "");
    }

    #[test]
    fn from_authorization_roundtrip() {
        let original = basic("user@example.com", "p@$$w0rd!");
        let header = original.to_authorization();
        let parsed = HttpAuthBasic::from_authorization(&header).unwrap();
        assert_eq!(parsed, original);
    }

    #[test]
    fn from_authorization_colon_in_password() {
        let original = basic("user", "pa:ss:word");
        let parsed = HttpAuthBasic::from_authorization(&original.to_authorization()).unwrap();
        assert_eq!(parsed.username, "user");
        assert_eq!(parsed.password.expose_secret(), "pa:ss:word");
    }

    #[test]
    fn from_authorization_missing_prefix() {
        assert!(matches!(
            HttpAuthBasic::from_authorization("Bearer token"),
            Err(HttpAuthBasicError::MissingPrefix)
        ));
    }

    #[test]
    fn from_authorization_invalid_base64() {
        assert!(matches!(
            HttpAuthBasic::from_authorization("Basic !!!not-b64!!!"),
            Err(HttpAuthBasicError::InvalidBase64)
        ));
    }

    /// The payload decodes leniently: a missing padding is accepted, data
    /// after the padding is not.
    #[test]
    fn from_authorization_lenient_padding() {
        // NOTE: base64("u:p") = "dTpw", base64("u:") = "dTo=".
        let parsed = HttpAuthBasic::from_authorization("Basic dTo").unwrap();
        assert_eq!(parsed.username, "u");
        assert_eq!(parsed.password.expose_secret(), "");

        assert!(matches!(
            HttpAuthBasic::from_authorization("Basic dTo=dTpw"),
            Err(HttpAuthBasicError::InvalidBase64)
        ));
    }

    #[test]
    fn from_authorization_missing_colon() {
        // NOTE: base64("nocolon") = "bm9jb2xvbg=="
        assert!(matches!(
            HttpAuthBasic::from_authorization("Basic bm9jb2xvbg=="),
            Err(HttpAuthBasicError::MissingColon)
        ));
    }

    #[test]
    fn debug_redacts_password() {
        let creds = basic("alice", "hunter2");
        let debug = format!("{creds:?}");
        assert!(
            !debug.contains("hunter2"),
            "password must not appear in debug"
        );
        assert!(debug.contains("[REDACTED]"));
        assert!(debug.contains("alice"), "username must appear in debug");
    }
}

#[cfg(feature = "url")]
mod path {
    use io_http::rfc3986::path::*;

    const BASE: &str = "https://example.com/api/v1";

    #[test]
    fn segments_appended_to_base_path() {
        let url = http_url_build(BASE, ["lists", "42", "tasks"]).unwrap();
        assert_eq!(url.as_str(), "https://example.com/api/v1/lists/42/tasks");
    }

    #[test]
    fn trailing_slash_of_base_not_doubled() {
        let url = http_url_build("https://example.com/api/v1/", ["lists"]).unwrap();
        assert_eq!(url.as_str(), "https://example.com/api/v1/lists");

        let url = http_url_build("https://example.com", ["lists"]).unwrap();
        assert_eq!(url.as_str(), "https://example.com/lists");
    }

    #[test]
    fn base_query_kept() {
        let url = http_url_build("https://example.com/api?key=1", ["lists"]).unwrap();
        assert_eq!(url.as_str(), "https://example.com/api/lists?key=1");
    }

    #[test]
    fn no_segment_keeps_base() {
        let url = http_url_build(BASE, [""; 0]).unwrap();
        assert_eq!(url.as_str(), BASE);
    }

    #[test]
    fn separators_in_segment_are_encoded() {
        for (segment, encoded) in [
            ("a/b", "a%2Fb"),
            ("a?b=c", "a%3Fb=c"),
            ("a#b", "a%23b"),
            ("a b", "a%20b"),
            ("a\\b", "a%5Cb"),
            ("%2e%2e", "%252e%252e"),
            ("%2F", "%252F"),
            ("..a", "..a"),
            (
                "en.usa#holiday@group.v.calendar.google.com",
                "en.usa%23holiday@group.v.calendar.google.com",
            ),
        ] {
            let url = http_url_build(BASE, ["lists", segment, "tasks"]).unwrap();
            let expected = alloc::format!("{BASE}/lists/{encoded}/tasks");
            assert_eq!(url.as_str(), expected, "segment {segment:?}");
        }
    }

    #[test]
    fn segment_the_url_would_drop_or_resolve_errors() {
        for segment in ["", ".", "..", ".\t.", "\n..", ".\r", "\t", "a\nb"] {
            let err = http_url_build(BASE, ["lists", segment, "tasks"]).unwrap_err();
            assert_eq!(err, HttpUrlBuildError::InvalidSegment(segment.into()));
        }
    }

    #[test]
    fn base_without_path_errors() {
        for base in ["mailto:a@example.com", "not a url"] {
            let err = http_url_build(base, ["lists"]).unwrap_err();
            assert!(matches!(err, HttpUrlBuildError::InvalidBaseUrl(_, b) if b == base));
        }
    }

    /// A base URL that does not parse may still hold a password: its error
    /// prints it redacted.
    #[test]
    fn invalid_base_url_error_hides_its_password() {
        let base = "https://alice:hunter2@exa mple.com/";
        let err = http_url_build(base, ["lists"]).unwrap_err();

        let display = alloc::format!("{err}");
        let debug = alloc::format!("{err:?}");

        assert!(!display.contains("hunter2"), "{display}");
        assert!(!debug.contains("hunter2"), "{debug}");
        assert!(matches!(err, HttpUrlBuildError::InvalidBaseUrl(_, b) if b == base));
    }
}

mod redact {
    use alloc::{
        format,
        string::{String, ToString},
    };

    use io_http::rfc3986::redact::*;

    #[cfg(feature = "url")]
    const SECRETS: [&str; 4] = ["alice", "hunter2", "s3cr3t", "frag"];

    fn shown(reference: &str) -> (String, String) {
        let log = HttpUrlLog(reference);
        (log.to_string(), format!("{log:?}"))
    }

    #[cfg(feature = "url")]
    #[test]
    fn userinfo_query_values_and_fragment_redacted() {
        let url = "https://alice:hunter2@example.com:8443/a/b?token=s3cr3t&page=2&bare#frag";
        let (display, debug) = shown(url);

        let expected = "https://[REDACTED]@example.com:8443/a/b\
                        ?token=[REDACTED]&page=[REDACTED]&[REDACTED]";
        assert_eq!(display, expected);
        assert_eq!(debug, format!("\"{expected}\""));

        for secret in SECRETS {
            assert!(!display.contains(secret), "{secret} in {display}");
        }
    }

    #[cfg(feature = "url")]
    #[test]
    fn url_without_secrets_kept() {
        let (display, debug) = shown("http://example.com/a/b");
        assert_eq!(display, "http://example.com/a/b");
        assert_eq!(debug, "\"http://example.com/a/b\"");
    }

    /// Without the `url` feature an absolute URL parses as nothing, so it is
    /// redacted whole, never shown.
    #[cfg(not(feature = "url"))]
    #[test]
    fn absolute_url_redacted_whole_without_url() {
        let urls = [
            "https://alice:hunter2@example.com:8443/a/b?token=s3cr3t#frag",
            "http://example.com/a/b",
        ];

        for url in urls {
            let (display, debug) = shown(url);
            assert_eq!(display, "[REDACTED]");
            assert_eq!(debug, "\"[REDACTED]\"");
        }
    }

    #[test]
    fn path_reference_keeps_its_path() {
        let (display, debug) = shown("/x?token=s3cr3t#frag");
        assert_eq!(display, "/x?token=[REDACTED]");
        assert_eq!(debug, "\"/x?token=[REDACTED]\"");
    }

    #[test]
    fn other_references_redacted_whole() {
        for reference in ["//alice:hunter2@example.com/x", "x?token=s3cr3t", "hunter2"] {
            let (display, debug) = shown(reference);
            assert_eq!(display, "[REDACTED]");
            assert_eq!(debug, "\"[REDACTED]\"");
        }
    }

    #[test]
    fn control_characters_of_a_reference_escaped() {
        let (display, _) = shown("/x\r\nforged\"line?a\nb=c");
        assert_eq!(display, "/x\\r\\nforged\\\"line?a\\nb=[REDACTED]");
    }
}
