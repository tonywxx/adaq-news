//! Google News (English) source — finance RSS search.
//!
//! Endpoint returns RSS 2.0 for a finance/markets query; each item has a
//! `pubDate` and a `description` (headline + outlet). Cursor semantics match the
//! other RSS sources: newest `pubDate` in unix seconds. Used as the reliable
//! English backup (CNBC stalls on native-tls, Yahoo is Cloudflare-gated).

use async_trait::async_trait;
use reqwest::Client;

use crate::error::NewsError;
use crate::model::Cursor;
use crate::source::NewsSource;
use crate::sources::rss;

pub struct GoogleNews;

const ENDPOINT: &str =
    "https://news.google.com/rss/search?q=finance+OR+markets+OR+stocks&hl=en-US&gl=US&ceid=US:en";

#[async_trait]
impl NewsSource for GoogleNews {
    fn id(&self) -> &'static str {
        "google"
    }

    fn display_name(&self) -> &'static str {
        "Google News"
    }

    async fn fetch(
        &self,
        client: &Client,
        since: &Cursor,
    ) -> Result<crate::model::FetchResult, NewsError> {
        rss::fetch_rss(
            client,
            ENDPOINT,
            "https://news.google.com/",
            self.id(),
            since,
        )
        .await
    }
}
