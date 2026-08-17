//! Core domain types shared across the library.

use chrono::{DateTime, Utc};

/// Opaque, source-specific position marker.
///
/// Each [`NewsSource`](crate::NewsSource) interprets this token its own way:
/// Cailianpress treats it as a unix-second timestamp; Eastmoney treats it as a
/// `MaxID` string. `String::new()` means "start from the most recent available".
pub type Cursor = String;

/// A single normalized news item, ready for display, TTS, or sentiment scoring.
#[derive(Debug, Clone)]
pub struct NewsItem {
    /// Stable per-source identifier (e.g. a unix timestamp or news id).
    pub id: String,
    /// Source id, e.g. `"cailianpress"` / `"eastmoney"`.
    pub source: &'static str,
    /// Scrubbed body text — datelines and `【…】` / `（…）` markup already removed.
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
