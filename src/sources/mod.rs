//! Concrete news sources.

pub mod cailianpress;
pub mod dedup;
pub mod eastmoney;
pub mod financialjuice;
pub mod http;
pub mod jin10;
pub mod rss;
pub mod sina7x24;
pub mod tonghuashun;
pub mod x_financialjuice;

pub mod registry;

pub use cailianpress::Cailianpress;
pub use eastmoney::Eastmoney;
pub use financialjuice::FinancialJuice;
pub use jin10::Jin10;
pub use rss::RssSource;
pub use sina7x24::Sina7x24;
pub use tonghuashun::Tonghuashun;
