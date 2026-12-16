//! The [`Poller`] — drives one or more [`NewsSource`]s on intervals and yields
//! only items newer than the cursor and inside the backfill window.
//!
//! Each live source has one future that sleeps until its own deadline and
//! fetches once. Completion reschedules that source independently.
//!
//! The poller is also the *only* owner of "how far back does a fresh session
//! announce": a source reports its own newest items, and [`Poller::backfill`]
//! decides which of them are in the window.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::stream::{FuturesUnordered, StreamExt};
use tokio::time::Instant;

use crate::error::NewsError;
use crate::model::{Cursor, FetchResult, NewsItem};
use crate::source::NewsSource;

/// Most recent observation for one registered news source.
#[derive(Clone, Default, Debug)]
pub struct SourceHealth {
    pub latency: Option<Duration>,
    pub last_success: Option<DateTime<Utc>>,
    pub failures: u64,
    pub error: Option<String>,
}

struct Entry {
    source: Arc<dyn NewsSource>,
    interval: Duration,
    cursor: Cursor,
    next_run: Instant,
    warned: bool,
    health: SourceHealth,
}

/// A per-source fetch-error observer, invoked at most once per source.
type ErrorObserver = dyn Fn(&'static str, &NewsError) + Send + Sync;

/// A per-source progress observer, invoked right before each source is fetched
/// so the UI can show which source is currently being pulled. Both observers are
/// handed the source *id*, never its display name: the caller resolves labels, so
/// one callback cannot receive `"sina"` while the other receives `"新浪7x24"`.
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
    /// Called right before each source is fetched, with its id, so the caller can
    /// surface progress (e.g. "获取 金十数据 数据…").
    on_progress: Option<Arc<ProgressObserver>>,
}

impl Poller {
    /// Create a poller that announces only items arriving after startup.
    pub fn new() -> Self {
        Self::with_clock(Utc::now())
    }

    /// As [`Poller::new`], but starting from an explicit session time. Tests use
    /// this to pin the backfill window instead of racing the wall clock.
    pub fn with_clock(start_time: DateTime<Utc>) -> Self {
        Self {
            entries: Vec::new(),
            start_time,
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

    /// Invoke `handler` with each source's id right before it is fetched (called
    /// once per source per sweep). Default: silent.
    pub fn on_progress(mut self, handler: impl Fn(&'static str) + Send + Sync + 'static) -> Self {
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
            cursor: Cursor::default(),
            next_run: Instant::now(),
            warned: false,
            health: SourceHealth::default(),
        });
        self
    }

    /// Fetch once from every source concurrently, returning the items that are
    /// new (inside the backfill window and newer than the stored cursor).
    pub async fn poll_once(&mut self) -> Vec<NewsItem> {
        self.poll_timed()
            .await
            .into_iter()
            .map(|(_, item)| item)
            .collect()
    }

    /// A single sweep with the local completion time of each source batch.
    pub async fn poll_timed(&mut self) -> Vec<(DateTime<Utc>, NewsItem)> {
        self.sweep(None).await
    }

    /// Fetch only selected sources whose interval and retry delay have elapsed.
    pub async fn poll_due(&mut self, ids: &[&str]) -> Vec<NewsItem> {
        self.sweep(Some(ids))
            .await
            .into_iter()
            .map(|(_, item)| item)
            .collect()
    }

    /// Read the current health of each source without making requests.
    pub fn health(&self) -> impl Iterator<Item = (&'static str, &SourceHealth)> {
        self.entries.iter().map(|e| (e.source.id(), &e.health))
    }

    async fn sweep(&mut self, selected: Option<&[&str]>) -> Vec<(DateTime<Utc>, NewsItem)> {
        let mut futs = FuturesUnordered::new();
        for (i, e) in self.entries.iter().enumerate() {
            if selected
                .is_none_or(|ids| ids.contains(&e.source.id()) && e.next_run <= Instant::now())
            {
                futs.push(self.fetch_future(i, None));
            }
        }
        let mut out = Vec::new();
        while let Some((i, latency, result)) = futs.next().await {
            let received = Utc::now();
            out.extend(
                self.apply_result(i, latency, result)
                    .into_iter()
                    .map(|item| (received, item)),
            );
        }
        out
    }

    /// Run forever, invoking `handler` for each newly arrived item. `handler` may
    /// block (e.g. for TTS); the loop continues afterwards.
    pub async fn run<F>(mut self, mut handler: F)
    where
        F: FnMut(NewsItem) + Send,
    {
        let mut futs = FuturesUnordered::new();
        for (i, entry) in self.entries.iter().enumerate() {
            futs.push(self.fetch_future(i, Some(entry.next_run)));
        }
        while let Some((i, latency, result)) = futs.next().await {
            for item in self.apply_result(i, latency, result) {
                handler(item);
            }
            futs.push(self.fetch_future(i, Some(self.entries[i].next_run)));
        }
    }

    /// Build the fetch future for entry `i`: captures the source by clone so the
    /// future does not borrow `self` across the await, letting results be
    /// applied while other fetches are still in flight. The source owns its HTTP
    /// transport, so nothing else needs capturing.
    fn fetch_future(
        &self,
        i: usize,
        deadline: Option<Instant>,
    ) -> impl futures::Future<Output = (usize, Duration, Result<FetchResult, NewsError>)> + Send + use<>
    {
        let since = self.entries[i].cursor.clone();
        let source = Arc::clone(&self.entries[i].source);
        let on_progress = self.on_progress.clone();
        async move {
            if let Some(deadline) = deadline {
                tokio::time::sleep_until(deadline).await;
            }
            let started = Instant::now();
            if let Some(cb) = &on_progress {
                cb(source.id());
            }
            let result = source.fetch(&since).await;
            (i, started.elapsed(), result)
        }
    }

    /// Apply one fetch result back to the entry: advance the cursor, schedule
    /// the next run (backing off on rate limits), warn once on error, and keep
    /// only items inside the backfill window.
    fn apply_result(
        &mut self,
        i: usize,
        latency: Duration,
        result: Result<FetchResult, NewsError>,
    ) -> Vec<NewsItem> {
        let entry = &mut self.entries[i];
        entry.health.latency = Some(latency);
        let mut delay = entry.interval;
        if let Err(NewsError::RateLimited(after)) = &result {
            delay = delay.max(Duration::from_secs(after.unwrap_or(0).max(10)));
        }
        let now = Instant::now();
        entry.next_run = now
            .checked_add(delay)
            .unwrap_or_else(|| now + Duration::from_secs(86400));

        match result {
            Ok(fr) => {
                entry.health.error = None;
                entry.health.last_success = Some(Utc::now());
                entry.cursor = fr.next_cursor;
                fr.items
                    .into_iter()
                    .filter(|it| it.timestamp.is_none_or(|ts| ts >= self.start_time))
                    .collect()
            }
            Err(e) => {
                entry.health.failures += 1;
                entry.health.error = Some(e.to_string());
                if !entry.warned {
                    entry.warned = true;
                    if let Some(on_error) = &self.on_error {
                        on_error(entry.source.id(), &e);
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
