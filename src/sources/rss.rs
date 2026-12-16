//! Shared RSS 2.0 fetch/parse for English news sources.
//!
//! FinancialJuice, Google News and Yahoo Finance all expose standard RSS with a
//! `pubDate` and an HTML `description`. The request, the upstream-status policy,
//! and the cursor dedup now live behind [`fetch`] and
//! [`keep_newer`], so [`RssSource`] carries only the
//! endpoint, referer, and ids that distinguish one feed from another — one row of
//! data per feed, not one module per feed.

use std::io::Cursor;

use async_trait::async_trait;
use reqwest::Client;

use crate::error::NewsError;
use crate::model::{Cursor as PCursor, FetchResult, NewsItem};
use crate::scrub;
use crate::source::NewsSource;
use crate::sources::{
    dedup::keep_newer,
    fetch::{self, BodyKind, CHROME_UA, Request},
};
use crate::util::parse_rfc2822;

const ACCEPT_XML: &str = "application/rss+xml, application/xml;q=0.9, */*;q=0.8";

/// A plain RSS feed as a [`NewsSource`].
pub struct RssSource {
    client: Client,
    id: &'static str,
    display: &'static str,
    endpoint: String,
    referer: &'static str,
}

impl RssSource {
    pub fn new(
        id: &'static str,
        display: &'static str,
        endpoint: &'static str,
        referer: &'static str,
    ) -> Self {
        Self::at(id, display, endpoint.to_string(), referer)
    }

    /// The same feed description reading another endpoint — the seam tests use to
    /// point a real feed at a local mock.
    pub fn at(
        id: &'static str,
        display: &'static str,
        endpoint: String,
        referer: &'static str,
    ) -> Self {
        Self {
            client: fetch::feed_client(),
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
        let body = fetch::get(Request {
            client: &self.client,
            url: &self.endpoint,
            source_id: self.id,
            ua: CHROME_UA,
            referer: Some(self.referer),
            accept: Some(ACCEPT_XML),
            kind: BodyKind::Xml,
        })
        .await?;
        parse_rss(self.id, since, &body)
    }
}

/// Parse an RSS 2.0 body into items. The pure, network-free half of
/// [`RssSource::fetch`]: owns the channel read and item/cursor construction, so
/// the parsing logic is unit-testable without an HTTP mock.
pub fn parse_rss(
    source_id: &'static str,
    since: &PCursor,
    text: &str,
) -> Result<FetchResult, NewsError> {
    let channel =
        rss::Channel::read_from(Cursor::new(text)).map_err(|_| NewsError::UnparseableBody)?;

    let mut all = Vec::new();
    for it in channel.items {
        let Some(ts) = it.pub_date.as_deref().and_then(parse_rfc2822) else {
            continue;
        };
        let raw_desc = scrub::strip_html(it.description.as_deref().unwrap_or(""));
        // FinancialJuice puts the headline in <title> and leaves <description>
        // empty for most items; fall back to the title so those headlines are
        // not silently dropped.
        let (content, title) = if raw_desc.is_empty() {
            match it.title.filter(|t| !t.is_empty()) {
                Some(t) => (t.clone(), None),
                None => continue,
            }
        } else {
            (raw_desc, it.title)
        };
        if content.is_empty() {
            continue;
        }
        let id = it
            .guid
            .map(|g| g.value)
            .filter(|v| !v.is_empty())
            .or(it.link.clone())
            .unwrap_or_default();
        all.push(NewsItem {
            id,
            source: source_id,
            content,
            title,
            timestamp: Some(ts),
            url: it.link,
        });
    }

    Ok(keep_newer(all, since))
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

    fn feed(server: &Server) -> RssSource {
        RssSource::at("test", "Test", server.url_str("/feed.xml"), "r")
    }

    /// Serve `FEED` (or the given body) with 200 from the feed path.
    fn respond(server: &Server, body: &str) {
        server.expect(
            Expectation::matching(request::method_path("GET", "/feed.xml"))
                .times(1..)
                .respond_with(status_code(200).body(body.to_string())),
        );
    }

    #[tokio::test]
    async fn parses_items_and_advances_cursor() {
        let server = Server::run();
        respond(&server, FEED);

        let fr = feed(&server)
            .fetch(&PCursor::Latest)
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
        assert_eq!(fr.next_cursor.unix_seconds(), expected.parse().ok());
    }

    #[test]
    fn parse_works_without_network() {
        // The pure parse path needs no HTTP mock — only the feed body.
        let fr = parse_rss("test", &PCursor::Latest, FEED).expect("parse");
        assert_eq!(fr.items.len(), 2, "no-date item must be dropped");
        assert_eq!(fr.items[0].content, "Market opens higher");
        assert_eq!(fr.items[0].url.as_deref(), Some("https://example.com/1"));
        // Empty description falls back to the title.
        assert_eq!(fr.items[1].content, "Headline Two");
    }

    #[tokio::test]
    async fn returns_only_items_newer_than_cursor() {
        let server = Server::run();
        respond(&server, FEED);
        let src = feed(&server);

        // First poll: everything returned, cursor set to the newest item.
        let first = src.fetch(&PCursor::Latest).await.expect("first fetch");
        assert_eq!(first.items.len(), 2);

        // Second poll with the advanced cursor: nothing older remains.
        let second = src.fetch(&first.next_cursor).await.expect("second fetch");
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
            Expectation::matching(request::method_path("GET", "/feed.xml"))
                .times(1)
                .respond_with(status_code(429).insert_header("Retry-After", "45")),
        );

        let err = feed(&server)
            .fetch(&PCursor::Latest)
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
            // A body that *is* XML, so the status itself is all there is to report.
            Expectation::matching(request::method_path("GET", "/feed.xml"))
                .times(1)
                .respond_with(status_code(500).body(FEED.to_string())),
        );

        let err = feed(&server)
            .fetch(&PCursor::Latest)
            .await
            .expect_err("500 must error");
        assert!(matches!(err, NewsError::UpstreamStatus(500)), "got {err:?}");
    }

    #[tokio::test]
    async fn unparseable_body_reported() {
        let server = Server::run();
        respond(&server, "not xml at all");

        let err = feed(&server)
            .fetch(&PCursor::Latest)
            .await
            .expect_err("non-xml body must error");
        assert!(matches!(err, NewsError::UnparseableBody), "got {err:?}");
    }
}
