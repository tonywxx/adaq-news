//! Tonghuashun (同花顺) source — Chinese real-time financial news feed.
//!
//! The realtime page loads `https://news.10jqka.com.cn/tapp/news/push/stock/`,
//! returning JSON with `data.list[]`. Each item carries an incrementing numeric
//! `id`, a unix-second `ctime`, a `title`, and a `digest` body. The cursor is the
//! newest item's unix-second timestamp, so only strictly newer items come through.

use crate::error::NewsError;
use crate::model::{Cursor, FetchResult, NewsItem};
use crate::scrub::{self, ScrubSpec};
use crate::source::NewsSource;
use crate::sources::dedup::keep_newer;
use crate::sources::http::{CHROME_UA, get_text, shared_client};
use crate::util::looks_like_json;
use async_trait::async_trait;
use chrono::DateTime;
use reqwest::Client;

pub struct Tonghuashun {
    client: Client,
    endpoint: String,
}

impl Tonghuashun {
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

impl Default for Tonghuashun {
    fn default() -> Self {
        Self::new()
    }
}

const ENDPOINT: &str =
    "https://news.10jqka.com.cn/tapp/news/push/stock/?page=1&tag=&track=website&pagesize=50";

#[async_trait]
impl NewsSource for Tonghuashun {
    fn id(&self) -> &'static str {
        "10jqka"
    }

    fn display_name(&self) -> &'static str {
        "同花顺"
    }

    async fn fetch(&self, since: &Cursor) -> Result<FetchResult, NewsError> {
        let (_status, _headers, body) = get_text(
            &self.client,
            &self.endpoint,
            "10jqka",
            CHROME_UA,
            Some("https://news.10jqka.com.cn/realtimenews.html"),
            Some("application/json, text/plain, */*"),
        )
        .await?;
        self.parse(since, &body)
    }
}

impl Tonghuashun {
    /// Parse a Tonghuashun feed into items. Pure, network-free half of
    /// [`Tonghuashun::fetch`]: owns the JSON guard and item/cursor construction,
    /// so it is unit-testable without an HTTP mock.
    fn parse(&self, since: &Cursor, body: &str) -> Result<FetchResult, NewsError> {
        if !looks_like_json(body) {
            return Err(NewsError::UnparseableBody);
        }
        let v: serde_json::Value = serde_json::from_str(body)?;

        let arr = v["data"]["list"].as_array().cloned().unwrap_or_default();

        let since_ts = since.parse::<i64>().unwrap_or(0);
        let mut all = Vec::new();
        for node in arr {
            // ctime is a unix-second string in the upstream JSON.
            let ts = node["ctime"]
                .as_str()
                .and_then(|s| s.parse::<i64>().ok())
                .and_then(|s| DateTime::from_timestamp(s, 0));
            let ts = match ts {
                Some(t) => t,
                // Unparseable time → cannot dedup; drop it.
                None => continue,
            };
            let raw = match node["digest"].as_str() {
                Some(s) if !s.is_empty() => s,
                _ => continue,
            };
            let content = scrub::apply(&SCRUB, raw);
            if content.is_empty() {
                continue;
            }
            all.push(NewsItem {
                id: node["id"].as_str().unwrap_or("").to_string(),
                source: self.id(),
                content,
                title: node["title"].as_str().map(str::to_owned),
                timestamp: Some(ts),
                url: node["url"].as_str().map(str::to_owned),
            });
        }

        let (items, next_cursor) = keep_newer(all, since_ts);
        Ok(FetchResult { items, next_cursor })
    }
}

/// How to clean Tonghuashun raw text: strip `【…】` blocks and any trailing
/// attribution (全角 or 半角 parentheses — the upstream mixes both).
const SCRUB: ScrubSpec = ScrubSpec {
    html: false,
    brackets: true,
    dateline: None,
    trailing_full_paren: true,
    trailing_ascii_paren: true,
};

#[cfg(test)]
mod tests {
    use super::*;
    use httptest::{Expectation, Server, matchers::*, responders::*};

    const BODY: &str = r#"{"code":"200","msg":"成功","data":{"list":[
        {"id":"4972439","title":"期市早盘开盘","digest":"期市早盘开盘，国内期货主力合约多数上涨。","ctime":"1787014799","url":"https://news.10jqka.com.cn/1.shtml"},
        {"id":"4972431","title":"北部湾港集团","digest":"【快讯】北部湾港集团拜访厦门国贸（记者张三）","ctime":"1787014633","url":"https://news.10jqka.com.cn/2.shtml"},
        {"id":"4972421","title":"no-time","digest":"dropped","ctime":"bad","url":""}
    ]}}"#;

    fn source(server: &Server) -> Tonghuashun {
        Tonghuashun::with_endpoint(server.url_str("/tapp/news/push/stock/"))
    }

    #[tokio::test]
    async fn parses_json_and_dedups_by_ctime() {
        let server = Server::run();
        server.expect(
            Expectation::matching(request::method_path("GET", "/tapp/news/push/stock/"))
                .times(1)
                .respond_with(status_code(200).body(BODY.to_string())),
        );
        let src = source(&server);

        let fr = src.fetch(&String::new()).await.expect("fetch succeeds");
        assert_eq!(fr.items.len(), 2, "bad-time item must be dropped");
        // Brackets stripped, trailing attribution peeled.
        assert_eq!(
            fr.items[0].content,
            "期市早盘开盘，国内期货主力合约多数上涨。"
        );
        assert_eq!(fr.items[1].content, "北部湾港集团拜访厦门国贸");
        assert_eq!(fr.items[0].title.as_deref(), Some("期市早盘开盘"));
        assert_eq!(
            fr.items[0].url.as_deref(),
            Some("https://news.10jqka.com.cn/1.shtml")
        );
        // Cursor advances to the newest ctime.
        assert_eq!(fr.next_cursor, "1787014799");
    }

    #[test]
    fn parse_works_without_network() {
        let src = Tonghuashun::new();
        let fr = src.parse(&String::new(), BODY).expect("parse");
        assert_eq!(fr.items.len(), 2, "bad-time item must be dropped");
        assert_eq!(fr.items[1].content, "北部湾港集团拜访厦门国贸");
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
