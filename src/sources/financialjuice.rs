//! FinancialJuice (English) source — RSS feed.
//!
//! Endpoint returns RSS 2.0 with recent analyst notes and headlines; each item
//! has a `pubDate` and an HTML `description`. The cursor is the newest `pubDate`
//! we have seen (unix seconds), so we only ever return items strictly newer.
//!
//! Cloudflare throttles this feed to roughly one request per minute per IP, so
//! a 429 is the common case rather than an exception. [`fetch_with_retry`]
//! retries a few times, backing off by the server's `Retry-After` hint, before
//! surfacing the error; when the feed stays throttled we fall back to the X
//! guest-page adapter ([`XFinancialJuice`]) so the stream doesn't go silent.
//! The fallback is a plain [`NewsSource`] swapped at the seam, not a
//! cross-module call.

use std::future::Future;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::Client;

use crate::error::NewsError;
use crate::model::{Cursor, FetchResult};
use crate::source::NewsSource;
use crate::sources::http::shared_client;
use crate::sources::rss;
use crate::sources::x_financialjuice::XFinancialJuice;

pub struct FinancialJuice {
    client: Client,
    fallback: Box<dyn NewsSource>,
}

impl FinancialJuice {
    pub fn new() -> Self {
        Self {
            client: shared_client(),
            fallback: Box::new(XFinancialJuice::new()),
        }
    }
}

impl Default for FinancialJuice {
    fn default() -> Self {
        Self::new()
    }
}

const ENDPOINT: &str = "https://www.financialjuice.com/feed.ashx?xy=rss";
const REFERRER: &str = "https://www.financialjuice.com/home";

/// How many times to retry a 429 before giving up (the poller also backs off).
const MAX_RETRIES: u32 = 3;
/// Floor for the backoff when the server omits `Retry-After`. Cloudflare's
/// throttle is ~60s, so retrying is mostly futile — keep the wait short so a
/// throttled feed falls back to the X adapter within a few seconds instead of
/// blocking the whole refresh for ~90s (the old 30s floor × 3 retries).
const RETRY_FLOOR: Duration = Duration::from_secs(3);

#[async_trait]
impl NewsSource for FinancialJuice {
    fn id(&self) -> &'static str {
        "financialjuice"
    }

    fn display_name(&self) -> &'static str {
        "FinancialJuice"
    }

    async fn fetch(&self, since: &Cursor) -> Result<FetchResult, NewsError> {
        let client = &self.client;
        let primary = || rss::fetch_rss(client, ENDPOINT, REFERRER, self.id(), since);
        fetch_with_fallback(primary, self.fallback.as_ref(), since).await
    }
}

/// Fetch via `primary` (retrying rate-limits), then fall back to `fallback` if
/// the feed is still throttled. Any other error is surfaced immediately.
/// Extracted from [`FinancialJuice::fetch`] so both the retry policy and the
/// fallback decision can be unit-tested without a live network.
async fn fetch_with_fallback<F, Fut>(
    primary: F,
    fallback: &dyn NewsSource,
    since: &Cursor,
) -> Result<FetchResult, NewsError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<FetchResult, NewsError>>,
{
    match fetch_with_retry(primary).await {
        Ok(fr) => Ok(fr),
        // RSS feed stayed Cloudflare-throttled: fall back to the account's
        // public X posts so the news stream doesn't go silent.
        Err(NewsError::RateLimited(_)) => fallback.fetch(since).await,
        Err(e) => Err(e),
    }
}

/// Fetch via `fetch_fn`, retrying up to [`MAX_RETRIES`] times when the upstream
/// returns [`NewsError::RateLimited`]. Between attempts we back off by the
/// server's `Retry-After` hint, or [`RETRY_FLOOR`] when it is absent. Any other
/// error is surfaced immediately.
async fn fetch_with_retry<F, Fut>(mut fetch_fn: F) -> Result<FetchResult, NewsError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<FetchResult, NewsError>>,
{
    let mut attempt = 0;
    loop {
        match fetch_fn().await {
            Ok(fr) => return Ok(fr),
            // Rate-limited: back off by Retry-After (or the floor) and retry,
            // so a transient 429 doesn't just drop the whole poll.
            Err(NewsError::RateLimited(after)) if attempt < MAX_RETRIES => {
                let wait = after.map(Duration::from_secs).unwrap_or(RETRY_FLOOR);
                attempt += 1;
                tokio::time::sleep(wait).await;
            }
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::NewsError;
    use crate::model::NewsItem;
    use std::cell::Cell;
    use std::rc::Rc;

    fn ok_result() -> FetchResult {
        FetchResult {
            items: vec![NewsItem {
                id: "1".into(),
                source: "financialjuice",
                content: "hello".into(),
                title: None,
                timestamp: None,
                url: None,
            }],
            next_cursor: "1".into(),
        }
    }

    #[tokio::test]
    async fn succeeds_without_retry() {
        let calls = Rc::new(Cell::new(0));
        let res = fetch_with_retry(|| {
            calls.set(calls.get() + 1);
            async { Ok(ok_result()) }
        })
        .await;
        assert!(res.is_ok());
        assert_eq!(calls.get(), 1, "should fetch exactly once on success");
    }

    #[tokio::test]
    async fn retries_then_succeeds() {
        let calls = Rc::new(Cell::new(0));
        let res = fetch_with_retry(|| {
            let n = calls.get() + 1;
            calls.set(n);
            async move {
                if n < 3 {
                    Err(NewsError::RateLimited(Some(0)))
                } else {
                    Ok(ok_result())
                }
            }
        })
        .await;
        assert!(res.is_ok());
        // two rate-limits followed by one success
        assert_eq!(calls.get(), 3);
    }

    #[tokio::test]
    async fn gives_up_after_max_retries() {
        let calls = Rc::new(Cell::new(0));
        let res = fetch_with_retry(|| {
            calls.set(calls.get() + 1);
            async { Err(NewsError::RateLimited(Some(0))) }
        })
        .await;
        assert!(
            matches!(res, Err(NewsError::RateLimited(_))),
            "exhausted retries should surface the last rate-limit error"
        );
        // initial attempt + MAX_RETRIES retries
        assert_eq!(calls.get(), 1 + MAX_RETRIES as usize);
    }

    #[tokio::test]
    async fn non_rate_limit_error_not_retried() {
        let calls = Rc::new(Cell::new(0));
        let res = fetch_with_retry(|| {
            calls.set(calls.get() + 1);
            async { Err(NewsError::UpstreamStatus(500)) }
        })
        .await;
        assert!(matches!(res, Err(NewsError::UpstreamStatus(500))));
        assert_eq!(calls.get(), 1, "non rate-limit errors must not be retried");
    }

    #[tokio::test]
    async fn throttled_feed_falls_back_through_seam() {
        // Primary always rate-limited (so retries exhaust), fallback is a mock
        // NewsSource — proves the fallback is reached through the trait seam.
        let fallback = MockFallback;
        let res = fetch_with_fallback(
            || async { Err(NewsError::RateLimited(Some(0))) },
            &fallback,
            &String::new(),
        )
        .await;
        assert!(res.is_ok());
        assert_eq!(res.unwrap().items[0].content, "fallback item");
    }

    #[tokio::test]
    async fn non_rate_limit_error_does_not_fall_back() {
        let fallback = MockFallback;
        let res = fetch_with_fallback(
            || async { Err(NewsError::UpstreamStatus(500)) },
            &fallback,
            &String::new(),
        )
        .await;
        assert!(matches!(res, Err(NewsError::UpstreamStatus(500))));
    }

    /// A fallback that returns a fixed item, used to prove the fallback adapter
    /// is reached through the trait seam.
    struct MockFallback;

    #[async_trait]
    impl NewsSource for MockFallback {
        fn id(&self) -> &'static str {
            "mock-fallback"
        }
        fn display_name(&self) -> &'static str {
            "MockFallback"
        }
        async fn fetch(&self, _since: &Cursor) -> Result<FetchResult, NewsError> {
            Ok(FetchResult {
                items: vec![NewsItem {
                    id: "fb".into(),
                    source: "financialjuice",
                    content: "fallback item".into(),
                    title: None,
                    timestamp: None,
                    url: None,
                }],
                next_cursor: "fb".into(),
            })
        }
    }
}
