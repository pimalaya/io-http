//! # Basic credentials
//!
//! HTTP Basic authentication scheme: credentials are sent as a
//! base64-encoded `username:password` pair in the `Authorization`
//! request header ([RFC 7617 §2]).
//!
//! # Example
//!
//! ```rust
//! use io_http::rfc7617::basic::HttpAuthBasic;
//! use secrecy::{ExposeSecret, SecretString};
//!
//! let password = SecretString::from("open sesame");
//! let creds = HttpAuthBasic::new("Aladdin", password).unwrap();
//! assert_eq!(creds.to_authorization(), "Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ==");
//!
//! let parsed = HttpAuthBasic::from_authorization("Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ==").unwrap();
//! assert_eq!(parsed.username, "Aladdin");
//! assert_eq!(parsed.password.expose_secret(), "open sesame");
//! ```
//!
//! [RFC 7617 §2]: https://www.rfc-editor.org/rfc/rfc7617#section-2

use core::{error::Error, fmt, str::from_utf8};

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use base64_codec::codec::Base64Codec;
use secrecy::{ExposeSecret, SecretString, zeroize::Zeroizing};

/// The scheme prefix of a `Basic` authorization value.
const BASIC_PREFIX: &[u8] = b"Basic ";

/// Failure causes when building or parsing `Basic` credentials.
#[derive(Debug, Eq, PartialEq)]
pub enum HttpAuthBasicError {
    /// The username holds a colon, which ends the user-id of the
    /// `user:password` pair ([RFC 7617 §2]).
    ///
    /// [RFC 7617 §2]: https://www.rfc-editor.org/rfc/rfc7617#section-2
    UsernameColon,
    /// The value does not start with the basic scheme prefix.
    MissingPrefix,
    /// The credentials payload holds a byte outside the base64 alphabet, or
    /// data after its padding.
    InvalidBase64,
    /// The decoded credentials are not valid UTF-8.
    InvalidUtf8,
    /// The decoded credentials carry no colon separator.
    MissingColon,
}

impl fmt::Display for HttpAuthBasicError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UsernameColon => "Basic username holds a colon, which the pair cannot carry",
            Self::MissingPrefix => "Missing `Basic ` prefix in Authorization value",
            Self::InvalidBase64 => "Invalid base64 in Authorization value",
            Self::InvalidUtf8 => "Decoded credentials are not valid UTF-8",
            Self::MissingColon => "Decoded credentials are missing the `:` separator",
        })
    }
}

impl Error for HttpAuthBasicError {}

/// HTTP `Basic` credential pair; `password` is redacted in
/// [`fmt::Debug`] and zeroed on drop.
///
/// [`HttpAuthBasic::new`] refuses a username holding a colon; a value built
/// field by field is not checked.
#[derive(Clone)]
pub struct HttpAuthBasic {
    /// The username, in clear.
    pub username: String,
    /// The password, redacted in [`fmt::Debug`] and zeroed on drop.
    pub password: SecretString,
}

impl HttpAuthBasic {
    /// Wraps a username and password, refusing a username holding a colon
    /// ([`HttpAuthBasicError::UsernameColon`]).
    pub fn new(
        username: impl Into<String>,
        password: SecretString,
    ) -> Result<Self, HttpAuthBasicError> {
        let username = username.into();

        if username.contains(':') {
            return Err(HttpAuthBasicError::UsernameColon);
        }

        Ok(Self { username, password })
    }

    /// Returns the `Basic <base64(user:pass)>` header value.
    ///
    /// The value is built at its exact size: no reallocation leaves a copy
    /// of the encoded credentials behind.
    pub fn to_authorization(&self) -> String {
        let mut value = Vec::with_capacity(self.authorization_len());
        self.write_authorization(&mut value);
        String::from_utf8(value).unwrap_or_default()
    }

    /// The length of the [`Self::to_authorization`] value, in bytes.
    pub fn authorization_len(&self) -> usize {
        let pair_len = self.username.len() + 1 + self.password.expose_secret().len();
        let encoded_len = Base64Codec::default().encoded_len(pair_len);
        BASIC_PREFIX.len() + encoded_len.unwrap_or_default()
    }

    /// Appends the [`Self::to_authorization`] value to `out`.
    ///
    /// With [`Self::authorization_len`] bytes of spare capacity, `out` is not
    /// reallocated. The `user:password` pair is wiped once encoded.
    pub fn write_authorization(&self, out: &mut Vec<u8>) {
        let password = self.password.expose_secret().as_bytes();
        let capacity = self.username.len() + 1 + password.len();

        let mut pair = Zeroizing::new(Vec::with_capacity(capacity));
        pair.extend_from_slice(self.username.as_bytes());
        pair.push(b':');
        pair.extend_from_slice(password);

        out.reserve(self.authorization_len());
        out.extend_from_slice(BASIC_PREFIX);
        Base64Codec::default().encode_vec(&pair, out);
    }

    /// Parses a `Basic <b64>` header value.
    ///
    /// The payload decodes leniently, as base64-codec does: missing padding,
    /// non-zero trailing bits and blanks are accepted, any other byte outside
    /// the alphabet refused. The decoded pair is wiped once split.
    pub fn from_authorization(value: &str) -> Result<Self, HttpAuthBasicError> {
        let encoded = value
            .strip_prefix("Basic ")
            .ok_or(HttpAuthBasicError::MissingPrefix)?;

        let mut decoded = Zeroizing::new(Vec::new());
        if !Base64Codec::default().decode_vec(encoded.as_bytes(), &mut decoded) {
            return Err(HttpAuthBasicError::InvalidBase64);
        }

        let s = from_utf8(&decoded).map_err(|_| HttpAuthBasicError::InvalidUtf8)?;
        let (username, password) = s.split_once(':').ok_or(HttpAuthBasicError::MissingColon)?;

        Ok(Self {
            username: username.into(),
            password: SecretString::from(password.to_string()),
        })
    }
}

impl fmt::Debug for HttpAuthBasic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpAuthBasic")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

impl PartialEq for HttpAuthBasic {
    fn eq(&self, other: &Self) -> bool {
        self.username == other.username
            && self.password.expose_secret() == other.password.expose_secret()
    }
}

impl Eq for HttpAuthBasic {}

#[cfg(test)]
mod tests {
    use alloc::format;

    use secrecy::{ExposeSecret, SecretString};

    use crate::rfc7617::basic::*;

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
