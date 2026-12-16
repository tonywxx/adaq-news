//! Concrete news sources.
//!
//! [`fetch`] is the seam every one of them reads through: it owns the transport,
//! the header plumbing, and the whole upstream-status policy. [`flash`] is the
//! deep adapter behind the JSON flash feeds; [`rss`], [`eastmoney`],
//! [`cailianpress`] and [`financialjuice`] keep their own because their cursor or
//! payload shape genuinely differs.

pub mod cailianpress;
pub mod dedup;
pub mod eastmoney;
pub mod fetch;
pub mod financialjuice;
pub mod flash;
pub mod registry;
pub mod rss;
pub mod x_financialjuice;

pub use cailianpress::Cailianpress;
pub use eastmoney::Eastmoney;
pub use financialjuice::FinancialJuice;
pub use flash::{FlashFeed, FlashSpec};
pub use rss::RssSource;
