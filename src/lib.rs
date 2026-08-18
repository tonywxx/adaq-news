//! # adaq-news
//!
//! Async financial news acquisition library for the adaq quant platform.
//!
//! Core domain: a [`NewsSource`] produces [`NewsItem`]s; a [`Poller`] drives
//! sources on intervals and yields only items newer than a per-source [`Cursor`].
//!
//! Platform-specific concerns (TTS, notifications) live in the `adaq-news`
//! binary, not here, so this crate stays portable (it can run on Linux servers
//! in the quant backend).

pub mod calendar;
pub mod error;
pub mod model;
pub mod poller;
pub mod scrub;
pub mod source;
pub mod sources;
pub mod util;

pub use calendar::{CalendarEvent, CalendarSource};
pub use error::NewsError;
pub use model::{Cursor, FetchResult, NewsItem};
pub use poller::Poller;
pub use source::NewsSource;
pub use sources::registry::RunMode;
pub use sources::{
    Cailianpress, Eastmoney, FinancialJuice, Jin10, RssSource, Sina7x24, Tonghuashun,
};
