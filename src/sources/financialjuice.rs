//! FinancialJuice (English) source — RSS feed with an X guest-page fallback.
//!
//! Cloudflare throttles this feed to roughly one request per minute per IP, so a
//! 429 is the common case rather than the exception. [`retry_on_rate_limit`]
//! retries a few times, backing off by the server's `Retry-After` hint; when the
//! feed stays throttled we fall back to the X guest-page adapter
//! ([`XFinancialJuice`]) so the stream doesn't go silent.
//!
//! Both are plain [`NewsSource`] adapters held behind the seam, so the fallback is
//! an adapter swap rather than a cross-module call, and
//! [`FinancialJuice::with_adapters`] lets a test drive the whole decision.

use std::time::Duration;

use async_trait::async_trait;

use crate::error::NewsError;
use crate::model::{Cursor, FetchResult};
use crate::source::NewsSource;
use crate::sources::fetch::retry_on_rate_limit;
use crate::sources::rss::RssSource;
use crate::sources::x_financialjuice::XFinancialJuice;

/// The id both adapters report, so the cursor, display, and TTS are unchanged
/// whichever one answered.
const ID: &str = "financialjuice";
const ENDPOINT: &str = "https://www.financialjuice.com/feed.ashx?xy=rss";
const REFERRER: &str = "https://www.financialjuice.com/home";

/// How many times to retry a 429 before giving up (the poller also backs off).
const MAX_RETRIES: u32 = 3;
/// Floor for the backoff when the server omits `Retry-After`. Cloudflare's
/// throttle is ~60s, so retrying is mostly futile — keep the wait short so a
/// throttled feed falls back to the X adapter within a few seconds instead of
/// blocking the whole refresh for ~90s (the old 30s floor × 3 retries).
const RETRY_FLOOR: Duration = Duration::from_secs(3);

pub struct FinancialJuice {
    primary: Box<dyn NewsSource>,
    fallback: Box<dyn NewsSource>,
}

impl FinancialJuice {
    pub fn new() -> Self {
        Self::with_adapters(
            Box::new(RssSource::new(ID, "FinancialJuice", ENDPOINT, REFERRER)),
            Box::new(XFinancialJuice::new()),
        )
    }

    /// Choose the two adapters behind the seam. Production passes the RSS feed
    /// and the X scraper; a test passes two stand-ins to drive the fallback
    /// decision end-to-end.
    pub fn with_adapters(primary: Box<dyn NewsSource>, fallback: Box<dyn NewsSource>) -> Self {
        Self { primary, fallback }
    }
}

impl Default for FinancialJuice {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl NewsSource for FinancialJuice {
    fn id(&self) -> &'static str {
        ID
    }

    fn display_name(&self) -> &'static str {
        "FinancialJuice"
    }

    async fn fetch(&self, since: &Cursor) -> Result<FetchResult, NewsError> {
        let primary = || self.primary.fetch(since);
        // A background poll: honour Cloudflare's `Retry-After` as given, with a
        // short floor when it omits one.
        let backoff = |after: Option<u64>| after.map(Duration::from_secs).unwrap_or(RETRY_FLOOR);
        match retry_on_rate_limit(MAX_RETRIES, backoff, primary).await {
            Ok(fr) => Ok(fr),
            // The feed stayed Cloudflare-throttled: read the account's public X
            // posts instead so the news stream doesn't go silent.
            Err(NewsError::RateLimited(_)) => self.fallback.fetch(since).await,
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NewsItem;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// How a stand-in adapter fails.
    #[derive(Clone, Copy)]
    enum Script {
        Throttled,
        Status(u16),
    }

    impl Script {
        fn error(self) -> NewsError {
            match self {
                Self::Throttled => NewsError::RateLimited(Some(0)),
                Self::Status(status) => NewsError::UpstreamStatus(status),
            }
        }
    }

    /// An adapter that fails for its first `failures` calls, then answers with
    /// `content`, counting how often it was called.
    struct Scripted {
        failures: AtomicU32,
        calls: AtomicU32,
        script: Script,
        content: &'static str,
    }

    impl Scripted {
        fn throttled(failures: u32, content: &'static str) -> Self {
            Self {
                failures: AtomicU32::new(failures),
                calls: AtomicU32::new(0),
                script: Script::Throttled,
                content,
            }
        }

        fn failing(status: u16) -> Self {
            Self {
                failures: AtomicU32::new(u32::MAX),
                calls: AtomicU32::new(0),
                script: Script::Status(status),
                content: "unused",
            }
        }
    }

    #[async_trait]
    impl NewsSource for Scripted {
        fn id(&self) -> &'static str {
            ID
        }
        fn display_name(&self) -> &'static str {
            "scripted"
        }
        async fn fetch(&self, _since: &Cursor) -> Result<FetchResult, NewsError> {
            let call = self.calls.fetch_add(1, Ordering::Relaxed);
            if call < self.failures.load(Ordering::Relaxed) {
                return Err(self.script.error());
            }
            Ok(FetchResult {
                items: vec![NewsItem {
                    id: "1".into(),
                    source: ID,
                    content: self.content.into(),
                    title: None,
                    timestamp: None,
                    url: None,
                }],
                next_cursor: Cursor::Resume("done".into()),
            })
        }
    }

    #[tokio::test]
    async fn a_throttled_feed_falls_back_to_the_second_adapter() {
        let fallback = Scripted::throttled(0, "from x");
        let src = FinancialJuice::with_adapters(
            Box::new(Scripted::throttled(MAX_RETRIES + 1, "never")),
            Box::new(fallback),
        );

        let fr = src.fetch(&Cursor::Latest).await.expect("fallback answers");
        assert_eq!(fr.items[0].content, "from x");
    }

    #[tokio::test]
    async fn a_rate_limit_that_clears_never_reaches_the_fallback() {
        let src = FinancialJuice::with_adapters(
            Box::new(Scripted::throttled(2, "from rss")),
            Box::new(Scripted::throttled(0, "never")),
        );

        let fr = src.fetch(&Cursor::Latest).await.expect("retry succeeds");
        assert_eq!(fr.items[0].content, "from rss");
    }

    #[tokio::test]
    async fn a_non_rate_limit_error_is_not_a_reason_to_fall_back() {
        let src = FinancialJuice::with_adapters(
            Box::new(Scripted::failing(500)),
            Box::new(Scripted::throttled(0, "never either")),
        );

        let err = src
            .fetch(&Cursor::Latest)
            .await
            .expect_err("a 500 surfaces");
        assert!(matches!(err, NewsError::UpstreamStatus(500)), "got {err:?}");
    }

    #[tokio::test]
    async fn the_composite_reads_both_adapters_through_their_own_seams() {
        use crate::sources::rss::RssSource;
        use crate::sources::x_financialjuice::XFinancialJuice;
        use httptest::{Expectation, Server, matchers::*, responders::*};

        // The RSS feed 429s and the X guest page answers, both served from local
        // mocks via each adapter's endpoint seam — the first end-to-end coverage
        // of this pair.
        let rss = Server::run();
        rss.expect(
            Expectation::matching(any())
                .times(1..)
                .respond_with(status_code(429).body("error code: 1015")),
        );
        let x = Server::run();
        let guest = r#"<html><body><article>
            <a href="/financialjuice/status/2089434535662346622">
              <span class="font-chirp">Tesla readies August launch of Cybercab reported</span>
            </a>
        </article></body></html>"#;
        x.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body(guest.to_string())),
        );

        let src = FinancialJuice::with_adapters(
            Box::new(RssSource::at(
                ID,
                "FinancialJuice",
                rss.url_str("/feed.ashx"),
                REFERRER,
            )),
            Box::new(XFinancialJuice::at(x.url_str("/financialjuice"))),
        );

        let fr = src.fetch(&Cursor::Latest).await.expect("fallback answers");
        assert_eq!(fr.items.len(), 1);
        assert_eq!(fr.items[0].source, "financialjuice");
        assert!(
            fr.items[0]
                .content
                .contains("Tesla readies August launch of Cybercab")
        );
    }
}
