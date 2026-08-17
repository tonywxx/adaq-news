//! The [`Poller`] — drives one or more [`NewsSource`]s on intervals and yields
//! only items newer than the cursor and inside the backfill window.

use std::time::Duration;

use chrono::{DateTime, Utc};
use reqwest::Client;
use tokio::time::Instant;

use crate::error::NewsError;
use crate::model::{Cursor, NewsItem};
use crate::source::NewsSource;

struct Entry {
    source: Box<dyn NewsSource>,
    interval: Duration,
    cursor: Cursor,
    next_run: Instant,
    warned: bool,
}

/// Drives news sources on a schedule.
///
/// The poller owns the per-source cursor, so callers do not need to track
/// position. Use [`Poller::run`] for a continuous loop (calling a handler per new
/// item) or [`Poller::poll_once`] for a single sweep.
pub struct Poller {
    client: Client,
    entries: Vec<Entry>,
    start_time: DateTime<Utc>,
}

impl Poller {
    /// Create a poller that announces only items arriving after startup.
    pub fn new() -> Self {
        Self {
            client: Client::builder()
                .user_agent("adaq-news/0.1")
                .timeout(std::time::Duration::from_secs(15))
                .build()
                .expect("reqwest client builds"),
            entries: Vec::new(),
            start_time: Utc::now(),
        }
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
            source,
            interval,
            cursor: String::new(),
            next_run: Instant::now(),
            warned: false,
        });
        self
    }

    /// Fetch once from every source, returning the items that are new (inside the
    /// backfill window and newer than the stored cursor).
    pub async fn poll_once(&mut self) -> Vec<NewsItem> {
        let mut out = Vec::new();
        for i in 0..self.entries.len() {
            out.extend(self.fetch_source(i).await);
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
            // Run every source whose interval has elapsed this tick.
            let due: Vec<usize> = (0..self.entries.len())
                .filter(|&i| self.entries[i].next_run <= Instant::now())
                .collect();
            for i in due {
                for item in self.fetch_source(i).await {
                    handler(item);
                }
            }
        }
    }

    async fn fetch_source(&mut self, i: usize) -> Vec<NewsItem> {
        let since = self.entries[i].cursor.clone();
        let result = self.entries[i].source.fetch(&self.client, &since).await;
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
                    eprintln!("[{}] fetch error: {e}", self.entries[i].source.id());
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
