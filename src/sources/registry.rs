//! The source registry — the single source of truth for "which sources exist".
//!
//! Every place that used to hand-maintain the source set now derives from here:
//! the config `RunMode`, the CLI subcommands, the poller wiring, and the
//! English-source flag. Adding a source is one new `SourceSpec` row, not five
//! edits across four files.

use std::time::Duration;

use crate::config::RunMode;
use crate::source::NewsSource;
use crate::sources::{Cailianpress, Eastmoney, FinancialJuice, GoogleNews, YahooFinance};

/// Static description of one news source.
pub struct SourceSpec {
    pub id: &'static str,
    pub display: &'static str,
    pub is_english: bool,
    pub build: fn() -> Box<dyn NewsSource>,
    /// Floor on the poll interval. FinancialJuice sits behind Cloudflare, which
    /// throttles to ~1 req/min, so we never poll it faster than this even when
    /// `--interval` is smaller (the poller also honors `Retry-After`).
    pub min_interval: Duration,
}

fn build_cailianpress() -> Box<dyn NewsSource> {
    Box::new(Cailianpress)
}
fn build_eastmoney() -> Box<dyn NewsSource> {
    Box::new(Eastmoney)
}
fn build_financialjuice() -> Box<dyn NewsSource> {
    Box::new(FinancialJuice)
}
fn build_google() -> Box<dyn NewsSource> {
    Box::new(GoogleNews)
}
fn build_yahoo() -> Box<dyn NewsSource> {
    Box::new(YahooFinance)
}

/// All sources known to the library, in display order.
static SPECS: &[SourceSpec] = &[
    SourceSpec {
        id: "cailianpress",
        display: "财联社",
        is_english: false,
        build: build_cailianpress,
        min_interval: Duration::from_secs(0),
    },
    SourceSpec {
        id: "eastmoney",
        display: "东方财富",
        is_english: false,
        build: build_eastmoney,
        min_interval: Duration::from_secs(0),
    },
    SourceSpec {
        id: "financialjuice",
        display: "FinancialJuice",
        is_english: true,
        build: build_financialjuice,
        min_interval: Duration::from_secs(60),
    },
    SourceSpec {
        id: "google",
        display: "Google News",
        is_english: true,
        build: build_google,
        min_interval: Duration::from_secs(0),
    },
    SourceSpec {
        id: "yahoo",
        display: "Yahoo Finance",
        is_english: true,
        build: build_yahoo,
        min_interval: Duration::from_secs(0),
    },
];

/// Sources registered for a run mode, each paired with its effective interval
/// (the configured interval, raised to the source's floor).
pub fn sources_for_mode(mode: RunMode, interval: Duration) -> Vec<(Box<dyn NewsSource>, Duration)> {
    use RunMode::*;
    let ids: &[&str] = match mode {
        Live | Once => &["eastmoney", "financialjuice", "google"],
        Cls => &["cailianpress"],
        Em => &["eastmoney"],
        Fj => &["financialjuice"],
        Gn => &["google"],
        Yahoo => &["yahoo"],
        En => &["financialjuice", "google"],
    };
    SPECS
        .iter()
        .filter(|s| ids.contains(&s.id))
        .map(|s| ((s.build)(), interval.max(s.min_interval)))
        .collect()
}

/// Whether a source id names an English-language feed (needs translation).
pub fn is_english(id: &str) -> bool {
    SPECS.iter().any(|s| s.id == id && s.is_english)
}
