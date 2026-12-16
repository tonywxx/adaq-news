//! Investing.com economic-calendar provider.
//!
//! The calendar page loads `endpoints.investing.com/pd-instruments/v1/calendars/
//! economic/events/occurrences` (GET, JSON), returning `events[]` (metadata)
//! plus `occurrences[]` (the dated releases), joined on `event_id`. Occurrences
//! carry the actual/forecast/previous values and a `reference_period`; upcoming
//! events have `actual: null` and only a `forecast`.
//!
//! The host sits behind Cloudflare and answers a plain HTTP client with a 403,
//! so this provider is best-effort: the CLI falls back to Wallstreetcn when it
//! fails.

use chrono::{DateTime, SecondsFormat, Utc};
use reqwest::Client;

use crate::calendar::CalendarEvent;
use crate::error::NewsError;
use crate::sources::fetch::{self, ACCEPT_JSON, BodyKind, CHROME_UA, Request};

/// Upstream endpoint for economic-calendar events/occurrences.
pub const ENDPOINT: &str =
    "https://endpoints.investing.com/pd-instruments/v1/calendars/economic/events/occurrences";
const REFERRER: &str = "https://www.investing.com/economic-calendar/";
const LIMIT: u32 = 1000;

/// Fetch economic-calendar events with `time` in `[start, end]`.
///
/// `endpoint` is a parameter so tests can point at a local mock server.
pub async fn fetch(
    client: &Client,
    endpoint: &str,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Result<Vec<CalendarEvent>, NewsError> {
    let iso = |t: DateTime<Utc>| t.to_rfc3339_opts(SecondsFormat::Millis, true);
    let mut base = reqwest::Url::parse(endpoint)
        .map_err(|e| NewsError::Http("investing".into(), e.to_string()))?;
    base.query_pairs_mut()
        .append_pair("domain_id", "1")
        .append_pair("limit", &LIMIT.to_string())
        .append_pair("start_date", &iso(start))
        .append_pair("end_date", &iso(end));
    let mut events = Vec::new();
    let mut cursors = std::collections::HashSet::new();
    let mut seen = std::collections::HashSet::new();
    let mut url = base.clone();
    loop {
        // Status and anti-bot policy live in `fetch::get`; a 403 from Cloudflare
        // arrives here as `UpstreamStatus`/`UnparseableBody`, which is what triggers
        // the Wallstreetcn fallback.
        let body = fetch::get(Request {
            client,
            url: url.as_str(),
            source_id: "investing",
            ua: CHROME_UA,
            referer: Some(REFERRER),
            accept: Some(ACCEPT_JSON),
            kind: BodyKind::Json,
        })
        .await?;
        let v: serde_json::Value = BodyKind::Json.parse_json(&body)?;

        if !v["events"].is_array() || !v["occurrences"].is_array() {
            return Err(NewsError::UnparseableBody);
        }
        append_page(&v, &mut events, &mut seen);
        let cursor = match &v["next_page_cursor"] {
            serde_json::Value::Null => break,
            serde_json::Value::String(s) if s.is_empty() => break,
            serde_json::Value::String(s) if cursors.insert(s.clone()) => s,
            _ => return Err(NewsError::UnparseableBody),
        };
        url = base.clone();
        url.query_pairs_mut().append_pair("cursor", cursor);
    }
    Ok(events)
}

fn append_page(
    v: &serde_json::Value,
    events: &mut Vec<CalendarEvent>,
    seen: &mut std::collections::HashSet<i64>,
) {
    let mut meta: std::collections::HashMap<i64, &serde_json::Value> = Default::default();
    for ev in v["events"].as_array().into_iter().flatten() {
        if let Some(id) = ev["event_id"].as_i64() {
            meta.insert(id, ev);
        }
    }

    for occ in v["occurrences"].as_array().into_iter().flatten() {
        let time = match occ["occurrence_time"].as_str().and_then(|s| {
            DateTime::parse_from_rfc3339(s)
                .ok()
                .map(|d| d.with_timezone(&Utc))
        }) {
            Some(t) => t,
            // Unparseable time → cannot display a calendar slot; drop it.
            None => continue,
        };
        let event_id = match occ["event_id"].as_i64().and_then(|id| meta.get(&id)) {
            Some(ev) => ev,
            // Occurrence without a metadata row → nothing to title; drop it.
            None => continue,
        };
        let long_name = match event_id["long_name"].as_str() {
            Some(s) if !s.is_empty() => s,
            _ => continue,
        };
        let title = match occ["reference_period"].as_str() {
            Some(p) if !p.is_empty() => format!("{long_name} ({p})"),
            _ => long_name.to_string(),
        };
        let importance = match event_id["importance"].as_str() {
            Some("low") => 1,
            Some("medium") => 2,
            Some("high") => 3,
            _ => 0,
        };
        if let Some(id) = occ["occurrence_id"].as_i64()
            && !seen.insert(id)
        {
            continue;
        }
        events.push(CalendarEvent {
            time,
            country: String::new(),
            currency: event_id["currency"].as_str().unwrap_or("").to_string(),
            importance,
            title,
            actual: json_value_string(occ.get("actual")),
            forecast: json_value_string(occ.get("forecast")),
            previous: json_value_string(occ.get("previous")),
            source: "investing",
        });
    }
}

/// Extract a JSON value as `Some(String)` when present and meaningful.
/// Investing.com encodes numbers (`50.6`) or strings for the indicator values;
/// `null`/absent → `None`.
fn json_value_string(v: Option<&serde_json::Value>) -> Option<String> {
    match v {
        Some(serde_json::Value::Null) | None => None,
        Some(serde_json::Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(serde_json::Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                Some(i.to_string())
            } else {
                n.as_f64().map(|f| f.to_string())
            }
        }
        Some(serde_json::Value::Bool(b)) => Some(b.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use httptest::{Expectation, Server, matchers::*, responders::*};

    const BODY: &str = r#"{
        "events":[
            {"event_id":910,"long_name":"U.K. Average Earnings Index +Bonus","importance":"medium","currency":"GBP","country_id":4},
            {"event_id":7,"long_name":"National Australia Bank Business Confidence","importance":"low","currency":"AUD","country_id":25},
            {"event_id":99,"long_name":"Fed Interest Rate Decision","importance":"high","currency":"USD","country_id":5}
        ],
        "occurrences":[
            {"occurrence_id":1,"event_id":910,"occurrence_time":"2026-08-16T22:30:00Z","actual":50.6,"forecast":50.8,"previous":50.9,"reference_period":"Jul","precision":1},
            {"occurrence_id":2,"event_id":7,"occurrence_time":"2026-08-11T01:30:00Z","actual":-6,"previous":-5,"reference_period":"Jul"},
            {"occurrence_id":3,"event_id":99,"occurrence_time":"bad-time","actual":null},
            {"occurrence_id":4,"event_id":1234,"occurrence_time":"2026-08-12T00:00:00Z","actual":1}
        ],
        "next_page_cursor":null
    }"#;

    #[tokio::test]
    async fn joins_events_with_occurrences() {
        let server = Server::run();
        server.expect(
            Expectation::matching(request::method_path("GET", "/calendar"))
                .times(1)
                .respond_with(status_code(200).body(BODY.to_string())),
        );
        let client = crate::sources::fetch::feed_client();
        let endpoint = server.url_str("/calendar");
        let start = Utc.with_ymd_and_hms(2026, 8, 10, 0, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 8, 17, 0, 0, 0).unwrap();

        let events = fetch(&client, &endpoint, start, end).await.expect("fetch");
        // bad-time occurrence and orphan occurrence (no matching event) dropped.
        assert_eq!(events.len(), 2);
        let uk = &events[0];
        assert_eq!(
            uk.title, "U.K. Average Earnings Index +Bonus (Jul)",
            "reference period is folded into the title"
        );
        assert_eq!(uk.importance, 2, "medium → 2");
        assert_eq!(uk.currency, "GBP");
        assert_eq!(uk.actual.as_deref(), Some("50.6"));
        assert_eq!(uk.forecast.as_deref(), Some("50.8"));
        assert_eq!(uk.previous.as_deref(), Some("50.9"));
        assert_eq!(uk.country, "", "no country name in the payload");
        let au = &events[1];
        assert_eq!(au.importance, 1, "low → 1");
        assert_eq!(au.actual.as_deref(), Some("-6"));
        assert_eq!(au.forecast, None, "absent forecast stays None");
        assert_eq!(au.previous.as_deref(), Some("-5"));
    }

    #[tokio::test]
    async fn cursor_pages_keep_simultaneous_releases_and_remove_overlap() {
        let server = Server::run();
        let first = BODY.replace("cursor\":null", "cursor\":\"a+/=\"");
        let second = BODY.replace("\"occurrence_id\":1", "\"occurrence_id\":5");
        server.expect(
            Expectation::matching(request::query(matches(r"end_date=[^&]+$")))
                .times(1)
                .respond_with(status_code(200).body(first)),
        );
        server.expect(
            Expectation::matching(request::query(matches("cursor=a%2B%2F%3D$")))
                .times(1)
                .respond_with(status_code(200).body(second)),
        );
        let now = Utc::now();
        let rows = fetch(
            &fetch::feed_client(),
            &server.url_str("/calendar"),
            now,
            now,
        )
        .await
        .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].time, rows[2].time);
    }

    #[tokio::test]
    async fn repeated_cursor_returns_error_instead_of_partial_data() {
        let server = Server::run();
        server.expect(Expectation::matching(any()).times(2).respond_with(
            status_code(200).body(BODY.replace("cursor\":null", "cursor\":\"loop\"")),
        ));
        let now = Utc::now();
        assert!(matches!(
            fetch(
                &fetch::feed_client(),
                &server.url_str("/calendar"),
                now,
                now
            )
            .await,
            Err(NewsError::UnparseableBody)
        ));
    }

    #[tokio::test]
    async fn waf_block_page_is_unparseable() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(200).body("403".to_string())),
        );
        let client = crate::sources::fetch::feed_client();
        let endpoint = server.url_str("/calendar");
        let start = Utc.with_ymd_and_hms(2026, 8, 10, 0, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 8, 17, 0, 0, 0).unwrap();
        let err = fetch(&client, &endpoint, start, end)
            .await
            .expect_err("non-JSON must error");
        assert!(matches!(err, NewsError::UnparseableBody), "got {err:?}");
    }

    #[tokio::test]
    async fn cloudflare_403_is_a_transient_block_not_a_status() {
        let server = Server::run();
        server.expect(
            Expectation::matching(any())
                .times(1)
                .respond_with(status_code(403).body("403".to_string())),
        );
        let client = crate::sources::fetch::feed_client();
        let endpoint = server.url_str("/calendar");
        let start = Utc.with_ymd_and_hms(2026, 8, 10, 0, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 8, 17, 0, 0, 0).unwrap();
        let err = fetch(&client, &endpoint, start, end)
            .await
            .expect_err("403 must error");
        // A 403 whose body is a Cloudflare page, not the JSON we asked for, is
        // reported as the transient it is — which is also what trips the
        // Wallstreetcn fallback.
        assert!(matches!(err, NewsError::UnparseableBody), "got {err:?}");
    }
}
