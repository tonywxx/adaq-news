//! Concrete news sources.

pub mod cailianpress;
pub mod dedup;
pub mod eastmoney;
pub mod financialjuice;
pub mod google_news;
pub mod http;
pub mod rss;
pub mod x_financialjuice;
pub mod yahoofinance;

pub mod registry;

pub use cailianpress::Cailianpress;
pub use eastmoney::Eastmoney;
pub use financialjuice::FinancialJuice;
pub use google_news::GoogleNews;
pub use yahoofinance::YahooFinance;
