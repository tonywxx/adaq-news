//! The flash-feed adapter — one deep implementation behind "poll a JSON array of
//! timestamped short items".
//!
//! 新浪7x24, 金十数据 and 同花顺 differ in their endpoint, the path to the item
//! array, which fields carry the time / id / body, and how the text is cleaned.
//! They did not differ in anything else, yet each owned a module repeating the
//! same request, the same drop-if-undated rule, the same drop-if-empty rule and
//! the same cursor advance. A feed is now a [`FlashSpec`] row plus this one
//! adapter — the shape [`RssSource`](super::rss::RssSource) already used for
//! plain feeds.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::Client;
use serde_json::Value;

use crate::error::NewsError;
use crate::model::{Cursor, FetchResult, NewsItem};
use crate::scrub::ScrubSpec;
use crate::source::NewsSource;
use crate::sources::dedup::keep_newer;
use crate::sources::fetch::{self, ACCEPT_JSON, BodyKind, CHROME_UA, Request};
use crate::util::parse_beijing_time;

/// A JSON flash feed as a [`NewsSource`]: the whole provider difference is data.
pub struct FlashFeed {
    client: Client,
    endpoint: String,
    id: &'static str,
    display: &'static str,
    spec: &'static FlashSpec,
}

/// How to read one flash feed. Identity and presentation live in the
/// [`SourceSpec`](super::registry::SourceSpec) row that points at it, so a recipe
/// never has to agree with a registry entry about what it is called.
pub struct FlashSpec {
    pub endpoint: &'static str,
    pub referer: &'static str,
    /// Shape of the response body, i.e. how to get at the JSON inside it.
    pub kind: BodyKind,
    /// Path to the item array; empty means the document root.
    pub items: &'static [&'static str],
    pub time: TimeField,
    /// Item id. Read from a JSON string or number, whichever the feed serves.
    pub id_field: &'static [&'static str],
    pub content: &'static [&'static str],
    pub title: Option<&'static [&'static str]>,
    pub url: Option<&'static [&'static str]>,
    pub scrub: ScrubSpec,
}

/// Which field carries the publish time, and in what encoding.
#[derive(Clone, Copy, Debug)]
pub enum TimeField {
    /// `YYYY-MM-DD HH:MM:SS` wall-clock in Beijing time, no offset suffix.
    Beijing(&'static [&'static str]),
    /// Unix seconds, served as either a number or a numeric string.
    UnixSeconds(&'static [&'static str]),
}

impl FlashFeed {
    pub fn new(id: &'static str, display: &'static str, spec: &'static FlashSpec) -> Self {
        Self::at(id, display, spec, spec.endpoint.to_string())
    }

    /// The same recipe reading a different endpoint — the seam tests use to point
    /// a real source at a local mock. Public so a consumer can too.
    pub fn at(
        id: &'static str,
        display: &'static str,
        spec: &'static FlashSpec,
        endpoint: String,
    ) -> Self {
        Self {
            client: fetch::feed_client(),
            endpoint,
            id,
            display,
            spec,
        }
    }

    /// Parse a raw response body into items. The pure, network-free half of
    /// [`NewsSource::fetch`], so the field mapping is unit-testable without an
    /// HTTP mock.
    pub fn parse(&self, since: &Cursor, body: &str) -> Result<FetchResult, NewsError> {
        let root = self.spec.kind.parse_json(body)?;
        let nodes = lookup(&root, self.spec.items)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut all = Vec::with_capacity(nodes.len());
        for node in nodes {
            let Some(ts) = time_of(&node, self.spec.time) else {
                continue;
            };
            let Some(raw) = text(&node, self.spec.content) else {
                continue;
            };
            let content = crate::scrub::apply(&self.spec.scrub, raw);
            // Scrubbed to nothing: nothing to display, announce, or translate.
            if content.is_empty() {
                continue;
            }
            all.push(NewsItem {
                id: id_of(&node, self.spec.id_field),
                source: self.id,
                content,
                title: self
                    .spec
                    .title
                    .and_then(|p| text(&node, p).map(str::to_owned)),
                timestamp: Some(ts),
                url: self
                    .spec
                    .url
                    .and_then(|p| text(&node, p).map(str::to_owned)),
            });
        }
        Ok(keep_newer(all, since))
    }
}

#[async_trait]
impl NewsSource for FlashFeed {
    fn id(&self) -> &'static str {
        self.id
    }

    fn display_name(&self) -> &'static str {
        self.display
    }

    async fn fetch(&self, since: &Cursor) -> Result<FetchResult, NewsError> {
        let body = fetch::get(Request {
            client: &self.client,
            url: &self.endpoint,
            source_id: self.id,
            ua: CHROME_UA,
            referer: Some(self.spec.referer),
            accept: Some(ACCEPT_JSON),
            kind: self.spec.kind,
        })
        .await?;
        self.parse(since, &body)
    }
}

/// Walk a JSON path, `None` as soon as one step is missing.
fn lookup<'a>(root: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(root, |node, key| node.get(*key))
}

fn text<'a>(node: &'a Value, path: &[&str]) -> Option<&'a str> {
    lookup(node, path)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// Upstreams are inconsistent about whether their id is a JSON string or number,
/// so accept either rather than dropping the item over it.
fn id_of(node: &Value, path: &[&str]) -> String {
    match lookup(node, path) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn time_of(node: &Value, field: TimeField) -> Option<DateTime<Utc>> {
    match field {
        TimeField::Beijing(path) => text(node, path).and_then(parse_beijing_time),
        TimeField::UnixSeconds(path) => match lookup(node, path) {
            Some(Value::Number(n)) => n.as_i64().and_then(unix),
            Some(Value::String(s)) => s.parse::<i64>().ok().and_then(unix),
            _ => None,
        },
    }
}

fn unix(seconds: i64) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp(seconds, 0)
}

/// 新浪财经 7x24 — `result.data.feed.list[]`, HTML bodies, Beijing-time
/// `create_time`.
pub static SINA: FlashSpec = FlashSpec {
    endpoint: "https://zhibo.sina.com.cn/api/zhibo/feed?page=1&page_size=50&zhibo_id=152",
    referer: "https://finance.sina.com.cn/7x24/",
    kind: BodyKind::Json,
    items: &["result", "data", "feed", "list"],
    time: TimeField::Beijing(&["create_time"]),
    id_field: &["id"],
    content: &["rich_text"],
    title: None,
    url: None,
    scrub: ScrubSpec {
        dateline: None,
        html: true,
        brackets: true,
        trailing_full_paren: false,
        trailing_ascii_paren: false,
    },
};

/// 金十数据 — a `var newest = […];` JSONP array at the document root, with a
/// `金十数据M月D日讯，` dateline inside the body.
pub static JIN10: FlashSpec = FlashSpec {
    endpoint: "https://www.jin10.com/flash_newest.js",
    referer: "https://www.jin10.com/",
    kind: BodyKind::JsonArray,
    items: &[],
    time: TimeField::Beijing(&["time"]),
    id_field: &["id"],
    content: &["data", "content"],
    title: None,
    url: None,
    scrub: ScrubSpec {
        dateline: Some(("金十数据", "讯，")),
        html: true,
        brackets: true,
        trailing_full_paren: false,
        trailing_ascii_paren: false,
    },
};

/// 同花顺 — `data.list[]`, unix-second `ctime` served as a string, and both a
/// title and an article url.
pub static TONGHUASHUN: FlashSpec = FlashSpec {
    endpoint: "https://news.10jqka.com.cn/tapp/news/push/stock/?page=1&tag=&track=website&pagesize=50",
    referer: "https://news.10jqka.com.cn/realtimenews.html",
    kind: BodyKind::Json,
    items: &["data", "list"],
    time: TimeField::UnixSeconds(&["ctime"]),
    id_field: &["id"],
    content: &["digest"],
    title: Some(&["title"]),
    url: Some(&["url"]),
    scrub: ScrubSpec {
        dateline: None,
        html: false,
        brackets: true,
        // The upstream mixes full- and half-width attribution parentheses.
        trailing_full_paren: true,
        trailing_ascii_paren: true,
    },
};

#[cfg(test)]
mod tests {
    use super::*;
    use httptest::{Expectation, Server, matchers::*, responders::*};

    fn feed(spec: &'static FlashSpec, server: &Server) -> FlashFeed {
        FlashFeed::at("test", "Test", spec, server.url_str("/feed"))
    }

    fn respond(server: &Server, body: impl Into<String>) {
        server.expect(
            Expectation::matching(request::method_path("GET", "/feed"))
                .times(1..)
                .respond_with(status_code(200).body(body.into())),
        );
    }

    const SINA_BODY: &str = r#"{"result":{"data":{"feed":{"list":[
        {"id":5044910,"create_time":"2026-08-18 08:00:01","rich_text":"<p>【快讯】央行开展逆回购操作。</p>"},
        {"id":5044909,"create_time":"2026-08-18 08:01:02","rich_text":"<p>市场高开。</p>"},
        {"id":5044908,"create_time":"bad-time","rich_text":"<p>dropped</p>"},
        {"id":5044907,"create_time":"2026-08-18 08:02:03","rich_text":"<p>【公告】</p>"},
        {"id":5044906,"create_time":"2026-08-18 08:03:04","rich_text":""}
    ]}}}}"#;

    const JIN10_BODY: &str = r#"var newest = [
        {"id":"20260818080001000001","time":"2026-08-18 08:00:01","data":{"content":"【快讯】金十数据8月18日讯，央行开展逆回购操作。"}},
        {"id":9001,"time":"2026-08-18 08:01:02","data":{"content":"金十数据8月18日讯，市场高开。"}},
        {"id":"x3","time":"bad-time","data":{"content":"dropped"}}
    ];"#;

    const THS_BODY: &str = r#"{"code":"200","msg":"成功","data":{"list":[
        {"id":"4972439","title":"期市早盘开盘","digest":"期市早盘开盘，国内期货主力合约多数上涨。","ctime":"1787014799","url":"https://news.10jqka.com.cn/1.shtml"},
        {"id":"4972431","title":"北部湾港集团","digest":"【快讯】北部湾港集团拜访厦门国贸（记者张三）","ctime":1787014633,"url":"https://news.10jqka.com.cn/2.shtml"},
        {"id":"4972421","title":"no-time","digest":"dropped","ctime":"bad","url":""}
    ]}}"#;

    #[test]
    fn sina_maps_fields_and_scrubs() {
        let src = FlashFeed::new("sina", "新浪7x24", &SINA);
        let fr = src.parse(&Cursor::Latest, SINA_BODY).expect("parse");
        // bad-time undated, `<p>【公告】</p>` scrubs to empty, `""` has no body.
        assert_eq!(fr.items.len(), 2);
        assert_eq!(fr.items[0].content, "央行开展逆回购操作。");
        assert_eq!(fr.items[1].content, "市场高开。");
        assert_eq!(fr.items[0].id, "5044910");
        assert_eq!(
            fr.next_cursor.unix_seconds(),
            Some(
                parse_beijing_time("2026-08-18 08:01:02")
                    .unwrap()
                    .timestamp()
            )
        );
    }

    #[test]
    fn jin10_unwraps_jsonp_and_strips_the_dateline() {
        let src = FlashFeed::new("jin10", "金十数据", &JIN10);
        let fr = src.parse(&Cursor::Latest, JIN10_BODY).expect("parse");
        assert_eq!(fr.items.len(), 2);
        assert_eq!(fr.items[0].content, "央行开展逆回购操作。");
        assert_eq!(fr.items[0].id, "20260818080001000001");
        // A numeric id in the same field still reads.
        assert_eq!(fr.items[1].id, "9001");
    }

    #[test]
    fn tonghuashun_reads_both_time_encodings_and_keeps_title_url() {
        let src = FlashFeed::new("10jqka", "同花顺", &TONGHUASHUN);
        let fr = src.parse(&Cursor::Latest, THS_BODY).expect("parse");
        assert_eq!(fr.items.len(), 2, "bad-ctime item must be dropped");
        assert_eq!(fr.items[0].title.as_deref(), Some("期市早盘开盘"));
        assert_eq!(
            fr.items[0].url.as_deref(),
            Some("https://news.10jqka.com.cn/1.shtml")
        );
        assert_eq!(fr.items[1].content, "北部湾港集团拜访厦门国贸");
    }

    #[tokio::test]
    async fn every_feed_survives_a_block_page() {
        for spec in [&SINA, &JIN10, &TONGHUASHUN] {
            let server = Server::run();
            respond(&server, "<html>blocked</html>");
            let err = feed(spec, &server)
                .fetch(&Cursor::Latest)
                .await
                .expect_err("HTML must error");
            assert!(
                matches!(err, NewsError::UnparseableBody),
                "{}: got {err:?}",
                spec.endpoint
            );
        }
    }

    #[tokio::test]
    async fn fetch_goes_through_the_cursor_from_the_endpoint_in_the_spec() {
        let server = Server::run();
        respond(&server, SINA_BODY);
        let src = feed(&SINA, &server);
        let first = src.fetch(&Cursor::Latest).await.expect("fetch");
        assert_eq!(first.items.len(), 2);

        // Resuming from the cursor the previous call returned yields nothing.
        server.expect(
            Expectation::matching(request::method_path("GET", "/feed"))
                .times(1)
                .respond_with(status_code(200).body(SINA_BODY.to_string())),
        );
        let second = src.fetch(&first.next_cursor).await.expect("fetch");
        assert!(second.items.is_empty(), "cursor did not advance");
    }

    #[tokio::test]
    async fn rate_limited_upstream_is_reported_not_swallowed() {
        let server = Server::run();
        server.expect(
            Expectation::matching(request::method_path("GET", "/feed"))
                .times(1)
                .respond_with(status_code(429).body("slow down")),
        );
        let err = feed(&SINA, &server)
            .fetch(&Cursor::Latest)
            .await
            .expect_err("429 must error");
        assert!(matches!(err, NewsError::RateLimited(None)), "got {err:?}");
    }
}
