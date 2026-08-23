//! The [`Poller`] — drives one or more [`NewsSource`]s on intervals and yields
//! only items newer than the cursor and inside the backfill window.
//!
//! Sources whose interval has elapsed in a tick are fetched **concurrently**
//! (as ADR-0001 intends), so a slow source — e.g. FinancialJuice backing off
//! 30–90s — no longer stalls the rest of the batch.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::stream::{FuturesUnordered, StreamExt};
use tokio::time::Instant;

use crate::error::NewsError;
use crate::model::{Cursor, FetchResult, NewsItem};
use crate::source::NewsSource;

struct Entry {
    source: Arc<dyn NewsSource>,
    interval: Duration,
    cursor: Cursor,
    next_run: Instant,
    warned: bool,
}

/// A per-source fetch-error observer, invoked at most once per source.
type ErrorObserver = dyn Fn(&'static str, &NewsError) + Send + Sync;

/// A per-source progress observer, invoked right before each source is fetched
/// so the UI can show which source is currently being pulled.
type ProgressObserver = dyn Fn(&'static str) + Send + Sync;

/// Drives news sources on a schedule.
///
/// The poller owns the per-source cursor, so callers do not need to track
/// position. Use [`Poller::run`] for a continuous loop (calling a handler per new
/// item) or [`Poller::poll_once`] for a single sweep.
pub struct Poller {
    entries: Vec<Entry>,
    start_time: DateTime<Utc>,
    /// Called once per source on the first fetch error (so the caller decides
    /// whether — and how — to surface it; the library never prints).
    on_error: Option<Box<ErrorObserver>>,
    /// Called right before each source is fetched, with the source's display
    /// name, so the caller can surface progress (e.g. "获取 X 数据…").
    on_progress: Option<Arc<ProgressObserver>>,
}

impl Poller {
    /// Create a poller that announces only items arriving after startup.
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            start_time: Utc::now(),
            on_error: None,
            on_progress: None,
        }
    }

    /// Report each source's first fetch error to `handler` (called at most once
    /// per source). Default: errors are silent.
    pub fn on_error(
        mut self,
        handler: impl Fn(&'static str, &NewsError) + Send + Sync + 'static,
    ) -> Self {
        self.on_error = Some(Box::new(handler));
        self
    }

    /// Invoke `handler` with each source's display name right before it is
    /// fetched (called once per source per sweep). Default: silent.
    pub fn on_progress(
        mut self,
        handler: impl Fn(&'static str) + Send + Sync + 'static,
    ) -> Self {
        self.on_progress = Some(Arc::new(handler));
        self
    }

    /// Set how far back from startup the session will announce (default 0 = new
    /// items only).
    pub fn backfill(mut self, minutes: u64) -> Self {
        self.start_time = Utc::now() - chrono::Duration::seconds(minutes as i64 * 60);
        self
    }

    /// Register a source with its poll interval.
    pub fn with_source(mut self, source: Box<dyn NewsSource>, interval: Duration) -> Self {
        self.entries.push(Entry {
            source: Arc::from(source),
            interval,
            cursor: String::new(),
            next_run: Instant::now(),
            warned: false,
        });
        self
    }

    /// Fetch once from every source concurrently, returning the items that are
    /// new (inside the backfill window and newer than the stored cursor).
    pub async fn poll_once(&mut self) -> Vec<NewsItem> {
        let mut futs = FuturesUnordered::new();
        for i in 0..self.entries.len() {
            futs.push(self.fetch_future(i));
        }
        let mut out = Vec::new();
        while let Some((i, result)) = futs.next().await {
            out.extend(self.apply_result(i, result));
        }
        out
    }

    /// Run forever, invoking `handler` for each newly arrived item. `handler` may
    /// block (e.g. for TTS); the loop continues afterwards.
    pub async fn run<F>(mut self, mut handler: F)
    where
        F: FnMut(NewsItem) + Send,
    {
        loop {
            let target = match self.entries.iter().map(|e| e.next_run).min() {
                Some(t) => t,
                None => return,
            };
            let now = Instant::now();
            if target > now {
                tokio::time::sleep_until(target).await;
            }
            // Run every source whose interval has elapsed this tick, in parallel,
            // then hand each completed batch to the handler as it lands.
            let due: Vec<usize> = (0..self.entries.len())
                .filter(|&i| self.entries[i].next_run <= Instant::now())
                .collect();
            let mut futs = FuturesUnordered::new();
            for i in due {
                futs.push(self.fetch_future(i));
            }
            while let Some((i, result)) = futs.next().await {
                for item in self.apply_result(i, result) {
                    handler(item);
                }
            }
        }
    }

    /// Build the fetch future for entry `i`: captures the source by clone so the
    /// future does not borrow `self` across the await, letting results be
    /// applied while other fetches are still in flight. The source owns its HTTP
    /// transport, so nothing else needs capturing.
    fn fetch_future(
        &self,
        i: usize,
    ) -> impl futures::Future<Output = (usize, Result<FetchResult, NewsError>)> + Send + use<> {
        let since = self.entries[i].cursor.clone();
        let source = Arc::clone(&self.entries[i].source);
        let on_progress = self.on_progress.clone();
        async move {
            if let Some(cb) = &on_progress {
                cb(source.display_name());
            }
            let result = source.fetch(&since).await;
            (i, result)
        }
    }

    /// Apply one fetch result back to the entry: advance the cursor, schedule
    /// the next run (backing off on rate limits), warn once on error, and keep
    /// only items inside the backfill window.
    fn apply_result(&mut self, i: usize, result: Result<FetchResult, NewsError>) -> Vec<NewsItem> {
        self.entries[i].next_run = Instant::now() + self.entries[i].interval;

        match result {
            Ok(fr) => {
                self.entries[i].cursor = fr.next_cursor;
                fr.items
                    .into_iter()
                    .filter(|it| it.timestamp.is_none_or(|ts| ts >= self.start_time))
                    .collect()
            }
            Err(e) => {
                // Rate-limited: back off by the server's Retry-After (or the
                // source interval) instead of hammering the endpoint, so the
                // next attempt is more likely to succeed.
                if let NewsError::RateLimited(after) = &e {
                    let backoff = after
                        .map(Duration::from_secs)
                        .unwrap_or(self.entries[i].interval);
                    self.entries[i].next_run =
                        Instant::now() + backoff.max(Duration::from_secs(10));
                }
                if !self.entries[i].warned {
                    self.entries[i].warned = true;
                    if let Some(on_error) = &self.on_error {
                        on_error(self.entries[i].source.id(), &e);
                    }
                }
                Vec::new()
            }
        }
    }
}

impl Default for Poller {
    fn default() -> Self {
        Self::new()
    }
}
