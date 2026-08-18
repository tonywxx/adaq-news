//! Sina Finance 7x24 (新浪财经 7x24) source — Chinese real-time news feed.
//!
//! The live page loads `https://zhibo.sina.com.cn/api/zhibo/feed` with
//! `zhibo_id=152`, returning JSON with `result.data.feed.list[]`. Each item
//! carries an incrementing numeric `id`, a Beijing-time `create_time`, and an
//! HTML `rich_text` body. The cursor is the newest item's unix-second timestamp,
//! so only strictly newer items come through.

use async_trait::async_trait;
use reqwest::Client;

use crate::error::NewsError;
use crate::model::{Cursor, FetchResult, NewsItem};
use crate::scrub::{self, ScrubSpec};
use crate::source::NewsSource;
use crate::sources::dedup::keep_newer;
use crate::sources::http::{CHROME_UA, get_text, shared_client};
use crate::util::{looks_like_json, parse_beijing_time};

pub struct Sina7x24 {
    client: Client,
    endpoint: String,
}

impl Sina7x24 {
    pub fn new() -> Self {
        Self {
            client: shared_client(),
            endpoint: ENDPOINT.to_string(),
        }
    }

    /// Point the source at a different endpoint (used by tests to hit a local
    /// mock server).
    #[cfg(test)]
    fn with_endpoint(endpoint: String) -> Self {
        Self {
            client: shared_client(),
            endpoint,
        }
    }
}

impl Default for Sina7x24 {
    fn default() -> Self {
        Self::new()
    }
}

const ENDPOINT: &str = "https://zhibo.sina.com.cn/api/zhibo/feed?page=1&page_size=50&zhibo_id=152";

#[async_trait]
impl NewsSource for Sina7x24 {
    fn id(&self) -> &'static str {
        "sina"
    }

    fn display_name(&self) -> &'static str {
        "新浪7x24"
    }

    async fn fetch(&self, since: &Cursor) -> Result<FetchResult, NewsError> {
        let (_status, _headers, body) = get_text(
            &self.client,
            &self.endpoint,
            "sina",
            CHROME_UA,
            Some("https://finance.sina.com.cn/7x24/"),
            Some("application/json, text/plain, */*"),
        )
        .await?;
        self.parse(since, &body)
    }
}

impl Sina7x24 {
    /// Parse a Sina 7x24 feed into items. Pure, network-free half of
    /// [`Sina7x24::fetch`]: owns the JSON guard and item/cursor construction,
    /// so it is unit-testable without an HTTP mock.
    fn parse(&self, since: &Cursor, body: &str) -> Result<FetchResult, NewsError> {
        if !looks_like_json(body) {
            return Err(NewsError::UnparseableBody);
        }
        let v: serde_json::Value = serde_json::from_str(body)?;

        let arr = v["result"]["data"]["feed"]["list"]
            .as_array()
            .cloned()
            .unwrap_or_default();

        let since_ts = since.parse::<i64>().unwrap_or(0);
        let mut all = Vec::new();
        for node in arr {
            let ts = node["create_time"].as_str().and_then(parse_beijing_time);
            let ts = match ts {
                Some(t) => t,
                // Unparseable time → cannot dedup; drop it.
                None => continue,
            };
            let raw = match node["rich_text"].as_str() {
                Some(s) if !s.is_empty() => s,
                _ => continue,
            };
            let content = scrub::apply(&SCRUB, raw);
            if content.is_empty() {
                continue;
            }
            all.push(NewsItem {
                id: node["id"]
                    .as_i64()
                    .map(|i| i.to_string())
                    .unwrap_or_default(),
                source: self.id(),
                content,
                title: None,
                timestamp: Some(ts),
                url: None,
            });
        }

        let (items, next_cursor) = keep_newer(all, since_ts);
        Ok(FetchResult { items, next_cursor })
    }
}

/// How to clean Sina 7x24 raw text: strip inline HTML and any `【…】` blocks.
const SCRUB: ScrubSpec = ScrubSpec {
    html: true,
    brackets: true,
    dateline: None,
    trailing_full_paren: false,
    trailing_ascii_paren: false,
};

#[cfg(test)]
mod tests {
    use super::*;
    use httptest::{Expectation, Server, matchers::*, responders::*};

    const BODY: &str = r#"{"result":{"data":{"feed":{"list":[
        {"id":5044910,"create_time":"2026-08-18 08:00:01","rich_text":"<p>【快讯】央行开展逆回购操作。</p>"},
        {"id":5044909,"create_time":"2026-08-18 08:01:02","rich_text":"<p>市场高开。</p>"},
        {"id":5044908,"create_time":"bad-time","rich_text":"<p>dropped</p>"}
    ]}}}}"#;

    fn source(server: &Server) -> Sina7x24 {
        Sina7x24::with_endpoint(server.url_str("/api/zhibo/feed"))
    }

    #[tokio::test]
    async fn parses_json_and_dedups_by_time() {
        let server = Server::run();
        server.expect(
            Expectation::matching(request::method_path("GET", "/api/zhibo/feed"))
                .times(1)
                .respond_with(status_code(200).body(BODY.to_string())),
        );
        let src = source(&server);

        let fr = src.fetch(&String::new()).await.expect("fetch succeeds");
        assert_eq!(fr.items.len(), 2, "bad-time item must be dropped");
        // HTML tags stripped, brackets stripped.
        assert_eq!(fr.items[0].content, "央行开展逆回购操作。");
        assert_eq!(fr.items[1].content, "市场高开。");
        assert_eq!(fr.items[0].id, "5044910");
        // Cursor advances to the newest item's unix timestamp.
        let expected = parse_beijing_time("2026-08-18 08:01:02")
            .unwrap()
            .timestamp()
            .to_string();
        assert_eq!(fr.next_cursor, expected);
    }

    #[test]
    fn parse_works_without_network() {
        let src = Sina7x24::new();
        let fr = src.parse(&String::new(), BODY).expect("parse");
        assert_eq!(fr.items.len(), 2, "bad-time item must be dropped");
        assert_eq!(fr.items[0].content, "央行开展逆回购操作。");
        assert_eq!(fr.items[1].content, "市场高开。");
    }

    #[tokio::test]
    async fn waf_block_page_is_unparseable() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body("<html>blocked</html>".to_string())),
        );
        let src = source(&server);

        let err = src
            .fetch(&String::new())
            .await
            .expect_err("HTML must error");
        assert!(matches!(err, NewsError::UnparseableBody), "got {err:?}");
    }
}
