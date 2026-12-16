//! Core domain types shared across the library.

use chrono::{DateTime, Utc};

/// A source's read position: opaque to callers, interpreted by the owning
/// [`NewsSource`](crate::NewsSource).
///
/// [`Cursor::Latest`] means "start at the most recent item the upstream has";
/// how far back a *fresh* session then announces is the
/// [Poller](crate::Poller)'s backfill window, not the source's concern.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Cursor {
    /// No position yet.
    #[default]
    Latest,
    /// Resume after a token a previous [`fetch`](crate::NewsSource::fetch) returned.
    Resume(String),
}

impl Cursor {
    /// The position as a unix-second token, or `None` when there is none yet.
    /// Timestamp-cursor sources reach for this instead of parsing a string and
    /// guessing what an absent position means.
    pub fn unix_seconds(&self) -> Option<i64> {
        match self {
            Self::Latest => None,
            Self::Resume(token) => token
                .split_once(':')
                .map_or(token.as_str(), |(ts, _)| ts)
                .parse()
                .ok(),
        }
    }

    /// The position as the raw token a previous fetch handed back, `""` when
    /// there is none yet.
    ///
    /// For a source whose endpoint embeds the token verbatim — Eastmoney pages by
    /// a `MaxID` path segment, which is not a timestamp — this is the whole
    /// decode, and the source owns what "no position" looks like upstream.
    pub fn token(&self) -> &str {
        match self {
            Self::Latest => "",
            Self::Resume(token) => token,
        }
    }
}

/// A single normalized news item, ready for display, TTS, or sentiment scoring.
#[derive(Debug, Clone)]
pub struct NewsItem {
    /// Stable per-source identifier (e.g. a unix timestamp or news id).
    pub id: String,
    /// Source id, e.g. `"cailianpress"` / `"eastmoney"`.
    pub source: &'static str,
    /// Scrubbed body text — datelines and `【…】` / `（…）` markup already removed.
    /// Sources build it inside their adapter ([`FlashSpec::scrub`](crate::sources::flash::FlashSpec)
    /// declares the recipe), so there is no construction site left where an
    /// unscrubbed body could be assigned.
    pub content: String,
    pub title: Option<String>,
    /// When the item was published, if the source exposes it.
    pub timestamp: Option<DateTime<Utc>>,
    pub url: Option<String>,
}

/// The result of one [`NewsSource::fetch`](crate::NewsSource::fetch): the items
/// found plus the cursor to pass on the next call.
#[derive(Debug)]
pub struct FetchResult {
    pub items: Vec<NewsItem>,
    pub next_cursor: Cursor,
}
