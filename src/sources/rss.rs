//! Shared RSS 2.0 fetch/parse for English news sources.
//!
//! FinancialJuice, Yahoo, and CNBC all expose standard RSS with a `pubDate` and
//! an HTML `description`. This helper does the request (browser-like headers to
//! dodge WAF/rate-limits) and the per-source cursor dedup, so each source only
//! supplies its endpoint, referer, and id.
//!
//! [`RssSource`] is the data-driven adapter: one implementation serves every
//! plain RSS feed, instantiated by the registry from a `(endpoint, referer)`
//! row instead of a per-feed boilerplate module.

use std::io::Cursor;

use async_trait::async_trait;
use reqwest::Client;

use crate::error::NewsError;
use crate::model::{Cursor as PCursor, FetchResult, NewsItem};
use crate::scrub;
use crate::source::NewsSource;
use crate::sources::dedup::keep_newer;
use crate::sources::http::{CHROME_UA, get_text, shared_client};
use crate::util::parse_rfc2822;

/// A plain RSS feed as a [`NewsSource`]: carries its own endpoint, referer, and
/// ids, so the registry can build any number of feeds from data rows.
pub struct RssSource {
    client: Client,
    id: &'static str,
    display: &'static str,
    endpoint: &'static str,
    referer: &'static str,
}

impl RssSource {
    pub fn new(
        id: &'static str,
        display: &'static str,
        endpoint: &'static str,
        referer: &'static str,
    ) -> Self {
        Self {
            client: shared_client(),
            id,
            display,
            endpoint,
            referer,
        }
    }
}

#[async_trait]
impl NewsSource for RssSource {
    fn id(&self) -> &'static str {
        self.id
    }

    fn display_name(&self) -> &'static str {
        self.display
    }

    async fn fetch(&self, since: &PCursor) -> Result<FetchResult, NewsError> {
        fetch_rss(&self.client, self.endpoint, self.referer, self.id, since).await
    }
}

/// Fetch and parse an RSS 2.0 feed, returning only items strictly newer than the
/// `since` cursor (newest `pubDate` in unix seconds). HTML in descriptions is
/// stripped; items without a parseable date or empty content are dropped.
///
/// This is the transport half: it performs the HTTP request and maps a non-200
/// into a [`NewsError`], then delegates the body to the pure [`parse_rss`].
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
    parse_rss(source_id, since, &text)
}

/// Parse an RSS 2.0 body into items. The pure, network-free half of
/// [`fetch_rss`]: owns the channel read and item/cursor construction, so the
/// parsing logic is unit-testable without an HTTP mock.
pub fn parse_rss(
    source_id: &'static str,
    since: &PCursor,
    text: &str,
) -> Result<FetchResult, NewsError> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use httptest::{Expectation, Server, matchers::*, responders::*};

    const FEED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
  <channel>
    <item>
      <title>Headline One</title>
      <guid>g1</guid>
      <link>https://example.com/1</link>
      <pubDate>Mon, 17 Aug 2026 08:00:00 GMT</pubDate>
      <description>&lt;b&gt;Market opens higher&lt;/b&gt;</description>
    </item>
    <item>
      <title>Headline Two</title>
      <guid>g2</guid>
      <link>https://example.com/2</link>
      <pubDate>Mon, 17 Aug 2026 08:01:00 GMT</pubDate>
      <description></description>
    </item>
    <item>
      <title>No Date</title>
      <guid>g3</guid>
      <pubDate>invalid-date</pubDate>
      <description>Dropped</description>
    </item>
  </channel>
</rss>"#;

    fn client() -> Client {
        shared_client()
    }

    #[tokio::test]
    async fn parses_items_and_advances_cursor() {
        let server = Server::run();
        server.expect(
            Expectation::matching(request::method_path("GET", "/feed.xml"))
                .times(1)
                .respond_with(status_code(200).body(FEED.to_string())),
        );
        let url = server.url_str("/feed.xml");

        let fr = fetch_rss(
            &client(),
            &url,
            "https://example.com",
            "test",
            &String::new(),
        )
        .await
        .expect("fetch succeeds");

        assert_eq!(fr.items.len(), 2, "no-date item must be dropped");
        // HTML stripped from description.
        assert_eq!(fr.items[0].content, "Market opens higher");
        assert_eq!(fr.items[0].title.as_deref(), Some("Headline One"));
        assert_eq!(fr.items[0].id, "g1");
        assert_eq!(fr.items[0].url.as_deref(), Some("https://example.com/1"));
        // Empty description falls back to the title.
        assert_eq!(fr.items[1].content, "Headline Two");
        // Cursor advances to the newest pubDate seen.
        let expected = parse_rfc2822("Mon, 17 Aug 2026 08:01:00 GMT")
            .unwrap()
            .timestamp()
            .to_string();
        assert_eq!(fr.next_cursor, expected);
    }

    #[test]
    fn parse_works_without_network() {
        // The pure parse path needs no HTTP mock — only the feed body.
        let fr = parse_rss("test", &String::new(), FEED).expect("parse");
        assert_eq!(fr.items.len(), 2, "no-date item must be dropped");
        assert_eq!(fr.items[0].content, "Market opens higher");
        assert_eq!(fr.items[0].url.as_deref(), Some("https://example.com/1"));
        // Empty description falls back to the title.
        assert_eq!(fr.items[1].content, "Headline Two");
    }

    #[tokio::test]
    async fn returns_only_items_newer_than_cursor() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1..)
                .respond_with(status_code(200).body(FEED.to_string())),
        );
        let url = server.url_str("/feed.xml");

        // First poll: everything returned, cursor set to the newest item.
        let first = fetch_rss(&client(), &url, "r", "test", &String::new())
            .await
            .expect("first fetch");
        assert_eq!(first.items.len(), 2);

        // Second poll with the advanced cursor: nothing older remains.
        let second = fetch_rss(&client(), &url, "r", "test", &first.next_cursor)
            .await
            .expect("second fetch");
        assert!(
            second.items.is_empty(),
            "cursor dedup must drop everything old"
        );
        assert_eq!(second.next_cursor, first.next_cursor);
    }

    #[tokio::test]
    async fn rate_limited_returns_retry_after() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(429).insert_header("Retry-After", "45")),
        );
        let url = server.url_str("/feed.xml");

        let err = fetch_rss(&client(), &url, "r", "test", &String::new())
            .await
            .expect_err("429 must error");
        assert!(
            matches!(err, NewsError::RateLimited(Some(45))),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn non_rate_limit_status_is_upstream_error() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(500)),
        );
        let url = server.url_str("/feed.xml");

        let err = fetch_rss(&client(), &url, "r", "test", &String::new())
            .await
            .expect_err("500 must error");
        assert!(matches!(err, NewsError::UpstreamStatus(500)), "got {err:?}");
    }

    #[tokio::test]
    async fn unparseable_body_reported() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body("not xml at all".to_string())),
        );
        let url = server.url_str("/feed.xml");

        let err = fetch_rss(&client(), &url, "r", "test", &String::new())
            .await
            .expect_err("non-xml body must error");
        assert!(matches!(err, NewsError::UnparseableBody), "got {err:?}");
    }
}
