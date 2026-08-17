//! The [`NewsSource`] trait — the extension point for news providers.

use async_trait::async_trait;
use reqwest::Client;

use crate::error::NewsError;
use crate::model::{Cursor, FetchResult};

/// A concrete news provider.
///
/// Implementors own their endpoint, request shape, parse logic, and cursor
/// semantics. The library drives sources through this trait and never assumes a
/// specific provider, so adding a new source is a single new `impl`.
#[async_trait]
pub trait NewsSource: Send + Sync {
    /// Stable identifier, e.g. `"cailianpress"`.
    fn id(&self) -> &'static str;

    /// Human-readable name for display, e.g. `"财联社"`.
    fn display_name(&self) -> &'static str;

    /// Fetch items strictly newer than `since`, returning them with the cursor to
    /// use on the next call. `since == ""` means "most recent available".
    async fn fetch(&self, client: &Client, since: &Cursor) -> Result<FetchResult, NewsError>;
}
