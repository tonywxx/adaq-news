//! Shared RSS 2.0 fetch/parse for English news sources.
//!
//! FinancialJuice, Yahoo, and CNBC all expose standard RSS with a `pubDate` and
//! an HTML `description`. This helper does the request (browser-like headers to
//! dodge WAF/rate-limits) and the per-source cursor dedup, so each source only
//! supplies its endpoint, referer, and id.

use std::io::Cursor;

use reqwest::Client;

use crate::error::NewsError;
use crate::model::{Cursor as PCursor, FetchResult, NewsItem};
use crate::scrub;
use crate::sources::dedup::keep_newer;
use crate::sources::http::{CHROME_UA, get_text};
use crate::util::parse_rfc2822;

/// Fetch and parse an RSS 2.0 feed, returning only items strictly newer than the
/// `since` cursor (newest `pubDate` in unix seconds). HTML in descriptions is
/// stripped; items without a parseable date or empty content are dropped.
pub async fn fetch_rss(
    client: &Client,
    endpoint: &str,
    referer: &str,
    source_id: &'static str,
    since: &PCursor,
) -> Result<FetchResult, NewsError> {
    // Distinguish a WAF/rate-limit block from a genuine success. Cloudflare
    // answers 429 ("error code: 1015") with a plain-text body that would
    // otherwise fail the RSS parse and be misreported as "unparseable body".
    let (status, headers, text) = get_text(
        client,
        endpoint,
        source_id,
        CHROME_UA,
        Some(referer),
        Some("application/rss+xml, application/xml;q=0.9, */*;q=0.8"),
    )
    .await?;
    if !status.is_success() {
        let retry_after = headers
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok());
        return Err(
            if status == reqwest::StatusCode::TOO_MANY_REQUESTS
                || status == reqwest::StatusCode::SERVICE_UNAVAILABLE
            {
                NewsError::RateLimited(retry_after)
            } else {
                NewsError::UpstreamStatus(status.as_u16())
            },
        );
    }

    let channel =
        rss::Channel::read_from(Cursor::new(text)).map_err(|_| NewsError::UnparseableBody)?;

    let since_ts = since.parse::<i64>().unwrap_or(0);
    let mut all = Vec::new();
    for it in channel.items {
        let ts = it.pub_date.as_deref().and_then(parse_rfc2822);
        let ts = match ts {
            Some(t) => t,
            None => continue,
        };
        let raw_desc = scrub::strip_html(it.description.as_deref().unwrap_or(""));
        // FinancialJuice puts the headline in <title> and leaves <description>
        // empty for most items; fall back to the title so those headlines are
        // not silently dropped.
        let (content, title) = if raw_desc.is_empty() {
            match &it.title {
                Some(t) if !t.is_empty() => (t.clone(), None),
                _ => continue,
            }
        } else {
            (raw_desc, it.title)
        };
        let id = it
            .guid
            .as_ref()
            .map(|g| g.value.clone())
            .unwrap_or_else(|| it.link.clone().unwrap_or_default());
        all.push(NewsItem {
            id,
            source: source_id,
            content,
            title,
            timestamp: Some(ts),
            url: it.link,
        });
    }

    // Keep only items strictly newer than the cursor (no duplicates across
    // polls), advancing the cursor to the newest timestamp seen.
    let (items, next_cursor) = keep_newer(all, since_ts);
    Ok(FetchResult { items, next_cursor })
}
