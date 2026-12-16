//! End-to-end test of the fetch/poller pipeline through the public library API.
//!
//! Network sources are replaced by a mock [`NewsSource`] that honours the
//! cursor, so we can verify the poller advances state and only yields new items
//! without touching the network.

use adaq_news::Poller;
use adaq_news::model::{Cursor, FetchResult, NewsItem};
use adaq_news::source::NewsSource;
use async_trait::async_trait;

struct MockSource {
    items: Vec<NewsItem>,
    next_cursor: Cursor,
}

#[async_trait]
impl NewsSource for MockSource {
    fn id(&self) -> &'static str {
        "mock"
    }
    fn display_name(&self) -> &'static str {
        "Mock"
    }
    async fn fetch(&self, since: &Cursor) -> Result<FetchResult, adaq_news::error::NewsError> {
        // Honour the cursor: only return items on the very first call.
        if *since == Cursor::Latest {
            Ok(FetchResult {
                items: self.items.clone(),
                next_cursor: self.next_cursor.clone(),
            })
        } else {
            Ok(FetchResult {
                items: Vec::new(),
                next_cursor: since.clone(),
            })
        }
    }
}

fn item(id: &str, content: &str) -> NewsItem {
    NewsItem {
        id: id.to_string(),
        source: "mock",
        content: content.to_string(),
        title: None,
        timestamp: None,
        url: None,
    }
}

#[tokio::test]
async fn poller_yields_items_then_respects_cursor() {
    let src = MockSource {
        items: vec![item("1", "hello"), item("2", "world")],
        next_cursor: Cursor::Resume("c1".to_string()),
    };
    let mut poller = Poller::new().with_source(Box::new(src), std::time::Duration::from_secs(1));

    // First sweep (`Cursor::Latest`) returns everything the source offers.
    let first = poller.poll_once().await;
    assert_eq!(first.len(), 2, "first sweep should yield both items");
    assert_eq!(first[0].id, "1");
    assert_eq!(first[1].id, "2");

    // Second sweep passes the advanced cursor, so the source returns nothing.
    let second = poller.poll_once().await;
    assert!(
        second.is_empty(),
        "second sweep must respect the cursor and yield no duplicates"
    );
}

#[tokio::test]
async fn poller_backfill_window_allows_historical_items() {
    // With a backfill window, items with no timestamp still pass the filter
    // (timestamp.is_none() is always accepted), so they appear on the first sweep.
    let src = MockSource {
        items: vec![item("a", "old news")],
        next_cursor: Cursor::Resume("x".to_string()),
    };
    let mut poller = Poller::new()
        .backfill(60)
        .with_source(Box::new(src), std::time::Duration::from_secs(1));
    let items = poller.poll_once().await;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].content, "old news");
}

/// A source whose fetch sleeps `delay` before returning, so tests can observe
/// whether the poller fetches sources concurrently or serially.
struct SlowSource {
    delay: std::time::Duration,
}

#[async_trait]
impl NewsSource for SlowSource {
    fn id(&self) -> &'static str {
        "slow"
    }
    fn display_name(&self) -> &'static str {
        "Slow"
    }
    async fn fetch(&self, _since: &Cursor) -> Result<FetchResult, adaq_news::error::NewsError> {
        tokio::time::sleep(self.delay).await;
        Ok(FetchResult {
            items: vec![item("s", "slow item")],
            next_cursor: Cursor::Resume("done".to_string()),
        })
    }
}

#[tokio::test]
async fn poller_fetches_sources_concurrently() {
    // Two sources: one takes 200ms, the other 20ms. If the poller awaited them
    // serially the sweep would take ~220ms; concurrently it finishes in ~200ms.
    let slow = SlowSource {
        delay: std::time::Duration::from_millis(200),
    };
    let fast = SlowSource {
        delay: std::time::Duration::from_millis(20),
    };
    let mut poller = Poller::new()
        .with_source(Box::new(slow), std::time::Duration::from_secs(1))
        .with_source(Box::new(fast), std::time::Duration::from_secs(1));

    let started = std::time::Instant::now();
    let items = poller.poll_once().await;
    let elapsed = started.elapsed();

    assert_eq!(items.len(), 2, "both sources must yield their items");
    assert!(
        elapsed < std::time::Duration::from_millis(300),
        "sweep took {elapsed:?}; sources are fetched serially, not concurrently"
    );
}

#[tokio::test(start_paused = true)]
async fn throttling_honors_both_the_floor_and_a_longer_retry_after() {
    use std::time::Duration;
    struct Limited(u64);
    #[async_trait]
    impl NewsSource for Limited {
        fn id(&self) -> &'static str {
            "limited"
        }
        fn display_name(&self) -> &'static str {
            "Limited"
        }
        async fn fetch(&self, _: &Cursor) -> Result<FetchResult, adaq_news::NewsError> {
            Err(adaq_news::NewsError::RateLimited(Some(self.0)))
        }
    }
    for retry in [2, 90] {
        let mut poller =
            Poller::new().with_source(Box::new(Limited(retry)), Duration::from_secs(60));
        poller.poll_due(&[]).await;
        assert_eq!(poller.health().next().unwrap().1.failures, 0);
        poller.poll_due(&["limited"]).await;
        tokio::time::advance(Duration::from_secs(60.max(retry) - 1)).await;
        poller.poll_due(&["limited"]).await;
        assert_eq!(poller.health().next().unwrap().1.failures, 1);
        tokio::time::advance(Duration::from_secs(1)).await;
        poller.poll_due(&["limited"]).await;
        assert_eq!(poller.health().next().unwrap().1.failures, 2);
    }
}

#[tokio::test(start_paused = true)]
async fn slow_source_does_not_block_live_repoll_of_fast_source() {
    use std::time::Duration;
    let mut count = 0;
    let poller = Poller::new()
        .with_source(
            Box::new(SlowSource {
                delay: Duration::from_secs(60),
            }),
            Duration::from_secs(1),
        )
        .with_source(
            Box::new(SlowSource {
                delay: Duration::from_millis(10),
            }),
            Duration::from_secs(1),
        );
    let _ = tokio::time::timeout(Duration::from_secs(3), poller.run(|_| count += 1)).await;
    assert_eq!(count, 3);
}
