//! Eastmoney (东方财富) source.
//!
//! Endpoint returns `var ajaxResult=<json>`; we read `LivesList[]`, each item
//! carrying `digest`, `showtime`, `title`, `newsid`, `url_w`. Pagination is keyed
//! by `MaxID`, advanced each call so pages stay disjoint — which is why this
//! source, alone, treats [`Cursor`] as an opaque string rather than a timestamp.

use async_trait::async_trait;
use reqwest::Client;

use crate::error::NewsError;
use crate::model::{Cursor, FetchResult, NewsItem};
use crate::scrub::{self, ScrubSpec};
use crate::source::NewsSource;
use crate::sources::fetch::{self, BodyKind, LIBRARY_UA, Request};
use crate::util::parse_beijing_time;

const ENDPOINT: &str = "http://newsapi.eastmoney.com/kuaixun/v1/getlist_102_ajaxResult_50_1_";

/// How to clean Eastmoney raw text: drop the `东方财富网M月D日讯，` dateline,
/// any `【…】` blocks, and a trailing `（…）` attribution.
const SCRUB: ScrubSpec = ScrubSpec {
    dateline: Some(("东方财富网", "讯，")),
    html: false,
    brackets: true,
    trailing_full_paren: true,
    trailing_ascii_paren: false,
};

pub struct Eastmoney {
    client: Client,
    endpoint: String,
}

impl Eastmoney {
    pub fn new() -> Self {
        Self::at(ENDPOINT.to_string())
    }

    /// Read from another endpoint — the seam tests use to hit a local mock.
    pub fn at(endpoint: String) -> Self {
        Self {
            client: fetch::feed_client(),
            endpoint,
        }
    }
}

impl Default for Eastmoney {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl NewsSource for Eastmoney {
    fn id(&self) -> &'static str {
        "eastmoney"
    }

    fn display_name(&self) -> &'static str {
        "东方财富"
    }

    async fn fetch(&self, since: &Cursor) -> Result<FetchResult, NewsError> {
        // The `MaxID` slot sits in the path; an empty one asks for the first page.
        let url = format!("{}{}.html", self.endpoint, since.token());
        let body = fetch::get(Request {
            client: &self.client,
            url: &url,
            source_id: self.id(),
            ua: LIBRARY_UA,
            referer: None,
            accept: None,
            kind: BodyKind::PrefixedJson("var ajaxResult="),
        })
        .await?;
        self.parse(since, &body)
    }
}

impl Eastmoney {
    /// Parse an Eastmoney AJAX response into items. The pure, network-free half
    /// of [`NewsSource::fetch`]: owns the `var ajaxResult=` strip, the JSON guard,
    /// and the item/cursor construction, so it is unit-testable without an HTTP
    /// mock.
    pub fn parse(&self, since: &Cursor, body: &str) -> Result<FetchResult, NewsError> {
        let v = BodyKind::PrefixedJson("var ajaxResult=").parse_json(body)?;

        let arr = v["LivesList"].as_array().cloned().unwrap_or_default();
        let next_cursor = match v["MaxID"].as_str().filter(|s| !s.trim().is_empty()) {
            Some(page) => Cursor::Resume(page.to_string()),
            None => since.clone(),
        };

        let mut items = Vec::new();
        for node in arr {
            let Some(digest) = node["digest"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let content = scrub::apply(&SCRUB, digest);
            if content.is_empty() {
                continue;
            }
            items.push(NewsItem {
                id: node["newsid"]
                    .as_str()
                    .filter(|id| !id.trim().is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("{}:{content}", node["showtime"])),
                source: self.id(),
                content,
                title: node["title"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                // `showtime` is Beijing wall-clock with no offset suffix; the old
                // local parse here assumed UTC and shifted every item by 8h.
                timestamp: parse_beijing_time(node["showtime"].as_str().unwrap_or("")),
                url: node["url_w"].as_str().map(str::to_owned),
            });
        }

        Ok(FetchResult { items, next_cursor })
    }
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
        Eastmoney::at(server.url_str("/kuaixun/"))
    }

    #[tokio::test]
    async fn parses_items_and_advances_maxid() {
        let server = Server::run();
        server.expect(
            Expectation::matching(request::method_path("GET", "/kuaixun/1.html"))
                .times(1)
                .respond_with(status_code(200).body(BODY.to_string())),
        );

        let fr = source(&server)
            .fetch(&Cursor::Resume("1".into()))
            .await
            .expect("fetch succeeds");
        assert_eq!(fr.items.len(), 2);
        // Dateline stripped, brackets stripped, trailing attribution peeled.
        assert_eq!(fr.items[0].content, "市场高开。");
        assert_eq!(fr.items[1].content, "A股放量上涨");
        // An empty title is absent, not Some("").
        assert_eq!(fr.items[1].title, None);
        // Cursor comes from MaxID.
        assert_eq!(fr.next_cursor, Cursor::Resume("page2".into()));
    }

    #[test]
    fn parse_works_without_network() {
        // The pure parse path needs no HTTP mock — it only interprets the body.
        let src = Eastmoney::new();
        let fr = src.parse(&Cursor::Resume("1".into()), BODY).expect("parse");
        assert_eq!(fr.items.len(), 2);
        assert_eq!(fr.items[0].content, "市场高开。");
        assert_eq!(fr.next_cursor, Cursor::Resume("page2".into()));
    }

    #[test]
    fn showtime_is_beijing_wall_clock() {
        let src = Eastmoney::new();
        let fr = src.parse(&Cursor::Resume("1".into()), BODY).expect("parse");
        assert_eq!(
            fr.items[0]
                .timestamp
                .expect("timestamp")
                .to_rfc3339()
                .as_str(),
            "2026-08-17T00:00:00+00:00"
        );
    }

    #[test]
    fn a_missing_maxid_keeps_the_incoming_cursor() {
        let src = Eastmoney::new();
        let body = r#"var ajaxResult={"LivesList":[]}"#;
        let since = Cursor::Resume("keep".into());
        let fr = src.parse(&since, body).expect("parse");
        assert_eq!(fr.next_cursor, since);
    }

    #[tokio::test]
    async fn waf_block_page_is_unparseable() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body("<html>WAF block</html>".to_string())),
        );

        let err = source(&server)
            .fetch(&Cursor::Latest)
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

        let fr = source(&server)
            .fetch(&Cursor::Latest)
            .await
            .expect("fetch succeeds");
        assert_eq!(fr.items.len(), 1);
        assert_eq!(fr.items[0].content, "keep me");
    }
}
