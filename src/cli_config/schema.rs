//! Schema layer: TOML shape and resolved runtime types.
//! Pure data definitions — no I/O or resolution logic.

use std::collections::HashMap;

use crate::llm::Backend;
use adaq_news::{CalendarSource, RunMode};
use clap::ValueEnum;

/// The API compatibility a backend speaks.
#[derive(Clone, Copy, PartialEq, Eq, Debug, ValueEnum, Default)]
pub enum SayMode {
    /// Speak the news body, then the AI analysis
    Both,
    /// Speak only the news body
    News,
    /// Speak only the AI analysis (no "分析：" prefix)
    #[default]
    Analysis,
}

impl SayMode {
    /// Parse a config/CLI string ("both" | "news" | "analysis") into `SayMode`.
    pub fn parse(s: &str) -> SayMode {
        match s {
            "news" => SayMode::News,
            "both" => SayMode::Both,
            _ => SayMode::Analysis,
        }
    }
}

/// Default output language for translation + analysis prompts (Simplified Chinese).
pub const DEFAULT_LANGUAGE: &str = "简体中文";

/// Default translate prompt. `{language}` is replaced at resolve time with the
/// configured output language; `{text}` is replaced per news item.
pub const DEFAULT_TRANSLATE_PROMPT: &str = "翻译成{language}:{text}";
pub const DEFAULT_ANALYSIS_PROMPT: &str = "分析新闻，用{language}精简回复其对股市的影响:{text}";

// ---- TOML schema ----

#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// General toggles.
    #[serde(default)]
    pub(crate) general: GeneralSection,
    /// Run mode + polling.
    #[serde(default)]
    pub(crate) run: RunSection,
    /// Text-to-speech settings.
    #[serde(default)]
    pub(crate) tts: TtsSection,
    /// Output language for translation + analysis prompts.
    #[serde(default)]
    pub(crate) language: LanguageSection,
    /// Which backend backs translation / analysis.
    #[serde(default)]
    pub(crate) models: ModelsSection,
    /// User-defined (or built-in-overriding) LLM endpoints, keyed by name.
    #[serde(default)]
    pub(crate) llm: HashMap<String, BackendConf>,
    /// Prompt templates; `{text}` is replaced with the news body.
    #[serde(default)]
    pub(crate) prompts: PromptsSection,
    /// Economic-calendar settings.
    #[serde(default)]
    pub(crate) calendar: CalendarSection,
    /// Interactive TUI settings (language, opening tab, remembered sources).
    #[serde(default)]
    pub(crate) tui: TuiSection,
}

#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct GeneralSection {
    pub(crate) no_speech: Option<bool>,
    pub(crate) no_analysis: Option<bool>,
    /// Translate English news even when AI analysis is enabled.
    pub(crate) force_translate: Option<bool>,
}

#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct LanguageSection {
    /// Output language name used in the prompts (e.g. "简体中文", "English").
    pub(crate) output: Option<String>,
}

#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct RunSection {
    pub(crate) format: Option<OutputFormat>,
    pub(crate) mode: Option<String>,
    pub(crate) backfill: Option<u64>,
    pub(crate) interval: Option<u64>,
}

#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct TtsSection {
    pub(crate) say_mode: Option<String>,
    pub(crate) rate: Option<u32>,
    pub(crate) voice: Option<String>,
}

#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelsSection {
    /// Single backend for both translate and analysis.
    pub(crate) general: Option<String>,
    pub(crate) translate: Option<String>,
    pub(crate) analysis: Option<String>,
}

#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct PromptsSection {
    pub(crate) translate: Option<String>,
    pub(crate) analysis: Option<String>,
}

#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct CalendarSection {
    /// Calendar provider: "investing" (default) or "wallstreetcn".
    pub(crate) source: Option<String>,
    /// Show events from the last N days at startup.
    pub(crate) days: Option<u64>,
}

#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct TuiSection {
    /// TUI startup language: "en" (default) or "zh".
    pub(crate) default_language: Option<String>,
    /// TUI opening tab: "calendar" (default) or "news".
    pub(crate) default_tab: Option<String>,
    /// News source ids the TUI starts with, as set by the in-app `f` picker.
    /// When present and non-empty it overrides the language-default set.
    pub(crate) news_sources: Option<Vec<String>>,
    /// Calendar provider the TUI starts with, as written by the `f` picker.
    /// `None` until the picker is used; the fallback chain to
    /// `[calendar].source` and then the startup language is applied in `resolve`.
    pub(crate) calendar_source: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BackendConf {
    /// "openai" (default) or "anthropic".
    #[serde(default)]
    pub(crate) compatibility: Option<String>,
    pub(crate) url: String,
    pub(crate) model: String,
    #[serde(default)]
    pub(crate) api_key: Option<String>,
}

/// The fully-resolved model configuration for one run: which backend backs
/// translation vs. analysis, plus the two prompt templates.
#[derive(Clone, Default)]
pub struct ModelConfig {
    pub translate_backend: Backend,
    pub analysis_backend: Backend,
    pub translate_prompt: String,
    pub analysis_prompt: String,
}

/// Everything the run loop needs, fully resolved (CLI > config > built-in).
///
/// `Default` is the all-zero shape the tests build on before setting the handful
/// of fields a case cares about; production always goes through `resolve`.
#[derive(Clone, Default)]
pub struct RuntimeConfig {
    pub format: OutputFormat,
    pub model: ModelConfig,
    pub say_mode: SayMode,
    pub rate: u32,
    pub voice: Option<String>,
    pub backfill: u64,
    pub interval: u64,
    pub no_speech: bool,
    pub no_analysis: bool,
    pub force_translate: bool,
    pub mode: RunMode,
    pub calendar_source: CalendarSource,
    pub calendar_days: u64,
    /// TUI startup language override ("en" / "zh"), if set in `[tui]`.
    pub tui_default_language: Option<String>,
    /// TUI opening tab override ("calendar" / "news"), if set in `[tui]`.
    pub tui_default_tab: Option<String>,
    /// TUI news source ids remembered by the `f` picker, if any.
    pub tui_news_sources: Option<Vec<String>>,
    /// TUI calendar source id remembered by the `f` picker, if any.
    pub tui_calendar_source: Option<String>,
}

/// Every setting the command line can override, declared once.
///
/// This struct *is* the clap argument set (`Cli` flattens it), so a flag and the
/// value `resolve` receives are the same field: adding an option is one field here
/// plus one `[section]` key, and `resolve` destructures both — so it cannot be
/// declared without also being resolved. `None` means "not passed on the command
/// line; fall back to the config file, then the built-in default".
#[derive(clap::Args, Default)]
pub struct CliOverrides {
    /// Output format. Use json for finite results, jsonl for streams.
    #[arg(long, global = true, value_enum)]
    pub format: Option<OutputFormat>,
    /// Disable macOS `say` TTS (display only)
    #[arg(long, global = true)]
    pub no_speech: bool,

    /// Disable AI real-time stock-impact analysis
    #[arg(long, global = true)]
    pub no_analysis: bool,

    /// Force Chinese translation of English news even when AI analysis is on
    /// (by default, English news with analysis enabled is not translated)
    #[arg(long, global = true)]
    pub force_translate: bool,

    /// Output language for translation + analysis prompts (e.g. "简体中文",
    /// "English"). Default: 简体中文.
    #[arg(long, global = true)]
    pub language: Option<String>,

    /// Backend name for BOTH translation and analysis (e.g. "ollama",
    /// "lmstudio", or a name defined under [llm] in the config). When
    /// given, --translate-backend / --analysis-backend are ignored.
    #[arg(long, global = true)]
    pub general_backend: Option<String>,

    /// Backend name for translation.
    #[arg(long, global = true)]
    pub translate_backend: Option<String>,

    /// Backend name for AI analysis.
    #[arg(long, global = true)]
    pub analysis_backend: Option<String>,

    /// What `say` should speak: both / news / analysis (overrides config)
    #[arg(long, value_enum, global = true)]
    pub say_mode: Option<SayMode>,

    /// macOS `say` speech rate in words/min (default 380)
    #[arg(long, global = true)]
    pub rate: Option<u32>,

    /// macOS `say` voice (e.g. "Ting-Ting"); defaults to the system voice
    #[arg(long, global = true)]
    pub voice: Option<String>,

    /// Backfill window in minutes (default 0 = only new items after start)
    #[arg(long, global = true)]
    pub backfill: Option<u64>,

    /// Polling interval in seconds (applies to all sources)
    #[arg(long, global = true)]
    pub interval: Option<u64>,

    /// Economic-calendar provider: investing (default) or wallstreetcn
    #[arg(long, global = true, value_parser = parse_calendar_provider)]
    pub calendar_source: Option<CalendarSource>,

    /// Which source preset to run. Not a flag: it is the subcommand
    /// (`adaq-news em`, `adaq-news en`, …), mapped in `main`.
    #[arg(skip)]
    pub mode: Option<RunMode>,
}

/// `--calendar-source` accepts only a real provider name.
///
/// It used to be an `Option<String>` parsed with `and_then`, so a typo silently
/// fell through to the config file — while `--say-mode` went through clap's
/// `value_enum` and errored. Both flags now behave the same way.
fn parse_calendar_provider(s: &str) -> Result<CalendarSource, String> {
    CalendarSource::parse(s).ok_or_else(|| {
        format!("unknown calendar provider {s:?} (expected investing or wallstreetcn)")
    })
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, clap::ValueEnum, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    #[default]
    Text,
    Json,
    Jsonl,
}
