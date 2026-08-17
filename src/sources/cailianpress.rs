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
use crate::scrub;
use crate::source::NewsSource;
use crate::sources::dedup::keep_newer;
use crate::sources::http::{CHROME_UA, get_text};
use crate::util::looks_like_json;

pub struct Cailianpress;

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

    async fn fetch(&self, client: &Client, since: &Cursor) -> Result<FetchResult, NewsError> {
        // Empty cursor → "most recent available" → use now as the lower bound so we
        // only ever see items strictly newer than startup.
        let sent = if since.is_empty() {
            Utc::now().timestamp()
        } else {
            since
                .parse::<i64>()
                .unwrap_or_else(|_| Utc::now().timestamp())
        };
        let url = format!("{ENDPOINT}lastTime={sent}");

        // Cailianpress wants a browser UA plus referer/accept json so it answers
        // with JSON rather than a WAF page.
        let (_status, _headers, body) = get_text(
            client,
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
                let content = scrub_cls(raw);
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

/// Apply Cailianpress-specific cleanup: drop the `财联社M月D日电，` dateline and any
/// `【…】` blocks.
fn scrub_cls(raw: &str) -> String {
    let s = scrub::strip_dateline(raw, "财联社", "日电，");
    scrub::strip_brackets(&s)
}
