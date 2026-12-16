//! The [`NewsSource`] trait — the extension point for news providers.

use async_trait::async_trait;

use crate::error::NewsError;
use crate::model::{Cursor, FetchResult};

/// A concrete news provider.
///
/// Implementors own their endpoint, request shape, parse logic, and cursor
/// *encoding*. The library drives sources through this trait and never assumes a
/// specific provider, so adding a source is one new adapter — or, for a feed that
/// is just "a JSON array of timestamped items", one row in
/// [`FlashSpec`](crate::sources::flash::FlashSpec).
///
/// Two things are deliberately *not* the implementor's:
/// - **Transport.** Build it through [`fetch::feed_client`](crate::sources::fetch),
///   which owns the timeouts and header plumbing every source otherwise repeated.
/// - **Upstream policy.** [`fetch::get`](crate::sources::fetch::get) maps status
///   codes and anti-bot bodies into [`NewsError`], so the poller sees one
///   vocabulary no matter which provider answered.
#[async_trait]
pub trait NewsSource: Send + Sync {
    /// Stable identifier, e.g. `"cailianpress"`.
    fn id(&self) -> &'static str;

    /// Human-readable name for display, e.g. `"财联社"`.
    fn display_name(&self) -> &'static str;

    /// Fetch items strictly newer than `since`, returning them with the cursor to
    /// use on the next call. [`Cursor::Latest`] means "no position yet"; honour
    /// it by reading from wherever the provider keeps its newest items, and let
    /// the caller's backfill window decide how far back to announce.
    async fn fetch(&self, since: &Cursor) -> Result<FetchResult, NewsError>;
}
