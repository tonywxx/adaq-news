//! Wallstreetcn (华尔街见闻) economic-calendar provider.
//!
//! The calendar page is a SPA that loads
//! `https://api-one-wscn.awtmt.com/apiv1/finance/macrodatas?start=<epoch>&end=<epoch>`,
//! returning `{code, message, data: {items: [...]}}`. Each item carries an
//! epoch-seconds `public_date`, a Chinese `country` name, a `title`, an
//! `importance` on 1..=4 (higher = more market-moving), and string
//! `actual`/`forecast`/`previous`/`revised` values (empty when unknown).
//! Unlike Investing.com, this endpoint is reachable over plain HTTP.

use chrono::{DateTime, TimeZone, Utc};
use reqwest::Client;

use crate::calendar::CalendarEvent;
use crate::error::NewsError;
use crate::sources::fetch::{self, ACCEPT_JSON, BodyKind, CHROME_UA, Request};

/// Upstream endpoint for the macro calendar feed.
pub const ENDPOINT: &str = "https://api-one-wscn.awtmt.com/apiv1/finance/macrodatas";
const REFERRER: &str = "https://wallstreetcn.com/calendar";

/// Fetch macro-calendar events with `time` in `[start, end]`.
///
/// `endpoint` is a parameter so tests can point at a local mock server.
pub async fn fetch(
    client: &Client,
    endpoint: &str,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Result<Vec<CalendarEvent>, NewsError> {
    let url = format!(
        "{endpoint}?start={}&end={}",
        start.timestamp(),
        end.timestamp()
    );
    let body = fetch::get(Request {
        client,
        url: &url,
        source_id: "wallstreetcn",
        ua: CHROME_UA,
        referer: Some(REFERRER),
        accept: Some(ACCEPT_JSON),
        kind: BodyKind::Json,
    })
    .await?;
    let v: serde_json::Value = BodyKind::Json.parse_json(&body)?;

    let arr = v["data"]["items"].as_array().cloned().unwrap_or_default();
    let mut events = Vec::new();
    for node in arr {
        let time = match node["public_date"]
            .as_i64()
            .and_then(|ts| Utc.timestamp_opt(ts, 0).single())
        {
            // Unparseable/out-of-range time → cannot display a calendar slot.
            Some(t) => t,
            None => continue,
        };
        let title = match node["title"].as_str() {
            Some(s) if !s.trim().is_empty() => s.trim().to_string(),
            _ => continue,
        };
        events.push(CalendarEvent {
            time,
            country: node["country"].as_str().unwrap_or("").to_string(),
            currency: String::new(),
            importance: node["importance"].as_u64().unwrap_or(0).min(4) as u8,
            title,
            actual: value_string(node.get("actual")),
            forecast: value_string(node.get("forecast")),
            previous: value_string(node.get("previous")),
            source: "wallstreetcn",
        });
    }
    Ok(events)
}

/// Extract a value as `Some(String)` when present and non-empty, else `None`.
fn value_string(v: Option<&serde_json::Value>) -> Option<String> {
    match v.and_then(|v| v.as_str()) {
        Some(s) if !s.is_empty() => Some(s.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use httptest::{Expectation, Server, matchers::*, responders::*};

    const BODY: &str = r#"{"code":0,"message":"","data":{"items":[
        {"id":1,"public_date":1786410605,"country":"澳大利亚","title":"7月NAB商业信心指数","importance":1,"actual":"-6","forecast":"","previous":"-5"},
        {"id":2,"public_date":1787015405,"country":"中国","title":"中国70城房价数据","importance":3,"actual":"","forecast":"-0.4%","previous":"-0.3%"},
        {"id":3,"public_date":"bad-ts","country":"X","title":"bad-ts","importance":1}
    ]}}"#;

    #[tokio::test]
    async fn parses_items_and_maps_fields() {
        let server = Server::run();
        server.expect(
            Expectation::matching(request::method_path("GET", "/apiv1/finance/macrodatas"))
                .times(1)
                .respond_with(status_code(200).body(BODY.to_string())),
        );
        let client = crate::sources::fetch::feed_client();
        let endpoint = server.url_str("/apiv1/finance/macrodatas");
        let start = Utc.timestamp_opt(1786000000, 0).unwrap();
        let end = Utc.timestamp_opt(1788000000, 0).unwrap();

        let events = fetch(&client, &endpoint, start, end).await.expect("fetch");
        assert_eq!(events.len(), 2, "bad-ts item must be dropped");
        // Importance is kept on the source's 1..=4 scale.
        assert_eq!(events[0].importance, 1);
        assert_eq!(events[1].importance, 3);
        // Empty values become None; present values stay strings.
        assert_eq!(events[0].actual.as_deref(), Some("-6"));
        assert_eq!(events[0].forecast, None);
        assert_eq!(events[1].forecast.as_deref(), Some("-0.4%"));
        assert_eq!(events[0].country, "澳大利亚");
        assert_eq!(events[0].source, "wallstreetcn");
    }

    #[tokio::test]
    async fn waf_block_page_is_unparseable() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body("<html>blocked</html>".to_string())),
        );
        let client = crate::sources::fetch::feed_client();
        let endpoint = server.url_str("/apiv1/finance/macrodatas");
        let start = Utc.timestamp_opt(0, 0).unwrap();
        let end = Utc.timestamp_opt(1, 0).unwrap();
        let err = fetch(&client, &endpoint, start, end)
            .await
            .expect_err("HTML must error");
        assert!(matches!(err, NewsError::UnparseableBody), "got {err:?}");
    }

    #[tokio::test]
    async fn a_throttle_is_a_rate_limit_not_a_plain_status() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(429).body("{}".to_string())),
        );
        let client = crate::sources::fetch::feed_client();
        let endpoint = server.url_str("/apiv1/finance/macrodatas");
        let start = Utc.timestamp_opt(0, 0).unwrap();
        let end = Utc.timestamp_opt(1, 0).unwrap();
        let err = fetch(&client, &endpoint, start, end)
            .await
            .expect_err("429 must error");
        // 429 now maps to `RateLimited` here exactly as it does for the news
        // sources: one policy behind one seam, so the calendar can back off too.
        assert!(matches!(err, NewsError::RateLimited(None)), "got {err:?}");
    }
}
