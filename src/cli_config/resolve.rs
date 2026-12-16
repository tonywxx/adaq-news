use crate::llm::{ApiCompatibility, Backend};
use adaq_news::{CalendarSource, RunMode};

use super::schema::{
    BackendConf, CalendarSection, CliOverrides, Config, DEFAULT_ANALYSIS_PROMPT, DEFAULT_LANGUAGE,
    DEFAULT_TRANSLATE_PROMPT, GeneralSection, LanguageSection, ModelConfig, PromptsSection,
    RunSection, RuntimeConfig, SayMode, TtsSection, TuiSection,
};

/// Words per minute for `say`, matched to the `nfnews` `SayWait` preset.
const DEFAULT_RATE: u32 = 380;
/// Poll interval when neither flag nor config says otherwise.
const DEFAULT_INTERVAL: u64 = 15;
/// A fresh session announces nothing but what arrives after startup.
const DEFAULT_BACKFILL: u64 = 0;
/// Days of past calendar events to show at startup.
const DEFAULT_CALENDAR_DAYS: u64 = 7;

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

fn lookup_backend(name: &str, cfg: &Config) -> Result<Backend, String> {
    if let Some(bc) = cfg.llm.get(name) {
        return Ok(conf_to_backend(bc));
    }
    match name {
        "ollama" => Ok(crate::llm::builtin_ollama()),
        "lmstudio" => Ok(crate::llm::builtin_lmstudio()),
        other => Err(format!(
            "未找到后端 '{other}'，请在配置 [llm] 中定义，或使用内置的 ollama / lmstudio"
        )),
    }
}

fn resolve_backends(cfg: &Config, o: &CliOverrides) -> Result<(Backend, Backend), String> {
    let pick = |cli: Option<&str>, slot: Option<&str>| -> String {
        o.general_backend
            .as_deref()
            .or(cli)
            .or(cfg.models.general.as_deref())
            .or(slot)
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

fn resolve_prompts(prompts: &PromptsSection, language: &str) -> (String, String) {
    let PromptsSection {
        translate,
        analysis,
    } = prompts;
    let rendered = |template: &Option<String>, built_in: &str| {
        template
            .clone()
            .unwrap_or_else(|| built_in.to_string())
            .replace("{language}", language)
    };
    (
        rendered(translate, DEFAULT_TRANSLATE_PROMPT),
        rendered(analysis, DEFAULT_ANALYSIS_PROMPT),
    )
}

/// Resolve every runtime setting: CLI overrides win over the config file, which
/// wins over the built-in default.
///
/// Each `[section]` and [`CliOverrides`] are *destructured* rather than
/// field-picked. Adding a key to a schema struct, to `CliOverrides`, or to
/// `adaq-news.toml.example` therefore fails to compile until `resolve` also says
/// how that key resolves — which is what stops a new setting from being silently
/// accepted and never read.
///
/// Unknown backends and out-of-range schedules are reported to the caller.
pub fn resolve(cfg: &Config, o: &CliOverrides) -> Result<RuntimeConfig, String> {
    let (translate_backend, analysis_backend) = resolve_backends(cfg, o)?;
    let GeneralSection {
        no_speech,
        no_analysis,
        force_translate,
    } = &cfg.general;
    let RunSection {
        format,
        mode,
        backfill,
        interval,
    } = &cfg.run;
    let TtsSection {
        say_mode,
        rate,
        voice,
    } = &cfg.tts;
    let LanguageSection { output } = &cfg.language;
    let CalendarSection { source, days } = &cfg.calendar;
    let TuiSection {
        default_language,
        default_tab,
        news_sources,
        calendar_source: picker_calendar,
    } = &cfg.tui;
    let CliOverrides {
        format: o_format,
        no_speech: o_no_speech,
        no_analysis: o_no_analysis,
        force_translate: o_force_translate,
        language: o_language,
        // The three backend names are consumed by `resolve_backends` above,
        // which is where their three-deep fallback lives.
        general_backend: _,
        translate_backend: _,
        analysis_backend: _,
        say_mode: o_say_mode,
        rate: o_rate,
        voice: o_voice,
        backfill: o_backfill,
        interval: o_interval,
        mode: o_mode,
        calendar_source: o_calendar_source,
    } = o;

    let language = o_language
        .as_deref()
        .or(output.as_deref())
        .unwrap_or(DEFAULT_LANGUAGE);
    let (translate_prompt, analysis_prompt) = resolve_prompts(&cfg.prompts, language);
    let model = ModelConfig {
        translate_backend,
        analysis_backend,
        translate_prompt,
        analysis_prompt,
    };

    let say_mode = o_say_mode
        .or_else(|| say_mode.as_deref().map(SayMode::parse))
        .unwrap_or_default();
    let rate = o_rate.or(*rate).unwrap_or(DEFAULT_RATE);
    // An empty `voice` means "the system default", so it normalises to `None`
    // rather than handing `say -v ""` a name it would reject.
    let voice = o_voice
        .clone()
        .or_else(|| voice.clone())
        .filter(|v| !v.is_empty());
    let backfill = o_backfill.or(*backfill).unwrap_or(DEFAULT_BACKFILL);
    let interval = o_interval.or(*interval).unwrap_or(DEFAULT_INTERVAL);
    // A presence-only flag carries `false` when it was not given, so "the user
    // passed it" is `Some(true)` and an absent flag still defers to the file.
    let switched = |on_cli: &bool, from_file: &Option<bool>| on_cli.then_some(true).or(*from_file);
    let no_speech = switched(o_no_speech, no_speech).unwrap_or(false);
    let no_analysis = switched(o_no_analysis, no_analysis).unwrap_or(false);
    let force_translate = switched(o_force_translate, force_translate).unwrap_or(false);
    let mode = o_mode
        .or_else(|| mode.as_deref().map(RunMode::parse))
        .unwrap_or_default();
    let calendar_days = days.unwrap_or(DEFAULT_CALENDAR_DAYS);

    // `None` until somebody actually asked for a provider. Collapsing that to a
    // default *here* would erase the difference between "unset" and "unset to
    // Investing.com", which is the difference the TUI's startup language rule
    // depends on.
    let calendar_configured =
        o_calendar_source.or_else(|| source.as_deref().and_then(CalendarSource::parse));
    let calendar_source = calendar_configured.unwrap_or_default();

    if interval == 0
        || std::time::Instant::now()
            .checked_add(std::time::Duration::from_secs(interval))
            .is_none()
    {
        return Err("invalid polling interval".into());
    }
    let now = chrono::Utc::now();
    for window in [
        i64::try_from(backfill)
            .ok()
            .and_then(chrono::Duration::try_minutes),
        i64::try_from(calendar_days)
            .ok()
            .and_then(chrono::Duration::try_days),
    ] {
        if window.and_then(|d| now.checked_sub_signed(d)).is_none() {
            return Err("backfill or calendar window out of range".into());
        }
    }
    Ok(RuntimeConfig {
        format: o_format.or(*format).unwrap_or_default(),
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
        calendar_source,
        calendar_days,
        tui_default_language: default_language.clone(),
        tui_default_tab: default_tab.clone(),
        tui_news_sources: news_sources.clone(),
        // One provider per concept, ranked here so no reader has to hold three
        // config keys in their head: what the `f` picker last wrote wins (an
        // in-app choice should survive a restart), then `--calendar-source` /
        // `[calendar].source` — which the TUI used to skip past entirely — and
        // `None` leaves the last word to the TUI's startup language.
        tui_calendar_source: picker_calendar
            .as_deref()
            .and_then(CalendarSource::parse)
            .or(calendar_configured)
            .map(|c| c.name().to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm;

    fn base_config() -> Config {
        Config::default()
    }

    /// Every case below uses resolvable backends, so the `Result` is noise. The
    /// error path has its own test, which is now possible: `resolve` no longer
    /// calls `process::exit`.
    fn resolve_ok(cfg: &Config, o: &CliOverrides) -> RuntimeConfig {
        resolve(cfg, o).expect("backends should resolve")
    }

    #[test]
    fn say_mode_parse_well_known_and_unknown() {
        assert_eq!(SayMode::parse("both"), SayMode::Both);
        assert_eq!(SayMode::parse("news"), SayMode::News);
        assert_eq!(SayMode::parse("analysis"), SayMode::Analysis);
        assert_eq!(SayMode::parse("whatever"), SayMode::Analysis);
    }

    #[test]
    fn render_prompt_substitutes_or_appends() {
        assert_eq!(llm::render_prompt("翻译：{text}", "hello"), "翻译：hello");
        assert_eq!(llm::render_prompt("分析：", "news body"), "分析：news body");
    }

    #[test]
    fn resolve_builtin_defaults() {
        let rc = resolve_ok(&base_config(), &CliOverrides::default());
        assert_eq!(
            rc.model.translate_backend.compatibility,
            ApiCompatibility::OpenAI
        );
        assert_eq!(rc.model.translate_backend.model, "kaelri/hy-mt2:1.8b");
        assert_eq!(
            rc.model.translate_backend.url,
            "http://localhost:11434/v1/chat/completions"
        );
        assert_eq!(rc.say_mode, SayMode::Analysis);
        assert_eq!(rc.rate, 380);
        assert_eq!(rc.interval, 15);
        assert_eq!(rc.backfill, 0);
        assert!(!rc.no_speech);
        assert!(!rc.no_analysis);
        assert_eq!(rc.mode, RunMode::Live);
        assert_eq!(rc.calendar_source, CalendarSource::Investing);
        assert_eq!(rc.calendar_days, 7);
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
        let o = CliOverrides {
            say_mode: Some(SayMode::News),
            rate: Some(500),
            ..Default::default()
        };
        let rc = resolve_ok(&cfg, &o);
        assert_eq!(rc.say_mode, SayMode::News);
        assert_eq!(rc.rate, 500);
        assert!(rc.no_speech);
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
        let rc = resolve_ok(&cfg, &CliOverrides::default());
        assert_eq!(rc.interval, 30);
        assert_eq!(rc.mode, RunMode::Once);
        assert_eq!(rc.voice.as_deref(), Some("Ting-Ting"));
        assert_eq!(rc.rate, 380);
    }

    #[test]
    fn output_override_and_invalid_interval() {
        let cfg: Config = toml::from_str("[run]\nformat='jsonl'").unwrap();
        use super::super::schema::OutputFormat;
        assert_eq!(
            resolve_ok(&cfg, &CliOverrides::default()).format,
            OutputFormat::Jsonl
        );
        let mut flags = CliOverrides {
            format: Some(OutputFormat::Text),
            ..Default::default()
        };
        assert_eq!(resolve_ok(&cfg, &flags).format, OutputFormat::Text);
        flags.interval = Some(0);
        assert!(resolve(&cfg, &flags).is_err());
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
        assert_eq!(resolve_ok(&cfg, &o).interval, 60);
    }

    #[test]
    fn cli_general_beats_config_and_specific_cli() {
        let cfg: Config =
            toml::from_str("[models]\ntranslate='lmstudio'\nanalysis='lmstudio'").unwrap();
        let rc = resolve_ok(
            &cfg,
            &CliOverrides {
                general_backend: Some("ollama".into()),
                translate_backend: Some("lmstudio".into()),
                ..Default::default()
            },
        );
        for b in [rc.model.translate_backend, rc.model.analysis_backend] {
            assert!(b.url.contains(":11434/"));
        }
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
        let rc = resolve_ok(&cfg, &CliOverrides::default());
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
        let rc = resolve_ok(&cfg, &CliOverrides::default());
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
        let rc = resolve_ok(&cfg, &CliOverrides::default());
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
        assert!(resolve_ok(&cfg, &CliOverrides::default()).voice.is_none());
    }

    #[test]
    fn an_unknown_backend_names_the_backend_and_does_not_end_the_process() {
        let cfg: Config = toml::from_str(
            r#"[models]
general = "ghost""#,
        )
        .unwrap();
        let err = match resolve(&cfg, &CliOverrides::default()) {
            Err(err) => err,
            Ok(_) => panic!("an unknown backend must not resolve"),
        };
        assert!(err.contains("ghost"), "got: {err}");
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
        let rc = resolve_ok(&base_config(), &CliOverrides::default());
        assert!(rc.model.translate_prompt.contains("简体中文"));
        assert!(rc.model.analysis_prompt.contains("简体中文"));
    }

    #[test]
    fn resolve_language_overridden_via_cli() {
        let o = CliOverrides {
            language: Some("English".to_string()),
            ..Default::default()
        };
        let rc = resolve_ok(&base_config(), &o);
        assert_eq!(rc.model.translate_prompt, "翻译成English:{text}");
        assert_eq!(
            rc.model.analysis_prompt,
            "分析新闻，用English精简回复其对股市的影响:{text}"
        );
    }

    #[test]
    fn resolve_force_translate_default_false() {
        let rc = resolve_ok(&base_config(), &CliOverrides::default());
        assert!(!rc.force_translate);
    }

    #[test]
    fn resolve_force_translate_overridden_via_cli() {
        let o = CliOverrides {
            force_translate: true,
            ..Default::default()
        };
        assert!(resolve_ok(&base_config(), &o).force_translate);
    }

    #[test]
    fn a_presence_flag_only_overrides_when_it_is_given() {
        // `false` in a bool flag means "not passed", so it must not outrank the
        // config file — and passing it must outrank a `false` in the file.
        let file_on: Config = toml::from_str(
            r#"[general]
no_speech = true"#,
        )
        .unwrap();
        assert!(resolve_ok(&file_on, &CliOverrides::default()).no_speech);
        assert!(
            resolve_ok(
                &file_on,
                &CliOverrides {
                    no_speech: true,
                    ..Default::default()
                }
            )
            .no_speech
        );

        let file_off: Config = toml::from_str(
            r#"[general]
no_speech = false"#,
        )
        .unwrap();
        assert!(
            resolve_ok(
                &file_off,
                &CliOverrides {
                    no_speech: true,
                    ..Default::default()
                }
            )
            .no_speech,
            "the flag must win over an explicit false"
        );
        assert!(!resolve_ok(&file_off, &CliOverrides::default()).no_speech);
        assert!(!resolve_ok(&base_config(), &CliOverrides::default()).no_speech);
    }

    #[test]
    fn resolve_force_translate_overridden_via_config() {
        let cfg: Config = toml::from_str(
            r#"[general]
force_translate = true"#,
        )
        .unwrap();
        assert!(resolve_ok(&cfg, &CliOverrides::default()).force_translate);
    }

    #[test]
    fn resolve_calendar_config_used_when_no_cli() {
        let cfg: Config = toml::from_str(
            r#"[calendar]
source = "wallstreetcn"
days = 3"#,
        )
        .unwrap();
        let rc = resolve_ok(&cfg, &CliOverrides::default());
        assert_eq!(rc.calendar_source, CalendarSource::Wallstreetcn);
        assert_eq!(rc.calendar_days, 3);
    }

    #[test]
    fn resolve_calendar_cli_overrides_config() {
        let cfg: Config = toml::from_str(
            r#"[calendar]
source = "wallstreetcn""#,
        )
        .unwrap();
        let o = CliOverrides {
            calendar_source: Some(CalendarSource::Investing),
            ..Default::default()
        };
        let rc = resolve_ok(&cfg, &o);
        assert_eq!(rc.calendar_source, CalendarSource::Investing);
    }

    #[test]
    fn resolve_calendar_unknown_source_falls_back_to_default() {
        let cfg: Config = toml::from_str(
            r#"[calendar]
source = "bogus""#,
        )
        .unwrap();
        let rc = resolve_ok(&cfg, &CliOverrides::default());
        assert_eq!(rc.calendar_source, CalendarSource::Investing);
    }

    #[test]
    fn resolve_calendar_wscn_alias_parses() {
        let cfg: Config = toml::from_str(
            r#"[calendar]
source = "wscn""#,
        )
        .unwrap();
        assert_eq!(
            resolve_ok(&cfg, &CliOverrides::default()).calendar_source,
            CalendarSource::Wallstreetcn
        );
    }

    #[test]
    fn the_tui_inherits_a_stated_calendar_source_but_not_an_unset_one() {
        // `[calendar].source` used to change the CLI only: the TUI read its own
        // `[tui].calendar_source`, found nothing, and fell back to the language
        // default — so the same key meant two different providers.
        let cfg: Config = toml::from_str(
            r#"[calendar]
source = "wallstreetcn""#,
        )
        .unwrap();
        let rc = resolve_ok(&cfg, &CliOverrides::default());
        assert_eq!(rc.calendar_source, CalendarSource::Wallstreetcn);
        assert_eq!(rc.tui_calendar_source.as_deref(), Some("wallstreetcn"));

        // Nothing configured anywhere still leaves the TUI unpinned, so its
        // startup language decides rather than being overridden by a default that
        // was never asked for.
        let rc = resolve_ok(&base_config(), &CliOverrides::default());
        assert_eq!(rc.calendar_source, CalendarSource::Investing);
        assert_eq!(rc.tui_calendar_source, None);

        // The picker's own memory outranks the file.
        let cfg: Config = toml::from_str(
            r#"[calendar]
source = "wallstreetcn"
[tui]
calendar_source = "investing""#,
        )
        .unwrap();
        assert_eq!(
            resolve_ok(&cfg, &CliOverrides::default())
                .tui_calendar_source
                .as_deref(),
            Some("investing")
        );
    }

    #[test]
    fn resolve_tui_defaults_passthrough() {
        let rc = resolve_ok(&base_config(), &CliOverrides::default());
        assert!(rc.tui_default_language.is_none());
        assert!(rc.tui_default_tab.is_none());

        let cfg: Config = toml::from_str(
            r#"[tui]
default_language = "zh"
default_tab = "news""#,
        )
        .unwrap();
        let rc = resolve_ok(&cfg, &CliOverrides::default());
        assert_eq!(rc.tui_default_language.as_deref(), Some("zh"));
        assert_eq!(rc.tui_default_tab.as_deref(), Some("news"));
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
        let cfg = super::super::persist::load(Some(path.to_str().unwrap()));
        std::fs::remove_file(&path).ok();
        assert_eq!(resolve_ok(&cfg, &CliOverrides::default()).interval, 42);
    }
}
