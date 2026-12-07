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
//! use secrecy::ExposeSecret;
//!
//! let creds = HttpAuthBasic::new("Aladdin", "open sesame");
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
    format,
    string::{String, ToString},
    vec::Vec,
};

use base64_codec::codec::Base64Codec;
use secrecy::{ExposeSecret, SecretString};

/// Failure causes when parsing a `Basic` authorization value.
#[derive(Debug)]
pub enum HttpAuthBasicError {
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
#[derive(Clone)]
pub struct HttpAuthBasic {
    /// The username, in clear.
    pub username: String,
    /// The password, redacted in [`fmt::Debug`] and zeroed on drop.
    pub password: SecretString,
}

impl HttpAuthBasic {
    /// Wraps a username + password.
    pub fn new(username: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            username: username.into(),
            password: SecretString::from(password.into()),
        }
    }

    /// Returns the `Basic <base64(user:pass)>` header value.
    pub fn to_authorization(&self) -> String {
        let payload = format!("{}:{}", self.username, self.password.expose_secret());
        let mut encoded = Vec::new();
        Base64Codec::default().encode_vec(payload.as_bytes(), &mut encoded);
        // NOTE: the base64 alphabet is ASCII, so this never falls back.
        let encoded = from_utf8(&encoded).unwrap_or_default();
        format!("Basic {encoded}")
    }

    /// Parses a `Basic <b64>` header value.
    ///
    /// The payload decodes leniently, as base64-codec does: missing padding,
    /// non-zero trailing bits and blanks are accepted, any other byte outside
    /// the alphabet refused.
    pub fn from_authorization(value: &str) -> Result<Self, HttpAuthBasicError> {
        let encoded = value
            .strip_prefix("Basic ")
            .ok_or(HttpAuthBasicError::MissingPrefix)?;

        let mut decoded = Vec::new();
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
