//! Configuration for adaq-news: every CLI option is mirrored here so a single
//! TOML file can drive the whole run. A "backend" is any model endpoint
//! described by an API compatibility (OpenAI- or Anthropic-compatible), a `url`,
//! a `model` name, and an optional `api_key`. CLI flags override the file, which
//! overrides the built-in defaults.
//!
//! The default config text (used for first-run generation and `--reset-config`)
//! lives in `adaq-news.toml.example` and is embedded via `include_str!`.

use std::collections::HashMap;
use std::path::PathBuf;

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
            "once" => RunMode::Once,
            _ => RunMode::Live,
        }
    }
}

/// The API compatibility a backend speaks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ApiCompatibility {
    OpenAI,
    Anthropic,
}

/// A fully-resolved model endpoint we can send a request to.
#[derive(Clone, Debug)]
pub struct Backend {
    pub compatibility: ApiCompatibility,
    pub url: String,
    pub model: String,
    pub api_key: String,
}

/// Default output language for translation + analysis prompts (Simplified Chinese).
const DEFAULT_LANGUAGE: &str = "简体中文";

/// Default translate prompt. `{language}` is replaced at resolve time with the
/// configured output language; `{text}` is replaced per news item.
const DEFAULT_TRANSLATE_PROMPT: &str = "翻译成{language}:{text}";
const DEFAULT_ANALYSIS_PROMPT: &str = "分析新闻，用{language}精简回复其对股市的影响:{text}";
const ANTHROPIC_MAX_TOKENS: u32 = 1024;

/// Default OpenAI-compatible endpoint for a locally-running Ollama.
fn builtin_ollama() -> Backend {
    Backend {
        compatibility: ApiCompatibility::OpenAI,
        url: "http://localhost:11434/v1/chat/completions".to_string(),
        model: "kaelri/hy-mt2:1.8b".to_string(),
        api_key: String::new(),
    }
}

/// Default OpenAI-compatible endpoint for a locally-running LM Studio. The
/// model id must be set by the user in `[llm.lmstudio]` (it depends on
/// what they loaded); this placeholder is only used if they don't override it.
fn builtin_lmstudio() -> Backend {
    Backend {
        compatibility: ApiCompatibility::OpenAI,
        url: "http://localhost:1234/v1/chat/completions".to_string(),
        model: "lmstudio-model".to_string(),
        api_key: String::new(),
    }
}

// ---- TOML schema ----

#[derive(serde::Deserialize, Default)]
pub struct Config {
    /// General toggles.
    #[serde(default)]
    general: GeneralSection,
    /// Run mode + polling.
    #[serde(default)]
    run: RunSection,
    /// Text-to-speech settings.
    #[serde(default)]
    tts: TtsSection,
    /// Output language for translation + analysis prompts.
    #[serde(default)]
    language: LanguageSection,
    /// Which backend backs translation / analysis.
    #[serde(default)]
    models: ModelsSection,
    /// User-defined (or built-in-overriding) LLM endpoints, keyed by name.
    #[serde(default)]
    llm: HashMap<String, BackendConf>,
    /// Prompt templates; `{text}` is replaced with the news body.
    #[serde(default)]
    prompts: PromptsSection,
}

#[derive(serde::Deserialize, Default)]
struct GeneralSection {
    no_speech: Option<bool>,
    no_analysis: Option<bool>,
    /// Translate English news even when AI analysis is enabled.
    force_translate: Option<bool>,
}

#[derive(serde::Deserialize, Default)]
struct LanguageSection {
    /// Output language name used in the prompts (e.g. "简体中文", "English").
    output: Option<String>,
}

#[derive(serde::Deserialize, Default)]
struct RunSection {
    mode: Option<String>,
    backfill: Option<u64>,
    interval: Option<u64>,
}

#[derive(serde::Deserialize, Default)]
struct TtsSection {
    say_mode: Option<String>,
    rate: Option<u32>,
    voice: Option<String>,
}

#[derive(serde::Deserialize, Default)]
struct ModelsSection {
    /// Single backend for both translate and analysis.
    general: Option<String>,
    translate: Option<String>,
    analysis: Option<String>,
}

#[derive(serde::Deserialize, Default)]
struct PromptsSection {
    translate: Option<String>,
    analysis: Option<String>,
}

#[derive(serde::Deserialize)]
struct BackendConf {
    /// "openai" (default) or "anthropic".
    #[serde(default)]
    compatibility: Option<String>,
    url: String,
    model: String,
    #[serde(default)]
    api_key: Option<String>,
}

/// The fully-resolved model configuration for one run: which backend backs
/// translation vs. analysis, plus the two prompt templates.
#[derive(Clone)]
pub struct ModelConfig {
    pub translate_backend: Backend,
    pub analysis_backend: Backend,
    pub translate_prompt: String,
    pub analysis_prompt: String,
}

/// Everything the run loop needs, fully resolved (CLI > config > built-in).
#[derive(Clone)]
pub struct RuntimeConfig {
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
}

/// CLI values that override the config file. `None` means "not passed on the
/// command line, fall back to config / built-in default".
#[derive(Default)]
pub struct CliOverrides {
    pub no_speech: Option<bool>,
    pub no_analysis: Option<bool>,
    pub force_translate: Option<bool>,
    pub language: Option<String>,
    pub general_backend: Option<String>,
    pub translate_backend: Option<String>,
    pub analysis_backend: Option<String>,
    pub say_mode: Option<SayMode>,
    pub rate: Option<u32>,
    pub voice: Option<String>,
    pub backfill: Option<u64>,
    pub interval: Option<u64>,
    pub mode: Option<RunMode>,
}

// ---- loading ----

/// The default config text, embedded from `adaq-news.toml.example`.
pub const DEFAULT_CONFIG: &str = include_str!("../adaq-news.toml.example");

/// Load a TOML config. With an explicit path we read only that file (warning if
/// unreadable/unparseable, then fall back to defaults). With `None` we probe
/// `./adaq-news.toml` then `~/.config/adaq-news/adaq-news.toml`.
pub fn load(path: Option<&str>) -> Config {
    let candidates: Vec<PathBuf> = match path {
        Some(p) => vec![PathBuf::from(p)],
        None => {
            let mut v = Vec::new();
            if let Ok(cwd) = std::env::current_dir() {
                v.push(cwd.join("adaq-news.toml"));
            }
            if let Ok(home) = std::env::var("HOME") {
                v.push(
                    PathBuf::from(home)
                        .join(".config")
                        .join("adaq-news")
                        .join("adaq-news.toml"),
                );
            }
            v
        }
    };

    for p in &candidates {
        match std::fs::read_to_string(p) {
            Ok(text) => match toml::from_str::<Config>(&text) {
                Ok(cfg) => return cfg,
                Err(e) => {
                    eprintln!("警告：配置文件 {p:?} 解析失败，已忽略：{e}");
                    return Config::default();
                }
            },
            Err(e) if path.is_some() => {
                eprintln!("警告：配置文件 {p:?} 无法读取，已忽略：{e}");
                return Config::default();
            }
            Err(_) => continue,
        }
    }
    Config::default()
}

/// Write the default config to `path`. Caller is responsible for warning the
/// user when overwriting an existing file.
pub fn write_default_config(path: &str) -> std::io::Result<()> {
    std::fs::write(path, DEFAULT_CONFIG)
}

// ---- resolution ----

fn conf_to_backend(bc: &BackendConf) -> Backend {
    let compatibility = match bc.compatibility.as_deref() {
        Some("anthropic") => ApiCompatibility::Anthropic,
        _ => ApiCompatibility::OpenAI,
    };
    Backend {
        compatibility,
        url: bc.url.clone(),
        model: bc.model.clone(),
        api_key: bc.api_key.clone().unwrap_or_default(),
    }
}

/// Look up a backend by name: user-defined `[llm.*]` first, then the
/// built-in `ollama` / `lmstudio`.
fn lookup_backend(name: &str, cfg: &Config) -> Result<Backend, String> {
    if let Some(bc) = cfg.llm.get(name) {
        return Ok(conf_to_backend(bc));
    }
    match name {
        "ollama" => Ok(builtin_ollama()),
        "lmstudio" => Ok(builtin_lmstudio()),
        other => Err(format!(
            "未找到后端 '{other}'，请在配置 [llm] 中定义，或使用内置的 ollama / lmstudio"
        )),
    }
}

/// Resolve the translate + analysis backends.
///
/// Per slot the name is resolved as: CLI `--*-backend`, then config
/// `models.<slot>`, then `general`, then the built-in `"ollama"`. So setting
/// `general` makes both slots use it, while each slot can still be overridden
/// individually.
fn resolve_backends(cfg: &Config, o: &CliOverrides) -> Result<(Backend, Backend), String> {
    let general = o
        .general_backend
        .as_deref()
        .or(cfg.models.general.as_deref());

    let pick = |cli: Option<&str>, slot: Option<&str>| -> String {
        cli.or(slot)
            .or(general)
            .map(|s| s.to_string())
            .unwrap_or_else(|| "ollama".to_string())
    };

    let t_name = pick(
        o.translate_backend.as_deref(),
        cfg.models.translate.as_deref(),
    );
    let a_name = pick(
        o.analysis_backend.as_deref(),
        cfg.models.analysis.as_deref(),
    );

    let translate = lookup_backend(&t_name, cfg)?;
    let analysis = lookup_backend(&a_name, cfg)?;
    Ok((translate, analysis))
}

/// Resolve the prompt templates, falling back to the built-in prompts, and
/// bake the configured output language into any `{language}` placeholder.
fn resolve_prompts(cfg: &Config, language: &str) -> (String, String) {
    let translate = cfg
        .prompts
        .translate
        .clone()
        .unwrap_or_else(|| DEFAULT_TRANSLATE_PROMPT.to_string())
        .replace("{language}", language);
    let analysis = cfg
        .prompts
        .analysis
        .clone()
        .unwrap_or_else(|| DEFAULT_ANALYSIS_PROMPT.to_string())
        .replace("{language}", language);
    (translate, analysis)
}

/// Resolve every runtime setting: CLI overrides win over config, which wins
/// over built-in defaults.
pub fn resolve(cfg: &Config, o: &CliOverrides) -> RuntimeConfig {
    let (translate_backend, analysis_backend) = resolve_backends(cfg, o).unwrap_or_else(|e| {
        eprintln!("错误：{e}");
        std::process::exit(2);
    });
    let language = o
        .language
        .as_deref()
        .or(cfg.language.output.as_deref())
        .unwrap_or(DEFAULT_LANGUAGE);
    let (translate_prompt, analysis_prompt) = resolve_prompts(cfg, language);
    let model = ModelConfig {
        translate_backend,
        analysis_backend,
        translate_prompt,
        analysis_prompt,
    };

    let say_mode = o
        .say_mode
        .or_else(|| cfg.tts.say_mode.as_deref().map(SayMode::parse))
        .unwrap_or_default();
    let rate = o.rate.or(cfg.tts.rate).unwrap_or(380);
    let voice = o
        .voice
        .clone()
        .or_else(|| cfg.tts.voice.clone())
        .filter(|v| !v.is_empty());
    let backfill = o.backfill.or(cfg.run.backfill).unwrap_or(0);
    let interval = o.interval.or(cfg.run.interval).unwrap_or(15);
    let no_speech = o.no_speech.or(cfg.general.no_speech).unwrap_or(false);
    let no_analysis = o.no_analysis.or(cfg.general.no_analysis).unwrap_or(false);
    let force_translate = o
        .force_translate
        .or(cfg.general.force_translate)
        .unwrap_or(false);
    let mode = o
        .mode
        .or_else(|| cfg.run.mode.as_deref().map(RunMode::parse))
        .unwrap_or_default();

    RuntimeConfig {
        model,
        say_mode,
        rate,
        voice,
        backfill,
        interval,
        no_speech,
        no_analysis,
        force_translate,
        mode,
    }
}

/// Whether an English-source item should be translated before display/TTS.
/// When AI analysis is enabled, English news is NOT translated by default — the
/// analysis runs on the original English. `--force-translate` overrides that.
pub fn should_translate(is_english: bool, analyze_on: bool, force_translate: bool) -> bool {
    is_english && (!analyze_on || force_translate)
}

/// Substitute `{text}` in a template with `body`; if the template has no
/// placeholder we just append the body so the news is never dropped.
pub fn render_prompt(template: &str, body: &str) -> String {
    if template.contains("{text}") {
        template.replace("{text}", body)
    } else {
        format!("{template}{body}")
    }
}

/// Default `max_tokens` for Anthropic requests (required by their API).
pub const fn anthropic_max_tokens() -> u32 {
    ANTHROPIC_MAX_TOKENS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal config with everything at its built-in default.
    fn base_config() -> Config {
        Config::default()
    }

    #[test]
    fn say_mode_parse_well_known_and_unknown() {
        assert_eq!(SayMode::parse("both"), SayMode::Both);
        assert_eq!(SayMode::parse("news"), SayMode::News);
        assert_eq!(SayMode::parse("analysis"), SayMode::Analysis);
        // Unknown strings fall back to the default (Analysis).
        assert_eq!(SayMode::parse("whatever"), SayMode::Analysis);
    }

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

    #[test]
    fn render_prompt_substitutes_or_appends() {
        assert_eq!(render_prompt("翻译：{text}", "hello"), "翻译：hello");
        // No placeholder: the body is appended so the news is never dropped.
        assert_eq!(render_prompt("分析：", "news body"), "分析：news body");
    }

    #[test]
    fn resolve_builtin_defaults() {
        let rc = resolve(&base_config(), &CliOverrides::default());
        // Built-in ollama backend.
        assert_eq!(
            rc.model.translate_backend.compatibility,
            ApiCompatibility::OpenAI
        );
        assert_eq!(rc.model.translate_backend.model, "kaelri/hy-mt2:1.8b");
        assert_eq!(
            rc.model.translate_backend.url,
            "http://localhost:11434/v1/chat/completions"
        );
        // Defaults from config/built-in.
        assert_eq!(rc.say_mode, SayMode::Analysis);
        assert_eq!(rc.rate, 380);
        assert_eq!(rc.interval, 15);
        assert_eq!(rc.backfill, 0);
        assert!(!rc.no_speech);
        assert!(!rc.no_analysis);
        assert_eq!(rc.mode, RunMode::Live);
        // Default prompts, with the default language (简体中文) baked in.
        assert_eq!(rc.model.translate_prompt, "翻译成简体中文:{text}");
        assert_eq!(
            rc.model.analysis_prompt,
            "分析新闻，用简体中文精简回复其对股市的影响:{text}"
        );
    }

    #[test]
    fn resolve_cli_overrides_config() {
        let cfg: Config = toml::from_str(
            r#"
            [general]
            no_speech = true
            [tts]
            say_mode = "both"
            rate = 200
            [models]
            general = "lmstudio"
        "#,
        )
        .unwrap();
        // CLI provides say_mode and rate, which must win over the file.
        let o = CliOverrides {
            say_mode: Some(SayMode::News),
            rate: Some(500),
            ..Default::default()
        };
        let rc = resolve(&cfg, &o);
        assert_eq!(rc.say_mode, SayMode::News); // CLI wins
        assert_eq!(rc.rate, 500); // CLI wins
        assert!(rc.no_speech); // from config
        assert_eq!(
            rc.model.translate_backend.url,
            "http://localhost:1234/v1/chat/completions"
        );
    }

    #[test]
    fn resolve_config_used_when_no_cli() {
        let cfg: Config = toml::from_str(
            r#"
            [run]
            interval = 30
            mode = "once"
            [tts]
            voice = "Ting-Ting"
        "#,
        )
        .unwrap();
        let rc = resolve(&cfg, &CliOverrides::default());
        assert_eq!(rc.interval, 30);
        assert_eq!(rc.mode, RunMode::Once);
        assert_eq!(rc.voice.as_deref(), Some("Ting-Ting"));
        assert_eq!(rc.rate, 380); // built-in default (not in config)
    }

    #[test]
    fn resolve_cli_interval_overrides_config() {
        let cfg: Config = toml::from_str(
            r#"[run]
interval = 30"#,
        )
        .unwrap();
        let o = CliOverrides {
            interval: Some(60),
            ..Default::default()
        };
        assert_eq!(resolve(&cfg, &o).interval, 60);
    }

    #[test]
    fn resolve_separate_backends() {
        let cfg: Config = toml::from_str(
            r#"
            [models]
            translate = "ollama"
            analysis = "lmstudio"
        "#,
        )
        .unwrap();
        let rc = resolve(&cfg, &CliOverrides::default());
        assert_eq!(
            rc.model.translate_backend.url,
            "http://localhost:11434/v1/chat/completions"
        );
        assert_eq!(
            rc.model.analysis_backend.url,
            "http://localhost:1234/v1/chat/completions"
        );
    }

    #[test]
    fn resolve_general_backed_applies_to_both() {
        let cfg: Config = toml::from_str(
            r#"[models]
general = "lmstudio""#,
        )
        .unwrap();
        let rc = resolve(&cfg, &CliOverrides::default());
        assert_eq!(
            rc.model.translate_backend.url,
            "http://localhost:1234/v1/chat/completions"
        );
        assert_eq!(
            rc.model.analysis_backend.url,
            "http://localhost:1234/v1/chat/completions"
        );
    }

    #[test]
    fn resolve_custom_backend_with_anthropic() {
        let cfg: Config = toml::from_str(
            r#"
            [llm.my]
            compatibility = "anthropic"
            url = "https://api.anthropic.com/v1/messages"
            model = "claude-x"
            api_key = "sk-123"
            [models]
            general = "my"
        "#,
        )
        .unwrap();
        let rc = resolve(&cfg, &CliOverrides::default());
        assert_eq!(
            rc.model.translate_backend.compatibility,
            ApiCompatibility::Anthropic
        );
        assert_eq!(rc.model.translate_backend.model, "claude-x");
        assert_eq!(rc.model.translate_backend.api_key, "sk-123");
    }

    #[test]
    fn empty_voice_treated_as_none() {
        let cfg: Config = toml::from_str(
            r#"[tts]
voice = """#,
        )
        .unwrap();
        assert!(resolve(&cfg, &CliOverrides::default()).voice.is_none());
    }

    #[test]
    fn lookup_unknown_backend_errors() {
        let cfg: Config = toml::from_str(
            r#"[models]
general = "ghost""#,
        )
        .unwrap();
        let err = lookup_backend("ghost", &cfg).unwrap_err();
        assert!(err.contains("ghost"));
    }

    #[test]
    fn resolve_language_default_is_simplified_chinese() {
        let rc = resolve(&base_config(), &CliOverrides::default());
        assert!(rc.model.translate_prompt.contains("简体中文"));
        assert!(rc.model.analysis_prompt.contains("简体中文"));
    }

    #[test]
    fn resolve_language_overridden_via_cli() {
        let o = CliOverrides {
            language: Some("English".to_string()),
            ..Default::default()
        };
        let rc = resolve(&base_config(), &o);
        assert_eq!(rc.model.translate_prompt, "翻译成English:{text}");
        assert_eq!(
            rc.model.analysis_prompt,
            "分析新闻，用English精简回复其对股市的影响:{text}"
        );
    }

    #[test]
    fn resolve_force_translate_default_false() {
        let rc = resolve(&base_config(), &CliOverrides::default());
        assert!(!rc.force_translate);
    }

    #[test]
    fn resolve_force_translate_overridden_via_cli() {
        let o = CliOverrides {
            force_translate: Some(true),
            ..Default::default()
        };
        assert!(resolve(&base_config(), &o).force_translate);
    }

    #[test]
    fn resolve_force_translate_overridden_via_config() {
        let cfg: Config = toml::from_str(
            r#"[general]
force_translate = true"#,
        )
        .unwrap();
        assert!(resolve(&cfg, &CliOverrides::default()).force_translate);
    }

    #[test]
    fn should_translate_logic() {
        // English + no analysis => translate (news-only mode wants Chinese).
        assert!(should_translate(true, false, false));
        // English + analysis on => default no translation.
        assert!(!should_translate(true, true, false));
        // English + analysis on + force => translate anyway.
        assert!(should_translate(true, true, true));
        // Non-English source is never auto-translated by this helper.
        assert!(!should_translate(false, false, true));
    }

    #[test]
    fn load_reads_a_config_file() {
        let path = std::env::temp_dir().join("adaq_news_test_config.toml");
        std::fs::write(
            &path,
            r#"
            [run]
            interval = 42
            [models]
            general = "ollama"
            "#,
        )
        .unwrap();
        let cfg = load(Some(path.to_str().unwrap()));
        std::fs::remove_file(&path).ok();
        assert_eq!(resolve(&cfg, &CliOverrides::default()).interval, 42);
    }
}
