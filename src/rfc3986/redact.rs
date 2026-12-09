//! # URL redaction
//!
//! URLs shown in log lines and error messages, their secrets redacted
//! ([RFC 3986 §3.2.1], [§3.4]).
//!
//! [RFC 3986 §3.2.1]: https://www.rfc-editor.org/rfc/rfc3986#section-3.2.1
//! [§3.4]: https://www.rfc-editor.org/rfc/rfc3986#section-3.4

use core::fmt;

#[cfg(feature = "url")]
use url::Url;

/// A URL or a URL reference shown with its secrets redacted, for a log
/// line or an error message.
///
/// The userinfo shows as `[REDACTED]@`, each query value as
/// `[REDACTED]` behind its key (a pair without `=` may be a bare
/// secret, redacted whole), and the fragment is dropped; the scheme,
/// the host, the port and the path stay. A reference that does not
/// parse as a URL keeps its path when it starts with a single `/`, and
/// is redacted whole otherwise: one starting with `//` may hold a
/// userinfo, and anything else cannot be told apart from a secret.
/// Without the `url` feature nothing parses as a URL.
///
/// [`Display`](fmt::Display) prints it bare, [`Debug`](fmt::Debug)
/// between quotes. Control characters, quotes and backslashes of a
/// reference are escaped, so that a URL taken from a server cannot
/// forge a log line.
///
/// ```
/// # #[cfg(feature = "url")] {
/// use io_http::rfc3986::redact::HttpUrlLog;
///
/// let url = "https://alice:hunter2@example.com/x?token=s3cr3t#top";
/// let shown = "https://[REDACTED]@example.com/x?token=[REDACTED]";
///
/// assert_eq!(HttpUrlLog(url).to_string(), shown);
/// assert_eq!(format!("{:?}", HttpUrlLog(url)), format!("\"{shown}\""));
/// # }
/// ```
#[derive(Clone, Copy)]
pub struct HttpUrlLog<'a>(pub &'a str);

impl fmt::Display for HttpUrlLog<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        url_ref_fmt(f, self.0)
    }
}

impl fmt::Debug for HttpUrlLog<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"")?;
        url_ref_fmt(f, self.0)?;
        f.write_str("\"")
    }
}

/// Debug view of a parsed URL, as [`HttpUrlLog`] shows it, for the
/// fields holding a [`Url`] (no second parse).
#[cfg(feature = "url")]
pub(crate) struct UrlDebug<'a>(pub(crate) &'a Url);

#[cfg(feature = "url")]
impl fmt::Debug for UrlDebug<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"")?;
        url_fmt(f, self.0)?;
        f.write_str("\"")
    }
}

/// Writes the URL reference `reference` redacted: a URL as [`url_abs_fmt`]
/// does, a path with its query values redacted and no fragment,
/// anything else redacted whole.
fn url_ref_fmt(f: &mut fmt::Formatter<'_>, reference: &str) -> fmt::Result {
    if let Some(shown) = url_abs_fmt(f, reference) {
        return shown;
    }

    if !reference.starts_with('/') || reference.starts_with("//") {
        return f.write_str("[REDACTED]");
    }

    let reference = match reference.split_once('#') {
        Some((reference, _)) => reference,
        None => reference,
    };

    let (path, query) = match reference.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (reference, None),
    };

    path_query_fmt(f, path, query)
}

/// Writes `reference` as [`url_fmt`] does when it parses as a URL; `None`
/// otherwise.
#[cfg(feature = "url")]
fn url_abs_fmt(f: &mut fmt::Formatter<'_>, reference: &str) -> Option<fmt::Result> {
    let url = Url::parse(reference).ok()?;
    Some(url_fmt(f, &url))
}

/// Parses no URL: without the `url` feature, a reference is a path or is
/// redacted whole.
#[cfg(not(feature = "url"))]
fn url_abs_fmt(_: &mut fmt::Formatter<'_>, _: &str) -> Option<fmt::Result> {
    None
}

/// Writes `url` redacted: no userinfo, no query value, no fragment.
#[cfg(feature = "url")]
fn url_fmt(f: &mut fmt::Formatter<'_>, url: &Url) -> fmt::Result {
    write!(f, "{}://", url.scheme())?;

    if !url.username().is_empty() || url.password().is_some() {
        f.write_str("[REDACTED]@")?;
    }

    f.write_str(url.host_str().unwrap_or_default())?;

    if let Some(port) = url.port() {
        write!(f, ":{port}")?;
    }

    path_query_fmt(f, url.path(), url.query())
}

/// Writes `path`, then the pairs of `query`, their values redacted; a
/// pair without `=` may be a bare secret, redacted whole.
fn path_query_fmt(f: &mut fmt::Formatter<'_>, path: &str, query: Option<&str>) -> fmt::Result {
    write!(f, "{}", path.escape_debug())?;

    let pairs = query.into_iter().flat_map(|query| query.split('&'));

    for (n, pair) in pairs.enumerate() {
        f.write_str(if n == 0 { "?" } else { "&" })?;

        match pair.split_once('=') {
            Some((name, _)) => write!(f, "{}=[REDACTED]", name.escape_debug())?,
            None => f.write_str("[REDACTED]")?,
        }
    }

    Ok(())
}

#[cfg(all(test, feature = "url"))]
mod tests {
    use alloc::format;

    use url::Url;

    use crate::rfc3986::redact::*;

    #[test]
    fn same_as_the_parsed_url_debug() {
        let url = "https://alice@[::1]:8443/x?token=s3cr3t";
        let parsed = Url::parse(url).unwrap();

        assert_eq!(
            format!("{:?}", HttpUrlLog(url)),
            format!("{:?}", UrlDebug(&parsed))
        );
    }
}
