//! The source registry — the single source of truth for "which sources exist".
//!
//! Every place that used to hand-maintain the source set now derives from here:
//! the config `RunMode`, the CLI subcommands, the poller wiring, and the
//! English-source flag. Adding a source is one new `SourceSpec` row, not five
//! edits across four files.

use std::time::Duration;

use crate::source::NewsSource;
use crate::sources::{
    Cailianpress, Eastmoney, FinancialJuice, Jin10, RssSource, Sina7x24, Tonghuashun,
};

/// Which news sources to monitor — mirrors the CLI subcommands.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RunMode {
    /// Monitor all news sources (default)
    #[default]
    Live,
    /// Cailianpress only
    Cls,
    /// Eastmoney only
    Em,
    /// FinancialJuice (English) only
    Fj,
    /// Google News (English) only
    Gn,
    /// Yahoo Finance (English) only
    Yahoo,
    /// Both English sources (FinancialJuice + Google News)
    En,
    /// Jin10 (金十数据) only
    Jin10,
    /// Sina Finance 7x24 (新浪财经 7x24) only
    Sina,
    /// Tonghuashun (同花顺) only
    Tonghuashun,
    /// Fetch once and exit (no loop)
    Once,
}

impl RunMode {
    /// Parse a config string into `RunMode`.
    pub fn parse(s: &str) -> RunMode {
        match s {
            "cls" => RunMode::Cls,
            "em" => RunMode::Em,
            "fj" => RunMode::Fj,
            "gn" => RunMode::Gn,
            "yahoo" => RunMode::Yahoo,
            "en" => RunMode::En,
            "jin10" => RunMode::Jin10,
            "sina" => RunMode::Sina,
            "ths" => RunMode::Tonghuashun,
            "once" => RunMode::Once,
            _ => RunMode::Live,
        }
    }
}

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
    Box::new(Cailianpress::new())
}
fn build_eastmoney() -> Box<dyn NewsSource> {
    Box::new(Eastmoney::new())
}
fn build_financialjuice() -> Box<dyn NewsSource> {
    Box::new(FinancialJuice::new())
}
fn build_google() -> Box<dyn NewsSource> {
    Box::new(RssSource::new(
        "google",
        "Google News",
        "https://news.google.com/rss/search?q=finance+OR+markets+OR+stocks&hl=en-US&gl=US&ceid=US:en",
        "https://news.google.com/",
    ))
}
fn build_yahoo() -> Box<dyn NewsSource> {
    Box::new(RssSource::new(
        "yahoo",
        "Yahoo Finance",
        "https://finance.yahoo.com/news/rssindex",
        "https://finance.yahoo.com/news",
    ))
}
fn build_jin10() -> Box<dyn NewsSource> {
    Box::new(Jin10::new())
}
fn build_sina() -> Box<dyn NewsSource> {
    Box::new(Sina7x24::new())
}
fn build_tonghuashun() -> Box<dyn NewsSource> {
    Box::new(Tonghuashun::new())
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
    SourceSpec {
        id: "jin10",
        display: "金十数据",
        is_english: false,
        build: build_jin10,
        min_interval: Duration::from_secs(0),
    },
    SourceSpec {
        id: "sina",
        display: "新浪7x24",
        is_english: false,
        build: build_sina,
        min_interval: Duration::from_secs(0),
    },
    SourceSpec {
        id: "10jqka",
        display: "同花顺",
        is_english: false,
        build: build_tonghuashun,
        min_interval: Duration::from_secs(0),
    },
];

/// One run-mode preset: the named bundle of sources a user can select, plus
/// whether it appears in the TUI's `n`-key cycle. This is the single source of
/// truth for "which sources back each mode" and "which modes the TUI cycles
/// through" — both [`sources_for_mode`] and [`tui_modes`] read it, so adding or
/// retuning a mode is one row here instead of parallel edits across the CLI
/// `Commands` bridge and the TUI's mode list.
pub struct Preset {
    pub mode: RunMode,
    pub source_ids: &'static [&'static str],
    /// Whether this mode is offered in the TUI's `n`-key cycle. `Once` is
    /// excluded (meaningless in a live TUI) and `Yahoo` is best-effort only.
    pub tui_cycle: bool,
}

/// All run-mode presets, in TUI cycle order. Every `RunMode` variant has exactly
/// one row — see the `covers_all_modes` test — so a missing preset is caught.
pub static PRESETS: &[Preset] = &[
    Preset {
        mode: RunMode::Live,
        source_ids: &[
            "eastmoney",
            "jin10",
            "sina",
            "10jqka",
            "financialjuice",
            "google",
        ],
        tui_cycle: true,
    },
    Preset {
        mode: RunMode::Cls,
        source_ids: &["cailianpress"],
        tui_cycle: true,
    },
    Preset {
        mode: RunMode::Em,
        source_ids: &["eastmoney"],
        tui_cycle: true,
    },
    Preset {
        mode: RunMode::Fj,
        source_ids: &["financialjuice"],
        tui_cycle: true,
    },
    Preset {
        mode: RunMode::Gn,
        source_ids: &["google"],
        tui_cycle: true,
    },
    Preset {
        mode: RunMode::En,
        source_ids: &["financialjuice", "google"],
        tui_cycle: true,
    },
    Preset {
        mode: RunMode::Jin10,
        source_ids: &["jin10"],
        tui_cycle: true,
    },
    Preset {
        mode: RunMode::Sina,
        source_ids: &["sina"],
        tui_cycle: true,
    },
    Preset {
        mode: RunMode::Tonghuashun,
        source_ids: &["10jqka"],
        tui_cycle: true,
    },
    // `Once` reuses the Live source set but is not a live TUI mode.
    Preset {
        mode: RunMode::Once,
        source_ids: &[
            "eastmoney",
            "jin10",
            "sina",
            "10jqka",
            "financialjuice",
            "google",
        ],
        tui_cycle: false,
    },
    Preset {
        mode: RunMode::Yahoo,
        source_ids: &["yahoo"],
        tui_cycle: false,
    },
];

/// Sources registered for a run mode, each paired with its effective interval
/// (the configured interval, raised to the source's floor). The source set
/// comes from the matching [`PRESETS`] row.
pub fn sources_for_mode(mode: RunMode, interval: Duration) -> Vec<(Box<dyn NewsSource>, Duration)> {
    let ids = PRESETS
        .iter()
        .find(|p| p.mode == mode)
        .map(|p| p.source_ids)
        .unwrap_or(&[]);
    SPECS
        .iter()
        .filter(|s| ids.contains(&s.id))
        .map(|s| ((s.build)(), interval.max(s.min_interval)))
        .collect()
}

/// The run modes the TUI cycles through with the `n` key, in [`PRESETS`] order.
pub fn tui_modes() -> Vec<RunMode> {
    PRESETS
        .iter()
        .filter(|p| p.tui_cycle)
        .map(|p| p.mode)
        .collect()
}

/// Whether a source id names an English-language feed (needs translation).
pub fn is_english(id: &str) -> bool {
    SPECS.iter().any(|s| s.id == id && s.is_english)
}

/// Every registered source spec, in display order (the list the TUI picker
/// renders for multi-select).
pub fn all_source_specs() -> &'static [SourceSpec] {
    SPECS
}

/// The source ids backing a `RunMode` preset (used to map a preset the `n` key
/// cycles through onto the `news_sources` set the TUI actually keeps).
pub fn ids_for_mode(mode: RunMode) -> Vec<&'static str> {
    sources_for_mode(mode, Duration::ZERO)
        .into_iter()
        .map(|(s, _)| s.id())
        .collect()
}

/// Build the poller sources for an explicit, possibly multi-select, set of
/// source ids.
pub fn sources_for_ids(ids: &[&str], interval: Duration) -> Vec<(Box<dyn NewsSource>, Duration)> {
    SPECS
        .iter()
        .filter(|s| ids.contains(&s.id))
        .map(|s| ((s.build)(), interval.max(s.min_interval)))
        .collect()
}

/// Human-readable display name for a source id (falls back to the id itself).
pub fn source_display(id: &str) -> String {
    SPECS
        .iter()
        .find(|s| s.id == id)
        .map(|s| s.display.to_string())
        .unwrap_or_else(|| id.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_mode_parse_all_values() {
        assert_eq!(RunMode::parse("live"), RunMode::Live);
        assert_eq!(RunMode::parse("once"), RunMode::Once);
        assert_eq!(RunMode::parse("cls"), RunMode::Cls);
        assert_eq!(RunMode::parse("em"), RunMode::Em);
        assert_eq!(RunMode::parse("fj"), RunMode::Fj);
        assert_eq!(RunMode::parse("gn"), RunMode::Gn);
        assert_eq!(RunMode::parse("yahoo"), RunMode::Yahoo);
        assert_eq!(RunMode::parse("en"), RunMode::En);
        // Unknown strings fall back to Live.
        assert_eq!(RunMode::parse("bogus"), RunMode::Live);
    }

    fn ids_for(mode: RunMode) -> Vec<&'static str> {
        sources_for_mode(mode, Duration::from_secs(15))
            .into_iter()
            .map(|(s, _)| s.id())
            .collect()
    }

    #[test]
    fn sources_for_mode_selects_expected_ids() {
        // Order follows the SPECS display order (as the registry emits them).
        assert_eq!(
            ids_for(RunMode::Live),
            vec![
                "eastmoney",
                "financialjuice",
                "google",
                "jin10",
                "sina",
                "10jqka"
            ]
        );
        assert_eq!(ids_for(RunMode::Em), vec!["eastmoney"]);
        assert_eq!(ids_for(RunMode::Fj), vec!["financialjuice"]);
        assert_eq!(ids_for(RunMode::En), vec!["financialjuice", "google"]);
        assert_eq!(ids_for(RunMode::Jin10), vec!["jin10"]);
        assert_eq!(ids_for(RunMode::Sina), vec!["sina"]);
        assert_eq!(ids_for(RunMode::Tonghuashun), vec!["10jqka"]);
        assert_eq!(
            ids_for(RunMode::Once),
            vec![
                "eastmoney",
                "financialjuice",
                "google",
                "jin10",
                "sina",
                "10jqka"
            ]
        );
    }

    #[test]
    fn interval_raised_to_source_floor() {
        // FinancialJuice's floor is 60s; a 15s configured interval must be raised.
        let fj_interval = sources_for_mode(RunMode::Fj, Duration::from_secs(15))
            .into_iter()
            .map(|(_, i)| i)
            .next()
            .unwrap();
        assert_eq!(fj_interval, Duration::from_secs(60));
        // Eastmoney has no floor, so the configured interval passes through.
        let em_interval = sources_for_mode(RunMode::Em, Duration::from_secs(15))
            .into_iter()
            .map(|(_, i)| i)
            .next()
            .unwrap();
        assert_eq!(em_interval, Duration::from_secs(15));
    }

    #[test]
    fn is_english_marks_english_sources() {
        assert!(is_english("financialjuice"));
        assert!(is_english("google"));
        assert!(is_english("yahoo"));
        assert!(!is_english("eastmoney"));
        assert!(!is_english("cailianpress"));
        assert!(!is_english("jin10"));
        assert!(!is_english("sina"));
        assert!(!is_english("10jqka"));
        assert!(!is_english("nonexistent"));
    }

    #[test]
    fn presets_cover_every_run_mode_exactly_once() {
        // Every RunMode variant must have exactly one preset row, so a missing
        // or duplicated mode is caught instead of silently yielding no sources.
        let all = [
            RunMode::Live,
            RunMode::Cls,
            RunMode::Em,
            RunMode::Fj,
            RunMode::Gn,
            RunMode::Yahoo,
            RunMode::En,
            RunMode::Jin10,
            RunMode::Sina,
            RunMode::Tonghuashun,
            RunMode::Once,
        ];
        for m in all {
            let count = PRESETS.iter().filter(|p| p.mode == m).count();
            assert_eq!(count, 1, "mode {m:?} should have exactly one preset");
        }
        assert_eq!(
            PRESETS.len(),
            all.len(),
            "preset count drifted from mode count"
        );
    }

    #[test]
    fn tui_modes_excludes_once_and_yahoo() {
        let modes = tui_modes();
        assert!(modes.contains(&RunMode::Live));
        assert!(modes.contains(&RunMode::Tonghuashun));
        assert!(
            !modes.contains(&RunMode::Once),
            "Once is not a live TUI mode"
        );
        assert!(
            !modes.contains(&RunMode::Yahoo),
            "Yahoo is best-effort only"
        );
        assert_eq!(modes.len(), 9);
    }
}
