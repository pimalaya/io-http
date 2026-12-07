//! # URL path segments
//!
//! URL building from path segments ([RFC 3986 §3.3]).
//!
//! [RFC 3986 §3.3]: https://www.rfc-editor.org/rfc/rfc3986#section-3.3

use core::{error::Error, fmt};

use alloc::string::{String, ToString};

use url::{ParseError, Url};

use crate::rfc3986::redact::HttpUrlLog;

/// Failure causes when building a URL from path segments.
///
/// Its [`Display`](fmt::Display) and [`Debug`](fmt::Debug) show an
/// invalid base URL as [`HttpUrlLog`] does: the base may hold a password.
#[derive(Clone, Eq, PartialEq)]
pub enum HttpUrlBuildError {
    /// The base URL does not parse, or cannot hold a path.
    InvalidBaseUrl(ParseError, String),
    /// A segment is empty, a dot segment, or holds a tab or a line
    /// break.
    InvalidSegment(String),
}

impl fmt::Display for HttpUrlBuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBaseUrl(_, base) => {
                write!(
                    f,
                    "HTTP build URL failed: invalid base URL `{}`",
                    HttpUrlLog(base)
                )
            }
            Self::InvalidSegment(segment) => {
                write!(f, "HTTP build URL failed: invalid path segment {segment:?}")
            }
        }
    }
}

impl Error for HttpUrlBuildError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::InvalidBaseUrl(err, _) => Some(err),
            Self::InvalidSegment(_) => None,
        }
    }
}

impl fmt::Debug for HttpUrlBuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBaseUrl(err, base) => f
                .debug_tuple("InvalidBaseUrl")
                .field(err)
                .field(&HttpUrlLog(base))
                .finish(),
            Self::InvalidSegment(segment) => {
                f.debug_tuple("InvalidSegment").field(segment).finish()
            }
        }
    }
}

/// Builds a URL from a base and the path segments to append to it.
///
/// Each segment is percent-encoded on its own, so it never reads as a
/// path separator, a query or a fragment. A segment the URL would drop
/// or resolve is refused: an empty one, `.`, `..`, or one holding a tab
/// or a line break.
///
/// Refs: <https://www.rfc-editor.org/rfc/rfc3986#section-5.2.4>
pub fn http_url_build(
    base: &str,
    segments: impl IntoIterator<Item = impl AsRef<str>>,
) -> Result<Url, HttpUrlBuildError> {
    let invalid_base = |err| HttpUrlBuildError::InvalidBaseUrl(err, base.to_string());

    let mut url = Url::parse(base).map_err(invalid_base)?;

    {
        let mut path = url
            .path_segments_mut()
            .map_err(|()| invalid_base(ParseError::RelativeUrlWithCannotBeABaseBase))?;

        path.pop_if_empty();

        for segment in segments {
            let segment = segment.as_ref();

            // NOTE: the URL parser strips tabs and line breaks from its
            // input, `.\t.` would resolve as `..`
            if matches!(segment, "" | "." | "..") || segment.contains(['\t', '\n', '\r']) {
                return Err(HttpUrlBuildError::InvalidSegment(segment.to_string()));
            }

            path.push(segment);
        }
    }

    Ok(url)
}
