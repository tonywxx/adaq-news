//! Eastmoney (东方财富) source.
//!
//! Endpoint returns `var ajaxResult=<json>`; we read `LivesList[]`, each item
//! carrying `digest`, `showtime`, `title`, `newsid`, `url_w`. Pagination is keyed
//! by `MaxID`, advanced each call so pages stay disjoint.

use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use reqwest::Client;

use crate::error::NewsError;
use crate::model::{Cursor, FetchResult, NewsItem};
use crate::scrub::{self, ScrubSpec};
use crate::source::NewsSource;
use crate::sources::http::{get_text, shared_client};
use crate::util::looks_like_json;

pub struct Eastmoney {
    client: Client,
    endpoint: String,
}

impl Eastmoney {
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

impl Default for Eastmoney {
    fn default() -> Self {
        Self::new()
    }
}

const ENDPOINT: &str = "http://newsapi.eastmoney.com/kuaixun/v1/getlist_102_ajaxResult_50_1_";

#[async_trait]
impl NewsSource for Eastmoney {
    fn id(&self) -> &'static str {
        "eastmoney"
    }

    fn display_name(&self) -> &'static str {
        "东方财富"
    }

    async fn fetch(&self, since: &Cursor) -> Result<FetchResult, NewsError> {
        let url = format!("{}{}.html", self.endpoint, since);

        // Eastmoney expects our fixed UA; we don't check the status — a non-200
        // just yields an unparseable body that `parse` rejects.
        let (_status, _headers, body) =
            get_text(&self.client, &url, "eastmoney", "adaq-news/0.1", None, None).await?;
        self.parse(since, &body)
    }
}

impl Eastmoney {
    /// Parse an Eastmoney AJAX response into items. This is the pure,
    /// network-free half of [`Eastmoney::fetch`]: it owns the `var ajaxResult=`
    /// prefix strip, the JSON guard, and the item/cursor construction, so the
    /// parsing logic is unit-testable without spinning up an HTTP mock.
    fn parse(&self, since: &Cursor, body: &str) -> Result<FetchResult, NewsError> {
        // Response is prefixed with `var ajaxResult=`; strip it before parsing.
        let json = body.strip_prefix("var ajaxResult=").unwrap_or(body);
        if !looks_like_json(json) {
            return Err(NewsError::UnparseableBody);
        }
        let v: serde_json::Value = serde_json::from_str(json)?;

        let arr = v["LivesList"].as_array().cloned().unwrap_or_default();
        let next_cursor = v["MaxID"].as_str().unwrap_or(since).to_string();

        let mut items = Vec::new();
        for node in arr {
            let digest = match node["digest"].as_str() {
                Some(s) if !s.is_empty() => s,
                _ => continue,
            };
            let content = scrub::apply(&SCRUB, digest);
            let timestamp = parse_showtime(node["showtime"].as_str().unwrap_or(""));

            items.push(NewsItem {
                id: node["newsid"].as_str().unwrap_or("").to_string(),
                source: self.id(),
                content,
                title: node["title"].as_str().map(str::to_owned),
                timestamp,
                url: node["url_w"].as_str().map(str::to_owned),
            });
        }

        Ok(FetchResult { items, next_cursor })
    }
}

/// How to clean Eastmoney raw text: drop the `东方财富网M月D日讯，` dateline,
/// any `【…】` blocks, and a trailing `（…）` attribution.
const SCRUB: ScrubSpec = ScrubSpec {
    dateline: Some(("东方财富网", "讯，")),
    html: false,
    brackets: true,
    trailing_full_paren: true,
    trailing_ascii_paren: false,
};

fn parse_showtime(s: &str) -> Option<DateTime<Utc>> {
    let naive = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok()?;
    Some(Utc.from_utc_datetime(&naive))
}

#[cfg(test)]
mod tests {
    use super::*;
    use httptest::{Expectation, Server, matchers::*, responders::*};

    const BODY: &str = r#"var ajaxResult={"LivesList":[
        {"digest":"东方财富网8月17日讯，市场高开。","showtime":"2026-08-17 08:00:00","title":"市场高开","newsid":"n1","url_w":"https://eastmoney.com/1"},
        {"digest":"【快讯】A股放量上涨（记者张三）","showtime":"2026-08-17 08:01:00","title":"","newsid":"n2","url_w":"https://eastmoney.com/2"}
    ],"MaxID":"page2"}"#;

    fn source(server: &Server) -> Eastmoney {
        Eastmoney::with_endpoint(server.url_str("/kuaixun/"))
    }

    #[tokio::test]
    async fn parses_items_and_advances_maxid() {
        let server = Server::run();
        server.expect(
            Expectation::matching(request::method_path("GET", "/kuaixun/1.html"))
                .times(1)
                .respond_with(status_code(200).body(BODY.to_string())),
        );
        let src = source(&server);

        let fr = src.fetch(&"1".to_string()).await.expect("fetch succeeds");
        assert_eq!(fr.items.len(), 2);
        // Dateline stripped, brackets stripped, trailing attribution peeled.
        assert_eq!(fr.items[0].content, "市场高开。");
        assert_eq!(fr.items[1].content, "A股放量上涨");
        // Cursor comes from MaxID.
        assert_eq!(fr.next_cursor, "page2");
    }

    #[test]
    fn parse_works_without_network() {
        // The pure parse path needs no HTTP mock — it only interprets the body.
        let src = Eastmoney::new();
        let fr = src.parse(&"1".to_string(), BODY).expect("parse");
        assert_eq!(fr.items.len(), 2);
        assert_eq!(fr.items[0].content, "市场高开。");
        assert_eq!(fr.items[1].content, "A股放量上涨");
        assert_eq!(fr.next_cursor, "page2");
    }

    #[tokio::test]
    async fn waf_block_page_is_unparseable() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body("<html>WAF block</html>".to_string())),
        );
        let src = source(&server);

        let err = src
            .fetch(&String::new())
            .await
            .expect_err("HTML must error");
        assert!(matches!(err, NewsError::UnparseableBody), "got {err:?}");
    }

    #[tokio::test]
    async fn empty_digests_are_skipped() {
        let server = Server::run();
        let body = r#"var ajaxResult={"LivesList":[
            {"digest":"","showtime":"2026-08-17 08:00:00","newsid":"n1"},
            {"digest":"keep me","showtime":"2026-08-17 08:00:00","newsid":"n2"}
        ],"MaxID":"p2"}"#;
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body(body.to_string())),
        );
        let src = source(&server);

        let fr = src.fetch(&String::new()).await.expect("fetch succeeds");
        assert_eq!(fr.items.len(), 1);
        assert_eq!(fr.items[0].content, "keep me");
    }
}
