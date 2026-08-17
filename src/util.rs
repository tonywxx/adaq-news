//! Small shared helpers.

use chrono::{DateTime, Utc};

/// Cheap guard against upstream WAF/anti-bot pages that return HTML instead of
/// JSON. A full `serde_json::from_str` would also reject them, but this avoids
/// producing a noisy parse error for the common block-page case.
pub fn looks_like_json(body: &str) -> bool {
    let trimmed = body.trim_start();
    matches!(trimmed.as_bytes().first(), Some(b'{') | Some(b'['))
}

/// Parse an RSS `pubDate` into a UTC timestamp.
///
/// Accepts both RFC-2822 (`Mon, 17 Aug 2026 08:59:08 GMT`) and the ISO-8601
/// form (`2026-08-16T02:03:00Z`) that some feeds (e.g. Yahoo Finance) mix in,
/// so items are not silently dropped on format mismatch.
pub fn parse_rfc2822(s: &str) -> Option<DateTime<Utc>> {
    if let Ok(d) = DateTime::parse_from_rfc2822(s) {
        return Some(d.with_timezone(&Utc));
    }
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}
