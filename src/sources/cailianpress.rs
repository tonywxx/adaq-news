//! Cailianpress (财联社) source.
//!
//! Endpoint returns JSON; we read `data.roll_data[]`, each item carrying a `ctime`
//! (unix seconds) and `content`. The cursor is the newest `ctime` we have seen.
//!
//! NOTE: the historical `cls.cn/nodeapi/updateTelegraphList` endpoint returns a
//! 404 (app-level) as of 2026 — Cailianpress redesigned their API and now appears
//! to require signed requests. This source is kept for when a working endpoint is
//! wired in; it is NOT registered by the default CLI (`live`) in v1.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::Client;

use crate::error::NewsError;
use crate::model::{Cursor, FetchResult, NewsItem};
use crate::scrub::{self, ScrubSpec};
use crate::source::NewsSource;
use crate::sources::dedup::keep_newer;
use crate::sources::fetch::{self, ACCEPT_JSON, BodyKind, CHROME_UA, Request};

const ENDPOINT: &str = "https://www.cls.cn/nodeapi/updateTelegraphList?app=CailianpressWeb&category=\
&hasFirstVipArticle=1&os=web&rn=20&subscribedColumnIds=&sv=7.7.5&";

/// How to clean Cailianpress raw text: drop the `财联社M月D日电，` dateline and
/// any `【…】` blocks.
const SCRUB: ScrubSpec = ScrubSpec {
    dateline: Some(("财联社", "电，")),
    html: false,
    brackets: true,
    trailing_full_paren: false,
    trailing_ascii_paren: false,
};

pub struct Cailianpress {
    client: Client,
    endpoint: String,
}

impl Cailianpress {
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

impl Default for Cailianpress {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl NewsSource for Cailianpress {
    fn id(&self) -> &'static str {
        "cailianpress"
    }

    fn display_name(&self) -> &'static str {
        "财联社"
    }

    async fn fetch(&self, since: &Cursor) -> Result<FetchResult, NewsError> {
        // Unlike the other flash feeds, Cailianpress takes the cursor *in the
        // request*, so an absent position has to be answered here: `LastTime`
        // wants a unix second, and "newest available" is now.
        let lower_bound = since
            .unix_seconds()
            .unwrap_or_else(|| Utc::now().timestamp());
        // The upstream bound is exclusive, so re-read the boundary second.
        let lower_bound = if since.token().contains(':') {
            lower_bound.saturating_sub(1)
        } else {
            lower_bound
        };
        let url = format!("{}lastTime={lower_bound}", self.endpoint);

        // Cailianpress wants a browser UA plus referer/accept json so it answers
        // with JSON rather than a WAF page.
        let body = fetch::get(Request {
            client: &self.client,
            url: &url,
            source_id: self.id(),
            ua: CHROME_UA,
            referer: Some("https://www.cls.cn/telegraph"),
            accept: Some(ACCEPT_JSON),
            kind: BodyKind::Json,
        })
        .await?;
        if since.unix_seconds().is_some() {
            self.parse_since(since, &body)
        } else {
            self.parse(lower_bound, &body)
        }
    }
}

impl Cailianpress {
    /// Parse a Cailianpress response into items. The pure, network-free half of
    /// [`NewsSource::fetch`]: owns the `update_num` short-circuit, the JSON guard,
    /// and the item/cursor construction.
    ///
    /// `lower_bound` is the unix second the request asked the endpoint to cut at,
    /// which for this source *is* the cursor: it never advances backwards, so a
    /// read that found nothing new resumes from the same bound.
    pub fn parse(&self, lower_bound: i64, body: &str) -> Result<FetchResult, NewsError> {
        self.parse_since(&Cursor::Resume(lower_bound.to_string()), body)
    }

    fn parse_since(&self, since: &Cursor, body: &str) -> Result<FetchResult, NewsError> {
        let v = BodyKind::Json.parse_json(body)?;

        if v["data"]["update_num"].as_i64().unwrap_or(0) == 0 {
            return Ok(FetchResult {
                items: Vec::new(),
                next_cursor: since.clone(),
            });
        }

        let nodes = v["data"]["roll_data"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut all = Vec::with_capacity(nodes.len());
        for node in nodes {
            // Several stories may share a publication second.
            let Some(ctime) = node["ctime"].as_i64().filter(|c| *c > 0) else {
                continue;
            };
            let Some(raw) = node["content"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let content = scrub::apply(&SCRUB, raw);
            if content.is_empty() {
                continue;
            }
            all.push(NewsItem {
                id: match &node["id"] {
                    serde_json::Value::String(id) if !id.trim().is_empty() => id.clone(),
                    serde_json::Value::Number(id) => id.to_string(),
                    _ => format!("{ctime}:{content}"),
                },
                source: self.id(),
                content,
                title: None,
                timestamp: DateTime::from_timestamp(ctime, 0),
                url: None,
            });
        }

        Ok(keep_newer(all, since))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use httptest::{Expectation, Server, matchers::*, responders::*};

    const BODY: &str = r#"{"data":{"update_num":2,"roll_data":[
        {"ctime":1787202060,"content":"财联社8月17日电，央行今日开展逆回购操作。"},
        {"ctime":0,"content":"no timestamp, dropped"},
        {"ctime":1787202061,"content":"【快讯】美债收益率下行"},
        {"ctime":1787202062,"content":"财联社8月17日电，【公告】"}
    ]}}"#;

    fn source(server: &Server) -> Cailianpress {
        Cailianpress::at(server.url_str("/telegraph?"))
    }

    #[tokio::test]
    async fn parses_and_dedups_by_ctime() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1..)
                .respond_with(status_code(200).body(BODY.to_string())),
        );

        let fr = source(&server)
            .fetch(&Cursor::Resume("0".into()))
            .await
            .expect("fetch succeeds");
        // ctime 0 dropped; a body that scrubs to nothing dropped.
        assert_eq!(fr.items.len(), 2);
        assert_eq!(fr.items[0].content, "央行今日开展逆回购操作。");
        assert_eq!(fr.items[1].content, "美债收益率下行");
        assert_eq!(fr.next_cursor.unix_seconds(), Some(1787202061));
    }

    #[tokio::test]
    async fn latest_bounds_at_now_and_holds_the_cursor_still() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body(BODY.to_string())),
        );
        // Every fixture ctime predates the test clock, so a `Latest` read bounded
        // at now yields nothing — and must not invent a bogus resume position.
        let fr = source(&server)
            .fetch(&Cursor::Latest)
            .await
            .expect("fetch succeeds");
        assert!(fr.items.is_empty());
        // Bounded at now, so it resumes from now — not from a bogus epoch.
        assert!(
            matches!(fr.next_cursor, Cursor::Resume(_)),
            "{:?}",
            fr.next_cursor
        );
    }

    #[tokio::test]
    async fn no_updates_short_circuits_without_moving_the_cursor() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body(r#"{"data":{"update_num":0}}"#.to_string())),
        );
        let since = Cursor::Resume("1787202060".into());
        let fr = source(&server).fetch(&since).await.expect("fetch succeeds");
        assert!(fr.items.is_empty());
        assert_eq!(fr.next_cursor, since);
    }

    #[tokio::test]
    async fn waf_block_page_is_unparseable() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body("<html>challenge</html>".to_string())),
        );

        let err = source(&server)
            .fetch(&Cursor::Latest)
            .await
            .expect_err("HTML must error");
        assert!(matches!(err, NewsError::UnparseableBody), "got {err:?}");
    }
}
