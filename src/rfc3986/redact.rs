//! URLs shown in log lines and error messages, their secrets redacted
//! ([RFC 3986 §3.2.1], [§3.4]).
//!
//! [RFC 3986 §3.2.1]: https://www.rfc-editor.org/rfc/rfc3986#section-3.2.1
//! [§3.4]: https://www.rfc-editor.org/rfc/rfc3986#section-3.4

use core::fmt;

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
///
/// [`Display`](fmt::Display) prints it bare, [`Debug`](fmt::Debug)
/// between quotes. Control characters, quotes and backslashes of a
/// reference are escaped, so that a URL taken from a server cannot
/// forge a log line.
///
/// ```
/// use io_http::rfc3986::redact::HttpUrlLog;
///
/// let url = "https://alice:hunter2@example.com/x?token=s3cr3t#top";
/// let shown = "https://[REDACTED]@example.com/x?token=[REDACTED]";
///
/// assert_eq!(HttpUrlLog(url).to_string(), shown);
/// assert_eq!(format!("{:?}", HttpUrlLog(url)), format!("\"{shown}\""));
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
pub(crate) struct UrlDebug<'a>(pub(crate) &'a Url);

impl fmt::Debug for UrlDebug<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"")?;
        url_fmt(f, self.0)?;
        f.write_str("\"")
    }
}

/// Writes the URL reference `reference` redacted: a URL as [`url_fmt`]
/// does, a path with its query values redacted and no fragment,
/// anything else redacted whole.
fn url_ref_fmt(f: &mut fmt::Formatter<'_>, reference: &str) -> fmt::Result {
    if let Ok(url) = Url::parse(reference) {
        return url_fmt(f, &url);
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

/// Writes `url` redacted: no userinfo, no query value, no fragment.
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

#[cfg(test)]
mod tests {
    use alloc::{
        format,
        string::{String, ToString},
    };

    use url::Url;

    use crate::rfc3986::redact::*;

    const SECRETS: [&str; 4] = ["alice", "hunter2", "s3cr3t", "frag"];

    fn shown(reference: &str) -> (String, String) {
        let log = HttpUrlLog(reference);
        (log.to_string(), format!("{log:?}"))
    }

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

    #[test]
    fn url_without_secrets_kept() {
        let (display, debug) = shown("http://example.com/a/b");
        assert_eq!(display, "http://example.com/a/b");
        assert_eq!(debug, "\"http://example.com/a/b\"");
    }

    #[test]
    fn same_as_the_parsed_url_debug() {
        let url = "https://alice@[::1]:8443/x?token=s3cr3t";
        let parsed = Url::parse(url).unwrap();

        assert_eq!(
            format!("{:?}", HttpUrlLog(url)),
            format!("{:?}", UrlDebug(&parsed))
        );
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
