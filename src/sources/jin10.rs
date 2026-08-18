//! Jin10 (金十数据) source — Chinese financial flash feed.
//!
//! The homepage loads `https://www.jin10.com/flash_newest.js`, a JSONP blob of
//! the form `var newest = [...];`. Each entry carries a Beijing-time `time`,
//! an `id` (timestamp-encoded string), and `data.content` (already includes the
//! `【…】` headline and a `金十数据M月D日讯，` dateline). The cursor is the newest
//! item's unix-second timestamp, so only strictly newer items come through.

use async_trait::async_trait;
use reqwest::Client;

use crate::error::NewsError;
use crate::model::{Cursor, FetchResult, NewsItem};
use crate::scrub::{self, ScrubSpec};
use crate::source::NewsSource;
use crate::sources::dedup::keep_newer;
use crate::sources::http::{CHROME_UA, get_text, shared_client};
use crate::util::{looks_like_json, parse_beijing_time};

pub struct Jin10 {
    client: Client,
    endpoint: String,
}

impl Jin10 {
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

impl Default for Jin10 {
    fn default() -> Self {
        Self::new()
    }
}

const ENDPOINT: &str = "https://www.jin10.com/flash_newest.js";

#[async_trait]
impl NewsSource for Jin10 {
    fn id(&self) -> &'static str {
        "jin10"
    }

    fn display_name(&self) -> &'static str {
        "金十数据"
    }

    async fn fetch(&self, since: &Cursor) -> Result<FetchResult, NewsError> {
        let (_status, _headers, body) = get_text(
            &self.client,
            &self.endpoint,
            "jin10",
            CHROME_UA,
            Some("https://www.jin10.com/"),
            Some("application/json, text/plain, */*"),
        )
        .await?;
        self.parse(since, &body)
    }
}

impl Jin10 {
    /// Parse a Jin10 flash-response into items. Pure, network-free half of
    /// [`Jin10::fetch`]: owns the JSONP unwrap, the JSON guard, and the
    /// item/cursor construction, so it is unit-testable without an HTTP mock.
    fn parse(&self, since: &Cursor, body: &str) -> Result<FetchResult, NewsError> {
        // JSONP wrapper: `var newest = [ ... ];`. Extract the balanced array so
        // trailing characters (e.g. a closing `;`) don't break serde_json.
        let json = extract_jsonp_array(body).ok_or(NewsError::UnparseableBody)?;
        if !looks_like_json(json) {
            return Err(NewsError::UnparseableBody);
        }
        let v: serde_json::Value = serde_json::from_str(json)?;
        let arr = v.as_array().cloned().unwrap_or_default();

        let since_ts = since.parse::<i64>().unwrap_or(0);
        let mut all = Vec::new();
        for node in arr {
            let ts = node["time"].as_str().and_then(parse_beijing_time);
            let ts = match ts {
                Some(t) => t,
                // Unparseable time → cannot dedup; drop it.
                None => continue,
            };
            let raw = match node["data"]["content"].as_str() {
                Some(s) if !s.is_empty() => s,
                _ => continue,
            };
            let content = scrub::apply(&SCRUB, raw);
            all.push(NewsItem {
                id: node["id"].as_str().unwrap_or("").to_string(),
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

/// How to clean Jin10 raw text: strip inline HTML, any `【…】` blocks, and the
/// `金十数据M月D日讯，` dateline.
const SCRUB: ScrubSpec = ScrubSpec {
    html: true,
    brackets: true,
    dateline: Some(("金十数据", "讯，")),
    trailing_full_paren: false,
    trailing_ascii_paren: false,
};

/// Cut `body` down to the outermost balanced `[...]` (ignoring any JSONP
/// wrapper before it and any trailing characters after it).
fn extract_jsonp_array(body: &str) -> Option<&str> {
    let start = body.find('[')?;
    let mut depth = 0usize;
    for (i, c) in body[start..].char_indices() {
        match c {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&body[start..start + i + 1]);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use httptest::{Expectation, Server, matchers::*, responders::*};

    const BODY: &str = r#"var newest = [
        {"id":"20260818080001000001","time":"2026-08-18 08:00:01","data":{"content":"【快讯】金十数据8月18日讯，央行开展逆回购操作。"}},
        {"id":"20260818080102000002","time":"2026-08-18 08:01:02","data":{"content":"金十数据8月18日讯，市场高开。"}},
        {"id":"20260818080203000003","time":"bad-time","data":{"content":"dropped"}}
    ];"#;

    fn source(server: &Server) -> Jin10 {
        Jin10::with_endpoint(server.url_str("/flash_newest.js"))
    }

    #[tokio::test]
    async fn parses_jsonp_and_dedups_by_time() {
        let server = Server::run();
        server.expect(
            Expectation::matching(request::method_path("GET", "/flash_newest.js"))
                .times(1)
                .respond_with(status_code(200).body(BODY.to_string())),
        );
        let src = source(&server);

        let fr = src.fetch(&String::new()).await.expect("fetch succeeds");
        assert_eq!(fr.items.len(), 2, "bad-time item must be dropped");
        // Dateline stripped, brackets stripped.
        assert_eq!(fr.items[0].content, "央行开展逆回购操作。");
        assert_eq!(fr.items[1].content, "市场高开。");
        assert_eq!(fr.items[0].id, "20260818080001000001");
        // Cursor advances to the newest item's unix timestamp.
        let expected = parse_beijing_time("2026-08-18 08:01:02")
            .unwrap()
            .timestamp()
            .to_string();
        assert_eq!(fr.next_cursor, expected);
    }

    #[test]
    fn parse_works_without_network() {
        let src = Jin10::new();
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
