//! Library error type.

use thiserror::Error;

/// Errors that can occur while fetching or parsing news.
///
/// Every variant is expressed in domain terms: no transport or parser type from
/// a dependency appears here, so a caller can match on what happened without
/// pulling `reqwest` into its own code.
#[derive(Debug, Error)]
pub enum NewsError {
    /// The request could not be made or read. The string is the failing
    /// source's id, the second what the transport reported.
    #[error("http request to {0} failed: {1}")]
    Http(String, String),

    #[error("json parse failed: {0}")]
    Json(#[from] serde_json::Error),

    /// Upstream returned a body that is not the feed we asked for — often a WAF
    /// / anti-bot block page instead of the expected JSON/XML. The poller treats
    /// this as a transient skip, not a fatal error.
    #[error("upstream returned an unparseable body (likely WAF/anti-bot block), skipped")]
    UnparseableBody,

    /// Upstream rate-limited us (HTTP 429/503), carrying its `Retry-After` hint
    /// in seconds when it sent one. The poller backs off by this amount instead
    /// of hammering the endpoint.
    #[error("rate limited by upstream (retry after {0:?}s), backing off")]
    RateLimited(Option<u64>),

    /// Upstream returned an unexpected non-success HTTP status with a body that
    /// *was* the feed we asked for, so the status itself is the whole story.
    #[error("upstream returned http status {0}")]
    UpstreamStatus(u16),
}
