//! Yahoo Finance (English) source — RSS feed.
//!
//! Endpoint returns RSS 2.0 with recent market/stock news, mixing RFC-2822 and
//! ISO-8601 `pubDate` forms (both accepted by the shared parser). Cursor
//! semantics match `FinancialJuice`: newest `pubDate` in unix seconds.
//!
//! Note: Yahoo fronts this feed with Cloudflare, which serves `reqwest` a
//! challenge page (parsed as 0 items, skipped) in some environments. Kept as a
//! best-effort source; prefer `Cnbc` where a reliable feed is needed.

use async_trait::async_trait;
use reqwest::Client;

use crate::error::NewsError;
use crate::model::Cursor;
use crate::source::NewsSource;
use crate::sources::rss;

pub struct YahooFinance;

const ENDPOINT: &str = "https://finance.yahoo.com/news/rssindex";

#[async_trait]
impl NewsSource for YahooFinance {
    fn id(&self) -> &'static str {
        "yahoo"
    }

    fn display_name(&self) -> &'static str {
        "Yahoo Finance"
    }

    async fn fetch(
        &self,
        client: &Client,
        since: &Cursor,
    ) -> Result<crate::model::FetchResult, NewsError> {
        rss::fetch_rss(
            client,
            ENDPOINT,
            "https://finance.yahoo.com/news",
            self.id(),
            since,
        )
        .await
    }
}
