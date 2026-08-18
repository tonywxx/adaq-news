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
use crate::sources::http::{CHROME_UA, get_text, shared_client};
use crate::util::looks_like_json;

pub struct Cailianpress {
    client: Client,
    endpoint: String,
}

/// How to clean Cailianpress raw text: drop the `财联社M月D日电，` dateline and
/// any `【…】` blocks.
const SCRUB: ScrubSpec = ScrubSpec {
    dateline: Some(("财联社", "电，")),
    html: false,
    brackets: true,
    trailing_full_paren: false,
    trailing_ascii_paren: false,
};

impl Cailianpress {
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

impl Default for Cailianpress {
    fn default() -> Self {
        Self::new()
    }
}

const ENDPOINT: &str = "https://www.cls.cn/nodeapi/updateTelegraphList?app=CailianpressWeb&category=\
&hasFirstVipArticle=1&os=web&rn=20&subscribedColumnIds=&sv=7.7.5&";

#[async_trait]
impl NewsSource for Cailianpress {
    fn id(&self) -> &'static str {
        "cailianpress"
    }

    fn display_name(&self) -> &'static str {
        "财联社"
    }

    async fn fetch(&self, since: &Cursor) -> Result<FetchResult, NewsError> {
        // Empty cursor → "most recent available" → use now as the lower bound so we
        // only ever see items strictly newer than startup.
        let sent = if since.is_empty() {
            Utc::now().timestamp()
        } else {
            since
                .parse::<i64>()
                .unwrap_or_else(|_| Utc::now().timestamp())
        };
        let url = format!("{}lastTime={sent}", self.endpoint);

        // Cailianpress wants a browser UA plus referer/accept json so it answers
        // with JSON rather than a WAF page.
        let (_status, _headers, body) = get_text(
            &self.client,
            &url,
            "cailianpress",
            CHROME_UA,
            Some("https://www.cls.cn/telegraph"),
            Some("application/json, text/plain, */*"),
        )
        .await?;
        if !looks_like_json(&body) {
            return Err(NewsError::UnparseableBody);
        }
        let v: serde_json::Value = serde_json::from_str(&body)?;

        if v["data"]["update_num"].as_i64().unwrap_or(0) == 0 {
            return Ok(FetchResult {
                items: Vec::new(),
                next_cursor: since.clone(),
            });
        }

        let mut all = Vec::new();
        if let Some(arr) = v["data"]["roll_data"].as_array() {
            for node in arr {
                let ctime = node["ctime"].as_i64().unwrap_or(0);
                if ctime == 0 {
                    // Unparseable timestamp → cannot dedup; drop it.
                    continue;
                }
                let raw = match node["content"].as_str() {
                    Some(s) if !s.is_empty() => s,
                    _ => continue,
                };
                let content = scrub::apply(&SCRUB, raw);
                all.push(NewsItem {
                    id: ctime.to_string(),
                    source: self.id(),
                    content,
                    title: None,
                    timestamp: Some(DateTime::from_timestamp(ctime, 0).unwrap_or_else(Utc::now)),
                    url: None,
                });
            }
        }

        // Keep only items strictly newer than `sent` (no duplicates), advancing
        // the cursor to the newest ctime seen.
        let (items, next_cursor) = keep_newer(all, sent);
        Ok(FetchResult { items, next_cursor })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use httptest::{Expectation, Server, matchers::*, responders::*};

    const BODY: &str = r#"{"data":{"update_num":2,"roll_data":[
        {"ctime":1787202060,"content":"财联社8月17日电，央行今日开展逆回购操作。"},
        {"ctime":0,"content":"no timestamp, dropped"},
        {"ctime":1787202061,"content":"【快讯】美债收益率下行"}
    ]}}"#;

    fn source(server: &Server) -> Cailianpress {
        Cailianpress::with_endpoint(server.url_str("/telegraph?"))
    }

    #[tokio::test]
    async fn parses_and_dedups_by_ctime() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1..)
                .respond_with(status_code(200).body(BODY.to_string())),
        );
        let src = source(&server);

        // Empty cursor → lower bound = now; both items are in the future
        // relative to real "now" in 2026-08-17? No: ctime 1787202060 is
        // 2026-08-17T07:41:00Z. Use an explicit cursor far in the past instead.
        let fr = src.fetch(&"0".to_string()).await.expect("fetch succeeds");
        assert_eq!(fr.items.len(), 2, "no-timestamp item must be dropped");
        assert_eq!(fr.items[0].content, "央行今日开展逆回购操作。");
        assert_eq!(fr.items[1].content, "美债收益率下行");
        assert_eq!(fr.next_cursor, "1787202061");
    }

    #[tokio::test]
    async fn waf_block_page_is_unparseable() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body("<html>challenge</html>".to_string())),
        );
        let src = source(&server);

        let err = src
            .fetch(&String::new())
            .await
            .expect_err("HTML must error");
        assert!(matches!(err, NewsError::UnparseableBody), "got {err:?}");
    }
}
