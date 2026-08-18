//! Best-effort fallback for [`FinancialJuice`](super::financialjuice) when its
//! RSS feed is Cloudflare-throttled: scrape the account's public guest page at
//! `https://x.com/financialjuice` for recent posts.
//!
//! This is intentionally fragile. X serves a JS-heavy guest page that may return
//! a bot-check / login wall instead of posts, and the markup changes without
//! notice. We treat "no posts parsed" as a transient failure so the poller backs
//! off rather than announcing nothing forever. Posts are deduplicated using the
//! unix-second cursor shared with the RSS feed: a Twitter status id is a
//! snowflake that encodes its creation time, so we decode it to a timestamp and
//! filter by `since`.
//!
//! It implements the [`NewsSource`] seam like any other source, so the
//! FinancialJuice fallback is a plain adapter swap rather than a cross-module
//! call, and tests can substitute a mock fallback.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::Client;

use crate::error::NewsError;
use crate::model::{Cursor, FetchResult, NewsItem};
use crate::source::NewsSource;
use crate::sources::dedup::keep_newer;
use crate::sources::http::{CHROME_UA, get_text, shared_client};

const X_URL: &str = "https://x.com/financialjuice";

/// Twitter snowflake epoch (ms since 1970-01-01).
const SNOWFLAKE_EPOCH_MS: i64 = 1_288_834_974_657;

/// The X-guest-page scraper as a [`NewsSource`]. Uses the same source id as the
/// RSS feed (`financialjuice`) so display/TTS are unchanged.
pub struct XFinancialJuice {
    client: Client,
}

impl XFinancialJuice {
    pub fn new() -> Self {
        Self {
            client: shared_client(),
        }
    }
}

impl Default for XFinancialJuice {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl NewsSource for XFinancialJuice {
    fn id(&self) -> &'static str {
        "financialjuice"
    }

    fn display_name(&self) -> &'static str {
        "FinancialJuice (X)"
    }

    async fn fetch(&self, since: &Cursor) -> Result<FetchResult, NewsError> {
        let (status, _headers, body) = get_text(
            &self.client,
            X_URL,
            "x.com",
            CHROME_UA,
            None,
            Some("text/html"),
        )
        .await?;

        if !status.is_success() {
            return Err(
                if status == reqwest::StatusCode::TOO_MANY_REQUESTS
                    || status == reqwest::StatusCode::SERVICE_UNAVAILABLE
                {
                    NewsError::RateLimited(None)
                } else {
                    NewsError::UpstreamStatus(status.as_u16())
                },
            );
        }

        let items = parse_x_html(&body);
        if items.is_empty() {
            // No posts extracted — most likely a bot-check / login wall rather
            // than a genuinely empty timeline. Surface it so the poller backs
            // off.
            return Err(NewsError::UnparseableBody);
        }

        let since_ts: i64 = since.parse().unwrap_or(0);
        // Dedup against the shared cursor (unix seconds); advance it to the
        // newest timestamp seen so the next poll starts where this one left off.
        let (out, next_cursor) = keep_newer(items, since_ts);

        Ok(FetchResult {
            items: out,
            next_cursor,
        })
    }
}

/// Parse tweet posts out of the X guest page HTML. Best-effort: each `<article>`
/// yields one post (status id from its permalink, body from the longest
/// `.font-chirp` span, timestamp decoded from the snowflake id).
fn parse_x_html(body: &str) -> Vec<NewsItem> {
    let doc = scraper::Html::parse_document(body);
    let article_sel = match scraper::Selector::parse("article") {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let link_sel = match scraper::Selector::parse("a[href*=\"/status/\"]") {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let text_sel = match scraper::Selector::parse("span.font-chirp") {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };

    let mut items = Vec::new();
    for article in doc.select(&article_sel) {
        // Status id from the first permalink within the article.
        let Some(id) = article
            .select(&link_sel)
            .filter_map(|a| a.value().attr("href"))
            .find_map(extract_status_id)
        else {
            continue;
        };

        // Tweet body: the longest .font-chirp span (the profile bio lives
        // outside <article>, so this stays within the post).
        let content = article
            .select(&text_sel)
            .map(|s| s.text().collect::<String>())
            .filter(|t| t.trim().len() > 10)
            .max_by_key(|t| t.chars().count())
            .unwrap_or_default()
            .trim()
            .to_string();
        if content.is_empty() {
            continue;
        }

        let timestamp = snowflake_ts(&id);
        let url = Some(format!("{X_URL}/status/{id}"));
        items.push(NewsItem {
            id,
            source: "financialjuice",
            content,
            title: None,
            timestamp,
            url,
        });
    }
    items
}

/// Extract the numeric status id from a permalink like
/// `/financialjuice/status/2089434535662346622`.
fn extract_status_id(href: &str) -> Option<String> {
    let idx = href.find("/status/")?;
    let rest = &href[idx + "/status/".len()..];
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let id = &rest[..end];
    if id.chars().all(|c| c.is_ascii_digit()) && !id.is_empty() {
        Some(id.to_string())
    } else {
        None
    }
}

/// Decode a Twitter snowflake status id into its creation timestamp.
fn snowflake_ts(id: &str) -> Option<DateTime<Utc>> {
    let n: i64 = id.parse().ok()?;
    let ms = (n >> 22) + SNOWFLAKE_EPOCH_MS;
    let secs = ms.div_euclid(1000);
    let nanos = (ms.rem_euclid(1000) * 1_000_000) as u32;
    DateTime::from_timestamp(secs, nanos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Datelike;

    const SAMPLE: &str = r#"
        <html><body>
          <article>
            <a href="/financialjuice/status/2089434535662346622">
              <span class="font-chirp max-w-full whitespace-pre-wrap break-words">Tesla readies August launch of Cybercab - The Information</span>
            </a>
          </article>
          <article>
            <a href="/financialjuice/status/2089434310671552751"><time></time></a>
            <span class="font-chirp max-w-full">USTR Greer: Trump's not bluffing about 100% tariffs on UK - Times</span>
          </article>
        </body></html>
    "#;

    #[test]
    fn parses_posts_and_ids() {
        let items = parse_x_html(SAMPLE);
        assert_eq!(items.len(), 2);
        assert!(
            items[0]
                .content
                .contains("Tesla readies August launch of Cybercab")
        );
        assert_eq!(items[0].id, "2089434535662346622");
        assert_eq!(items[0].source, "financialjuice");
        assert!(
            items[0]
                .url
                .as_deref()
                .unwrap()
                .ends_with("/2089434535662346622")
        );
    }

    #[test]
    fn snowflake_decodes_to_2026() {
        let ts = snowflake_ts("2089434535662346622").expect("decodes");
        assert_eq!(ts.year(), 2026);
        assert_eq!(ts.month(), 8);
        assert_eq!(ts.day(), 17);
    }

    #[test]
    fn extract_status_id_from_permalink() {
        assert_eq!(
            extract_status_id("/financialjuice/status/2089434535662346622").as_deref(),
            Some("2089434535662346622")
        );
        assert_eq!(
            extract_status_id("/financialjuice/status/2089434535662346622/likes"),
            Some("2089434535662346622".to_string())
        );
        assert_eq!(extract_status_id("/financialjuice/photos"), None);
    }
}
