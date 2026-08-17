//! Library error type.

use thiserror::Error;

/// Errors that can occur while fetching or parsing news.
#[derive(Debug, Error)]
pub enum NewsError {
    #[error("http request to {0} failed: {1}")]
    Http(String, reqwest::Error),

    #[error("json parse failed: {0}")]
    Json(#[from] serde_json::Error),

    /// Upstream returned a body that could not be parsed (often a WAF / anti-bot
    /// block page instead of the expected JSON/XML). The poller treats this as a
    /// transient skip, not a fatal error.
    #[error("upstream returned an unparseable body (likely WAF/anti-bot block), skipped")]
    UnparseableBody,

    /// Upstream rate-limited us (HTTP 429/503). `0` carries the `Retry-After`
    /// hint in seconds when the server sent one; `None` when absent. The poller
    /// backs off by this amount instead of hammering the endpoint.
    #[error("rate limited by upstream (retry after {0:?}s), backing off")]
    RateLimited(Option<u64>),

    /// Upstream returned an unexpected non-success HTTP status.
    #[error("upstream returned http status {0}")]
    UpstreamStatus(u16),
}
