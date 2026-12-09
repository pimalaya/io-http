//! # URIs
//!
//! Uniform Resource Identifiers ([RFC 3986]).
//!
//! Builds the URL of a resource from path segments, so that an
//! identifier taken from a caller or a server never changes which
//! resource the request addresses, shows a URL in a log line or an
//! error message with its secrets redacted, and (`serde` feature)
//! turns a parameter struct into the pairs of a query.
//!
//! [RFC 3986]: https://www.rfc-editor.org/rfc/rfc3986

#[cfg(feature = "url")]
#[cfg_attr(docsrs, doc(cfg(feature = "url")))]
pub mod path;
#[cfg(feature = "serde")]
#[cfg_attr(docsrs, doc(cfg(feature = "serde")))]
pub mod query;
pub mod redact;
