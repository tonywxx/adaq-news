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
use crate::scrub;
use crate::source::NewsSource;
use crate::sources::http::get_text;
use crate::util::looks_like_json;

pub struct Eastmoney;

const ENDPOINT: &str = "http://newsapi.eastmoney.com/kuaixun/v1/getlist_102_ajaxResult_50_1_";

#[async_trait]
impl NewsSource for Eastmoney {
    fn id(&self) -> &'static str {
        "eastmoney"
    }

    fn display_name(&self) -> &'static str {
        "东方财富"
    }

    async fn fetch(&self, client: &Client, since: &Cursor) -> Result<FetchResult, NewsError> {
        let url = format!("{ENDPOINT}{}.html", since);

        // Eastmoney expects our fixed UA; we don't check the status — a non-200
        // just yields an unparseable body that the guard below rejects.
        let (_status, _headers, body) =
            get_text(client, &url, "eastmoney", "adaq-news/0.1", None, None).await?;

        // Response is prefixed with `var ajaxResult=`; strip it before parsing.
        let json = body.strip_prefix("var ajaxResult=").unwrap_or(&body);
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
            let (_attribution, content) = scrub_em(digest);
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

fn scrub_em(raw: &str) -> (Option<String>, String) {
    let s = scrub::strip_dateline(raw, "东方财富网", "日讯，");
    let s = scrub::strip_brackets(&s);
    scrub::extract_trailing_paren(&s)
}

fn parse_showtime(s: &str) -> Option<DateTime<Utc>> {
    let naive = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok()?;
    Some(Utc.from_utc_datetime(&naive))
}
