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
use crate::sources::fetch::{self, CHROME_UA, Request};

const X_URL: &str = "https://x.com/financialjuice";

/// Twitter snowflake epoch (ms since 1970-01-01).
const SNOWFLAKE_EPOCH_MS: i64 = 1_288_834_974_657;

/// The X-guest-page scraper as a [`NewsSource`]. Uses the same source id as the
/// RSS feed (`financialjuice`) so display/TTS are unchanged.
pub struct XFinancialJuice {
    client: Client,
    endpoint: String,
}

impl XFinancialJuice {
    pub fn new() -> Self {
        Self::at(X_URL.to_string())
    }

    /// Scrape another page instead — the seam tests use to serve a captured
    /// guest page from a local mock.
    pub fn at(endpoint: String) -> Self {
        Self {
            client: fetch::feed_client(),
            endpoint,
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
        let body = fetch::get(Request {
            client: &self.client,
            url: &self.endpoint,
            source_id: "x.com",
            ua: CHROME_UA,
            referer: None,
            accept: Some("text/html"),
            kind: fetch::BodyKind::Html,
        })
        .await?;

        let items = parse_x_html(&body);
        if items.is_empty() {
            // No posts extracted — most likely a bot-check / login wall rather
            // than a genuinely empty timeline. Surface it so the poller backs
            // off.
            return Err(NewsError::UnparseableBody);
        }

        // Dedup against the cursor shared with the RSS feed (unix seconds);
        // advance it to the newest timestamp seen so the next poll starts here.
        Ok(keep_newer(items, since))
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

    #[tokio::test]
    async fn a_login_wall_is_a_transient_not_an_empty_timeline() {
        use httptest::{Expectation, Server, matchers::*, responders::*};
        let server = Server::run();
        server.expect(
            Expectation::matching(request::method_path("GET", "/financialjuice"))
                .times(1)
                .respond_with(
                    status_code(200).body("<html><body>Sign in</body></html>".to_string()),
                ),
        );
        let err = XFinancialJuice::at(server.url_str("/financialjuice"))
            .fetch(&Cursor::Latest)
            .await
            .expect_err("a wall has no posts");
        assert!(matches!(err, NewsError::UnparseableBody), "got {err:?}");
    }

    #[tokio::test]
    async fn parses_a_captured_guest_page_over_http() {
        use httptest::{Expectation, Server, matchers::*, responders::*};
        let server = Server::run();
        server.expect(
            Expectation::matching(request::method_path("GET", "/financialjuice"))
                .times(2)
                .respond_with(status_code(200).body(SAMPLE.to_string())),
        );
        let src = XFinancialJuice::at(server.url_str("/financialjuice"));

        let fr = src.fetch(&Cursor::Latest).await.expect("fetch succeeds");
        assert_eq!(fr.items.len(), 2);
        // The cursor is the newest snowflake decoded to unix seconds, so a
        // resume from it sees nothing older.
        let second = src.fetch(&fr.next_cursor).await.expect("second fetch");
        assert!(second.items.is_empty(), "cursor did not advance");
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
