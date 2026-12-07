//! # Status codes
//!
//! HTTP status code ([RFC 9110 §15]).
//!
//! [RFC 9110 §15]: https://www.rfc-editor.org/rfc/rfc9110#section-15

use core::ops::Deref;

/// HTTP status code.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HttpStatusCode(pub u16);

impl HttpStatusCode {
    /// Returns `true` if the status code is in the `1xx` range.
    pub fn is_informational(self) -> bool {
        self.0 >= 100 && self.0 < 200
    }

    /// Returns `true` if the status code is in the `2xx` range.
    pub fn is_success(self) -> bool {
        self.0 >= 200 && self.0 < 300
    }

    /// Returns `true` if the status code is in the `3xx` range.
    pub fn is_redirection(self) -> bool {
        self.0 >= 300 && self.0 < 400
    }
}

impl Deref for HttpStatusCode {
    type Target = u16;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
