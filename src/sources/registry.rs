//! The source registry — one data table describing every news source the library
//! knows, plus the presets that bundle them into a run mode.
//!
//! A row here is the *whole* declaration of a source: its identity, how it is
//! labelled in the TUI, whether it needs translating, how often it may be polled,
//! and which adapter reads it. Adding a feed is one spec plus one row, where it
//! used to be a module of boilerplate, a `build_*` wrapper, a `SPECS` row, a
//! `PRESETS` edit, and two lookup tables in the TUI's renderer.

use std::time::Duration;

use crate::source::NewsSource;
use crate::sources::cailianpress::Cailianpress;
use crate::sources::eastmoney::Eastmoney;
use crate::sources::financialjuice::FinancialJuice;
use crate::sources::flash::{self, FlashSpec};
use crate::sources::rss::RssSource;

/// The colour that identifies a source in the news list and status bar. Declared
/// in frontend-neutral terms so the library stays free of terminal types; the TUI
/// maps each name onto its own palette.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FeedColor {
    Cyan,
    Magenta,
    Blue,
    Green,
    Yellow,
    Red,
    LightRed,
    LightCyan,
    White,
}

/// Which adapter reads this source, and with what parameters.
pub enum Feed {
    /// A JSON array of timestamped items; the recipe lives in the spec.
    Flash(&'static FlashSpec),
    /// A plain RSS feed at `endpoint`.
    Rss {
        endpoint: &'static str,
        referer: &'static str,
    },
    /// Paginated by a `MaxID` path segment rather than a timestamp.
    Eastmoney,
    /// Takes its cursor in the request, not just the response.
    Cailianpress,
    /// RSS with an X guest-page adapter behind it when Cloudflare throttles.
    FinancialJuice,
}

/// Which news sources to monitor — mirrors the CLI subcommands.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RunMode {
    /// Monitor the recommended bilingual feeds (default)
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
    /// Every mode, exactly once. The coverage tests and the TUI's `n`-key cycle
    /// derive from this instead of repeating the variant list.
    pub const ALL: [RunMode; 11] = [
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

    /// Parse a config string into a `RunMode`, defaulting to `Live`.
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
    /// Three-letter label the TUI shows beside an item.
    pub abbr: &'static str,
    pub color: FeedColor,
    /// Whether the feed is English-language, i.e. worth translating.
    pub is_english: bool,
    /// Floor on the poll interval. FinancialJuice sits behind Cloudflare, which
    /// throttles to ~1 req/min, so we never poll it faster than this even when
    /// `--interval` is smaller (the poller also honours `Retry-After`).
    pub min_interval: Duration,
    pub feed: Feed,
}

impl SourceSpec {
    fn build(&self) -> Box<dyn NewsSource> {
        match self.feed {
            Feed::Flash(spec) => Box::new(flash::FlashFeed::new(self.id, self.display, spec)),
            Feed::Rss { endpoint, referer } => {
                Box::new(RssSource::new(self.id, self.display, endpoint, referer))
            }
            Feed::Eastmoney => Box::new(Eastmoney::new()),
            Feed::Cailianpress => Box::new(Cailianpress::new()),
            Feed::FinancialJuice => Box::new(FinancialJuice::new()),
        }
    }
}

/// All sources known to the library, in display order.
static SPECS: &[SourceSpec] = &[
    SourceSpec {
        id: "cailianpress",
        display: "财联社",
        abbr: "CLS",
        color: FeedColor::LightCyan,
        is_english: false,
        min_interval: Duration::from_secs(0),
        feed: Feed::Cailianpress,
    },
    SourceSpec {
        id: "eastmoney",
        display: "东方财富",
        abbr: "EMD",
        color: FeedColor::Cyan,
        is_english: false,
        min_interval: Duration::from_secs(0),
        feed: Feed::Eastmoney,
    },
    SourceSpec {
        id: "financialjuice",
        display: "FinancialJuice",
        abbr: "FJU",
        color: FeedColor::Yellow,
        is_english: true,
        min_interval: Duration::from_secs(60),
        feed: Feed::FinancialJuice,
    },
    SourceSpec {
        id: "google",
        display: "Google News",
        abbr: "GOO",
        color: FeedColor::Red,
        is_english: true,
        min_interval: Duration::from_secs(0),
        feed: Feed::Rss {
            endpoint: "https://news.google.com/rss/search?q=finance+OR+markets+OR+stocks&hl=en-US&gl=US&ceid=US:en",
            referer: "https://news.google.com/",
        },
    },
    SourceSpec {
        id: "yahoo",
        display: "Yahoo Finance",
        abbr: "YAH",
        color: FeedColor::LightRed,
        is_english: true,
        min_interval: Duration::from_secs(0),
        feed: Feed::Rss {
            endpoint: "https://finance.yahoo.com/news/rssindex",
            referer: "https://finance.yahoo.com/news",
        },
    },
    SourceSpec {
        id: "jin10",
        display: "金十数据",
        abbr: "J10",
        color: FeedColor::Magenta,
        is_english: false,
        min_interval: Duration::from_secs(0),
        feed: Feed::Flash(&flash::JIN10),
    },
    SourceSpec {
        id: "sina",
        display: "新浪7x24",
        abbr: "SIN",
        color: FeedColor::Blue,
        is_english: false,
        min_interval: Duration::from_secs(0),
        feed: Feed::Flash(&flash::SINA),
    },
    SourceSpec {
        id: "10jqka",
        display: "同花顺",
        abbr: "THS",
        color: FeedColor::Green,
        is_english: false,
        min_interval: Duration::from_secs(0),
        feed: Feed::Flash(&flash::TONGHUASHUN),
    },
];

/// Linked Chinese coverage, English macro headlines and Chinese flash updates.
/// Live, Once and the TUI recommendation share this exact selection.
const LIVE_SOURCES: &[&str] = &["eastmoney", "financialjuice", "sina"];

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
    /// excluded (meaningless in a live TUI). CLS and Yahoo are opt-in only.
    pub tui_cycle: bool,
}

/// All run-mode presets, in TUI cycle order. Every `RunMode` variant has exactly
/// one row — see `presets_cover_every_run_mode_exactly_once`, which also checks
/// the row count so a new variant cannot slip in unpaired.
pub static PRESETS: &[Preset] = &[
    Preset {
        mode: RunMode::Live,
        source_ids: LIVE_SOURCES,
        tui_cycle: true,
    },
    Preset {
        mode: RunMode::Cls,
        source_ids: &["cailianpress"],
        tui_cycle: false,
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
        source_ids: LIVE_SOURCES,
        tui_cycle: false,
    },
    Preset {
        mode: RunMode::Yahoo,
        source_ids: &["yahoo"],
        tui_cycle: false,
    },
];

/// Sources registered for a run mode, each paired with its effective interval
/// (the configured interval, raised to the source's floor). The source set comes
/// from the matching [`PRESETS`] row.
pub fn sources_for_mode(mode: RunMode, interval: Duration) -> Vec<(Box<dyn NewsSource>, Duration)> {
    sources_for_ids(ids_for_mode(mode), interval)
}

/// The source ids backing a `RunMode` preset, in registry order. This is a lookup
/// against [`PRESETS`], not a build: reading a mode's ids used to construct every
/// one of its adapters just to ask them for their own id.
pub fn ids_for_mode(mode: RunMode) -> &'static [&'static str] {
    PRESETS
        .iter()
        .find(|p| p.mode == mode)
        .map(|p| p.source_ids)
        .unwrap_or(&[])
}

/// The run modes the TUI cycles through with the `n` key, in [`PRESETS`] order.
pub fn tui_modes() -> Vec<RunMode> {
    PRESETS
        .iter()
        .filter(|p| p.tui_cycle)
        .map(|p| p.mode)
        .collect()
}

/// Every registered source spec, in display order (the list the TUI picker
/// renders for multi-select).
pub fn all_source_specs() -> &'static [SourceSpec] {
    SPECS
}

fn spec(id: &str) -> Option<&'static SourceSpec> {
    SPECS.iter().find(|s| s.id == id)
}

/// Whether a source id names an English-language feed (needs translation).
pub fn is_english(id: &str) -> bool {
    spec(id).is_some_and(|s| s.is_english)
}

/// Display name for a source id (falls back to the id itself).
pub fn source_display(id: &str) -> String {
    spec(id)
        .map(|s| s.display.to_string())
        .unwrap_or_else(|| id.to_string())
}

/// The label and colour the TUI renders beside an item from `id`. An unknown id
/// degrades to `???` rather than panicking, so a stale item cannot take the
/// terminal down.
pub fn source_tag(id: &str) -> (&'static str, FeedColor) {
    match spec(id) {
        Some(s) => (s.abbr, s.color),
        None => ("???", FeedColor::White),
    }
}

/// Build the poller sources for an explicit, possibly multi-select, set of
/// source ids.
pub fn sources_for_ids(ids: &[&str], interval: Duration) -> Vec<(Box<dyn NewsSource>, Duration)> {
    SPECS
        .iter()
        .filter(|s| ids.contains(&s.id))
        .map(|s| (s.build(), interval.max(s.min_interval)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each mode's CLI/config string, exactly one per variant.
    const MODE_STRINGS: [(&str, RunMode); 11] = [
        ("live", RunMode::Live),
        ("cls", RunMode::Cls),
        ("em", RunMode::Em),
        ("fj", RunMode::Fj),
        ("gn", RunMode::Gn),
        ("yahoo", RunMode::Yahoo),
        ("en", RunMode::En),
        ("jin10", RunMode::Jin10),
        ("sina", RunMode::Sina),
        ("ths", RunMode::Tonghuashun),
        ("once", RunMode::Once),
    ];

    #[test]
    fn run_mode_parse_reaches_every_variant() {
        for (string, mode) in MODE_STRINGS {
            assert_eq!(RunMode::parse(string), mode, "{string}");
        }
        // Unknown strings fall back to Live.
        assert_eq!(RunMode::parse("bogus"), RunMode::Live);
    }

    #[test]
    fn every_mode_has_exactly_one_string() {
        assert_eq!(MODE_STRINGS.len(), RunMode::ALL.len());
        for mode in RunMode::ALL {
            let named = MODE_STRINGS.iter().filter(|(_, m)| *m == mode).count();
            assert_eq!(named, 1, "{mode:?} has {named} CLI strings");
        }
    }

    fn built_ids(mode: RunMode) -> Vec<&'static str> {
        sources_for_mode(mode, Duration::from_secs(15))
            .into_iter()
            .map(|(s, _)| s.id())
            .collect()
    }

    #[test]
    fn sources_for_mode_selects_expected_ids() {
        // Order follows the SPECS display order (as the registry emits them).
        assert_eq!(
            built_ids(RunMode::Live),
            vec!["eastmoney", "financialjuice", "sina"]
        );
        assert_eq!(built_ids(RunMode::Em), vec!["eastmoney"]);
        assert_eq!(built_ids(RunMode::Fj), vec!["financialjuice"]);
        assert_eq!(built_ids(RunMode::En), vec!["financialjuice", "google"]);
        assert_eq!(built_ids(RunMode::Cls), vec!["cailianpress"]);
        assert_eq!(built_ids(RunMode::Jin10), vec!["jin10"]);
        assert_eq!(built_ids(RunMode::Sina), vec!["sina"]);
        assert_eq!(built_ids(RunMode::Tonghuashun), vec!["10jqka"]);
        assert_eq!(built_ids(RunMode::Once), built_ids(RunMode::Live));
    }

    #[test]
    fn a_preset_lists_the_same_sources_it_builds() {
        // The ids the TUI shows and the adapters the poller gets must name the
        // same set; order differs by design (a preset lists its own order, the
        // registry emits display order).
        for mode in RunMode::ALL {
            let mut built = built_ids(mode);
            built.sort_unstable();
            let mut listed: Vec<&str> = ids_for_mode(mode).to_vec();
            listed.sort_unstable();
            assert_eq!(
                listed, built,
                "{mode:?}: preset ids drifted from built sources"
            );
        }
    }

    #[test]
    fn every_preset_id_names_a_registered_source() {
        for preset in PRESETS {
            for id in preset.source_ids {
                assert!(
                    spec(id).is_some(),
                    "{:?} preset names unregistered source {id:?}",
                    preset.mode
                );
            }
        }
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
    fn source_tag_covers_the_registry_and_degrades_for_unknowns() {
        for s in all_source_specs() {
            let (abbr, color) = source_tag(s.id);
            assert_eq!(abbr, s.abbr, "{}", s.id);
            assert_eq!(abbr.chars().count(), 3, "{}", s.id);
            // `White` is the unknown-id colour, so no registered source wears it.
            assert_ne!(color, FeedColor::White, "{}", s.id);
        }
        assert_eq!(source_tag("bogus"), ("???", FeedColor::White));
        assert_eq!(source_display("bogus"), "bogus");
        assert_eq!(source_display("sina"), "新浪7x24");
    }

    #[test]
    fn presets_cover_every_run_mode_exactly_once() {
        // Every RunMode variant must have exactly one preset row, so a missing or
        // duplicated mode is caught instead of silently yielding no sources.
        for m in RunMode::ALL {
            let count = PRESETS.iter().filter(|p| p.mode == m).count();
            assert_eq!(count, 1, "mode {m:?} should have exactly one preset");
        }
        assert_eq!(
            PRESETS.len(),
            RunMode::ALL.len(),
            "preset count drifted from mode count"
        );
    }

    #[test]
    fn tui_modes_exclude_once_and_unavailable_feeds() {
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
        assert!(!modes.contains(&RunMode::Cls));
        assert_eq!(modes.len(), 8);
    }
}
