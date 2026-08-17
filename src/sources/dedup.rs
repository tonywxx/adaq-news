//! Cursor dedup shared by every timestamp-cursor source.
//!
//! "Return only items strictly newer than the cursor, and advance the cursor to
//! the newest timestamp seen" was reimplemented in `rss`, `x_financialjuice`, and
//! `cailianpress`. It now lives here, so the "what counts as new" rule is tested
//! in one place. The cursor encoding (and how an empty cursor resolves) stays
//! per-source — that is the legitimate seam difference between providers.

use crate::model::NewsItem;

/// Keep only items whose timestamp is strictly newer than `since_ts` (unix
/// seconds), returning the survivors plus the next cursor — the newest timestamp
/// seen, as a unix-second string, or `since_ts` when nothing newer appeared.
pub fn keep_newer(items: Vec<NewsItem>, since_ts: i64) -> (Vec<NewsItem>, String) {
    let mut max_ts = since_ts;
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        let ts = match it.timestamp {
            Some(t) => t.timestamp(),
            // No parseable time → cannot dedup against the cursor; drop it.
            None => continue,
        };
        if ts <= since_ts {
            continue;
        }
        if ts > max_ts {
            max_ts = ts;
        }
        out.push(it);
    }
    (out, max_ts.to_string())
}
