//! # CONNECT tunnel
//!
//! The HTTP/1.1 `CONNECT` handshake opening a tunnel through a proxy
//! ([RFC 9110 §9.3.6]), its target in authority form ([RFC 9112 §3.2.3]):
//! any `2xx` opens the tunnel. The head is read by [`http11_headers_read`],
//! up to its blank line and no further.
//!
//! Basic authentication only; no forward proxying.
//!
//! [RFC 9110 §9.3.6]: https://www.rfc-editor.org/rfc/rfc9110#section-9.3.6
//! [RFC 9112 §3.2.3]: https://www.rfc-editor.org/rfc/rfc9112#section-3.2.3

use core::{error::Error, fmt, net::Ipv6Addr};

use alloc::{format, string::String, vec::Vec};

use io_free::{buffer::Handle, io::Io, vocab::Yields};
use io_net::{NetAsk, NetError, NetRead, NetWrite};
use log::{debug, trace};

use crate::{
    rfc7617::basic::HttpAuthBasic,
    rfc9110::chars::CRLF,
    rfc9112::read_headers::{
        HTTP_DEFAULT_MAX_HEADERS_LEN, Http11HeadersReadError, http11_headers_read,
    },
};

/// The proxy authorization header, as written on the wire.
const PROXY_AUTHORIZATION: &[u8] = b"Proxy-Authorization: ";

/// HTTP `CONNECT` handshake failures.
#[derive(Clone, Debug)]
pub enum Http11ConnectError {
    /// The target host is not a registered name or an IP literal.
    InvalidHost,
    /// The stream ended before the response head.
    Eof,
    /// The proxy answered a non-2xx status.
    Refused(u16),
    /// The response head is malformed, too large, or behind too many
    /// interim responses.
    Head(Http11HeadersReadError),
    /// The host failed a read or a write.
    Net(NetError),
}

impl fmt::Display for Http11ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HTTP CONNECT failed: ")?;

        match self {
            Self::InvalidHost => f.write_str("invalid target host"),
            Self::Eof => f.write_str("reached unexpected EOF"),
            Self::Refused(status) => write!(f, "proxy refused the tunnel with status {status}"),
            Self::Head(_) => f.write_str("invalid response head"),
            Self::Net(_) => f.write_str("network request failed"),
        }
    }
}

impl Error for Http11ConnectError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Head(err) => Some(err),
            Self::Net(err) => Some(err),
            _ => None,
        }
    }
}

impl From<NetError> for Http11ConnectError {
    /// The end of the stream is [`Self::Eof`], any other failure
    /// [`Self::Net`].
    fn from(err: NetError) -> Self {
        match err {
            NetError::Eof => Self::Eof,
            err => Self::Net(err),
        }
    }
}

impl From<Http11HeadersReadError> for Http11ConnectError {
    /// The end of the stream is [`Self::Eof`], a host failure
    /// [`Self::Net`], anything else [`Self::Head`].
    fn from(err: Http11HeadersReadError) -> Self {
        match err {
            Http11HeadersReadError::Eof => Self::Eof,
            Http11HeadersReadError::Net(err) => err.into(),
            err => Self::Head(err),
        }
    }
}

/// Opens a tunnel to `host:port` through the proxy behind `handle`.
///
/// `host` is a registered name or an IP literal ([RFC 3986 §3.2.2]), else
/// [`Http11ConnectError::InvalidHost`] before any write. The request holding
/// the credentials is the only copy, the host's to wipe. The head is bounded
/// to [`HTTP_DEFAULT_MAX_HEADERS_LEN`], interim `1xx` skipped, and the bytes
/// past it stay unread: they are the tunnel's. After an error, close the
/// stream.
///
/// [RFC 3986 §3.2.2]: https://www.rfc-editor.org/rfc/rfc3986#section-3.2.2
pub async fn http11_connect<V: Yields<NetRead> + Yields<NetWrite>>(
    io: Io<V>,
    handle: Handle,
    host: &str,
    port: u16,
    credentials: Option<&HttpAuthBasic>,
) -> Result<(), Http11ConnectError> {
    let authority = http_authority(host, port)?;

    debug!("run http connect handshake");

    trace!("request connect tunnel");
    let request = http_connect_request(&authority, credentials);
    io.write_owned(handle, request).await?;

    let head = http11_headers_read(io, handle, HTTP_DEFAULT_MAX_HEADERS_LEN).await?;
    let status = *head.response.status;

    trace!("status: {status}");

    if !(200..300).contains(&status) {
        return Err(Http11ConnectError::Refused(status));
    }

    debug!("http tunnel established");
    Ok(())
}

/// The authority-form `host:port`, an IPv6 literal bracketed.
fn http_authority(host: &str, port: u16) -> Result<String, Http11ConnectError> {
    let literal = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'));

    if host.parse::<Ipv6Addr>().is_ok() {
        Ok(format!("[{host}]:{port}"))
    } else if literal.is_some_and(|ip| ip.parse::<Ipv6Addr>().is_ok()) || is_reg_name(host) {
        Ok(format!("{host}:{port}"))
    } else {
        Err(Http11ConnectError::InvalidHost)
    }
}

/// Renders the `CONNECT` request, sized upfront so no reallocation leaves a
/// copy of the credentials behind.
fn http_connect_request(authority: &str, credentials: Option<&HttpAuthBasic>) -> Vec<u8> {
    let head = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n");

    let auth_len = match credentials {
        Some(credentials) => {
            PROXY_AUTHORIZATION.len() + credentials.authorization_len() + CRLF.len()
        }
        None => 0,
    };

    let mut request = Vec::with_capacity(head.len() + auth_len + CRLF.len());
    request.extend_from_slice(head.as_bytes());

    if let Some(credentials) = credentials {
        request.extend_from_slice(PROXY_AUTHORIZATION);
        credentials.write_authorization(&mut request);
        request.extend_from_slice(&CRLF);
    }

    request.extend_from_slice(&CRLF);
    request
}

/// Whether `host` is a non-empty `reg-name` ([RFC 3986 §3.2.2]).
///
/// [RFC 3986 §3.2.2]: https://www.rfc-editor.org/rfc/rfc3986#section-3.2.2
fn is_reg_name(host: &str) -> bool {
    let mut bytes = host.bytes();

    while let Some(byte) = bytes.next() {
        let valid = match byte {
            b'%' => (0..2).all(|_| bytes.next().is_some_and(|hex| hex.is_ascii_hexdigit())),
            b'-' | b'.' | b'_' | b'~' => true,
            b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'=' => true,
            _ => byte.is_ascii_alphanumeric(),
        };

        if !valid {
            return false;
        }
    }

    !host.is_empty()
}

#[cfg(test)]
mod tests {
    use core::error::Error;

    use alloc::string::ToString;

    use secrecy::SecretString;

    use crate::{
        rfc7617::basic::HttpAuthBasic,
        rfc9112::{connect::*, read_headers::Http11HeadersReadError},
    };

    /// No reallocation leaves a copy of the credentials behind.
    #[test]
    fn request_is_sized_exactly() {
        let creds = HttpAuthBasic::new("user", SecretString::from("pass")).unwrap();
        let request = http_connect_request("h:1", Some(&creds));
        assert_eq!(request.capacity(), request.len());

        let request = http_connect_request("h:1", None);
        assert_eq!(request.capacity(), request.len());
    }

    fn basic(username: &str, password: &str) -> HttpAuthBasic {
        HttpAuthBasic::new(username, SecretString::from(password)).unwrap()
    }

    #[test]
    fn request_authority_form_no_auth() {
        let authority = http_authority("imap.example.com", 993).unwrap();
        let request = http_connect_request(&authority, None);

        assert_eq!(
            request,
            b"CONNECT imap.example.com:993 HTTP/1.1\r\nHost: imap.example.com:993\r\n\r\n"
        );
    }

    #[test]
    fn request_includes_basic_auth() {
        let request = http_connect_request("h:1", Some(&basic("user", "pass")));
        assert_eq!(
            request,
            b"CONNECT h:1 HTTP/1.1\r\nHost: h:1\r\nProxy-Authorization: Basic dXNlcjpwYXNz\r\n\r\n"
        );

        let request = http_connect_request("h:1", Some(&basic("a", "b1")));
        assert_eq!(
            request,
            b"CONNECT h:1 HTTP/1.1\r\nHost: h:1\r\nProxy-Authorization: Basic YTpiMQ==\r\n\r\n"
        );
    }

    /// RFC 7617 lets the user-id be empty: the pair is then `:password`.
    #[test]
    fn empty_username_is_sent() {
        let request = http_connect_request("h:1", Some(&basic("", "pass")));
        assert_eq!(
            request,
            b"CONNECT h:1 HTTP/1.1\r\nHost: h:1\r\nProxy-Authorization: Basic OnBhc3M=\r\n\r\n"
        );
    }

    #[test]
    fn ipv6_host_is_bracketed() {
        for host in ["2001:db8::1", "[2001:db8::1]"] {
            let authority = http_authority(host, 443).unwrap();
            assert_eq!(authority, "[2001:db8::1]:443", "host: {host:?}");
        }
    }

    #[test]
    fn host_outside_the_grammar_is_rejected() {
        let hosts = [
            "h:1 HTTP/1.1\r\nX-Injected: 1\r\n\r\n",
            "",
            "a b",
            "a\tb",
            "a/b",
            "user@h",
            "h:1",
            "[::1",
            "[h]",
            "a%2",
            "h\u{e9}",
        ];

        for host in hosts {
            let err = http_authority(host, 1).unwrap_err();

            assert!(
                matches!(err, Http11ConnectError::InvalidHost),
                "host: {host:?}, got {err:?}"
            );
        }
    }

    /// An error says its own level, its cause left to its source.
    #[test]
    fn error_message_says_its_level_once() {
        let err = Http11ConnectError::Head(Http11HeadersReadError::Eof);

        assert_eq!(
            err.to_string(),
            "HTTP CONNECT failed: invalid response head"
        );
        assert!(err.source().is_some());
    }
}
