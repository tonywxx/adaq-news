use std::path::PathBuf;

use super::schema::Config;

/// Name of the config file, in every directory it is looked for in.
const FILE_NAME: &str = "adaq-news.toml";

/// The default config text, embedded from `adaq-news.toml.example`.
pub const DEFAULT_CONFIG: &str = include_str!("../../adaq-news.toml.example");

/// The files `load` will look at, in order.
///
/// An explicit `--config` is the only candidate; otherwise the project directory
/// beats the user directory. Both process inputs come in as parameters, so the
/// search order is asserted in a test instead of only on whoever's machine runs it.
fn candidate_paths(
    explicit: Option<&str>,
    cwd: Option<PathBuf>,
    home: Option<PathBuf>,
) -> Vec<PathBuf> {
    if let Some(p) = explicit {
        return vec![PathBuf::from(p)];
    }
    let mut v = Vec::new();
    if let Some(cwd) = cwd {
        v.push(cwd.join(FILE_NAME));
    }
    if let Some(home) = home {
        v.push(home.join(".config").join("adaq-news").join(FILE_NAME));
    }
    v
}

/// Load a TOML config. With an explicit path we read only that file (warning if
/// unreadable/unparseable, then fall back to defaults). With `None` we probe
/// `./adaq-news.toml` then `~/.config/adaq-news/adaq-news.toml`.
pub fn load(path: Option<&str>) -> Config {
    let candidates: Vec<PathBuf> = candidate_paths(
        path,
        std::env::current_dir().ok(),
        std::env::var("HOME").ok().map(PathBuf::from),
    );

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

/// Persist the TUI's selected data sources into the `[tui]` table of the config
/// at `path`. Best-effort: errors are returned as a string so the caller can
/// surface them without crashing the TUI. Every other key and section — and
/// their comments — is preserved; only the `news_sources` / `calendar_source`
/// lines inside `[tui]` are (re)written.
pub fn save_tui_data_sources(
    path: &str,
    news_sources: &[&str],
    calendar_source: &str,
) -> Result<(), String> {
    use std::io::Write;
    let save = || -> Result<(), Box<dyn std::error::Error>> {
        let target = std::fs::canonicalize(path)?;
        let text = std::fs::read_to_string(&target)?;
        toml::from_str::<Config>(&text)?;
        let mut doc = text.parse::<toml_edit::DocumentMut>()?;
        let tui = doc
            .entry("tui")
            .or_insert(toml_edit::Item::Table(Default::default()))
            .as_table_like_mut()
            .ok_or("invalid [tui]")?;
        let sources: toml_edit::Array = news_sources.iter().copied().collect();
        tui.insert("news_sources", toml_edit::value(sources));
        tui.insert("calendar_source", toml_edit::value(calendar_source));
        let output = doc.to_string();
        toml::from_str::<Config>(&output)?;
        let mut tmp = tempfile::NamedTempFile::new_in(target.parent().ok_or("missing directory")?)?;
        tmp.write_all(output.as_bytes())?;
        tmp.as_file().sync_all()?;
        tmp.persist(target)?;
        Ok(())
    };
    save().map_err(|e| format!("保存配置失败: {e}"))
}

#[cfg(test)]
mod save_tests {
    use super::*;

    #[test]
    fn an_explicit_path_replaces_the_search() {
        let paths = candidate_paths(
            Some("/tmp/chosen.toml"),
            Some("/proj".into()),
            Some("/home/me".into()),
        );
        assert_eq!(paths, vec![PathBuf::from("/tmp/chosen.toml")]);
    }

    #[test]
    fn the_project_directory_is_probed_before_the_user_directory() {
        let paths = candidate_paths(None, Some("/proj".into()), Some("/home/me".into()));
        assert_eq!(
            paths,
            vec![
                PathBuf::from("/proj/adaq-news.toml"),
                PathBuf::from("/home/me/.config/adaq-news/adaq-news.toml"),
            ]
        );
    }

    #[test]
    fn a_missing_environment_contributes_no_candidate() {
        assert_eq!(candidate_paths(None, None, None), Vec::<PathBuf>::new());
        assert_eq!(
            candidate_paths(None, Some("/proj".into()), None),
            vec![PathBuf::from("/proj/adaq-news.toml")]
        );
    }

    #[test]
    fn the_bundled_default_config_parses_and_is_what_first_run_writes() {
        // `DEFAULT_CONFIG` is `adaq-news.toml.example` embedded at compile time, so
        // this is also the check that the shipped example still loads under the
        // schema — with `deny_unknown_fields` in force, a renamed key fails here.
        let cfg: Config = toml::from_str(DEFAULT_CONFIG).expect("example config must parse");
        let resolved =
            super::super::resolve::resolve(&cfg, &super::super::schema::CliOverrides::default())
                .expect("example config must resolve");
        assert_eq!(resolved.calendar_days, 7, "[calendar].days in the example");
    }

    #[test]
    fn a_typo_in_the_config_file_is_reported_not_ignored() {
        // `deny_unknown_fields` on every section: `no_spech` must not silently
        // load as "no_speech absent".
        let err = match toml::from_str::<Config>("[general]\nno_spech = true\n") {
            Err(err) => err,
            Ok(_) => panic!("an unknown key must not load silently"),
        };
        assert!(err.message().contains("no_spech"), "got: {err}");
        // An unknown whole section likewise.
        assert!(
            toml::from_str::<Config>("[generl]\nno_speech = true\n").is_err(),
            "a misspelled section name should be an error"
        );
    }

    #[test]
    fn an_unreadable_explicit_file_warns_but_still_runs() {
        let cfg = load(Some("/nonexistent/adaq-news.toml"));
        assert_eq!(cfg.run.interval, None, "falls back to the defaults");
    }

    #[test]
    fn multiline_sources_preserve_other_settings_and_comments() {
        // Use a temp *directory* with a plain file, not a NamedTempFile: the
        // save atomically replaces the file via rename, which Windows refuses
        // while another handle (the NamedTempFile) is still open (os error 5).
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("adaq-news.toml");
        let path = path.to_str().unwrap();
        for input in [
            "[tui]\nnews_sources = [\n \"old\",\n]\n",
            "",
            "[tui]\ncalendar_source = \"investing\"\n",
        ] {
            std::fs::write(path, format!("# keep\n[run]\nmode = \"live\"\n{input}")).unwrap();
            save_tui_data_sources(path, &["jin10"], "wallstreetcn").unwrap();
            let text = std::fs::read_to_string(path).unwrap();
            assert!(text.contains("# keep"));
            let cfg: Config = toml::from_str(&text).unwrap();
            assert_eq!(cfg.tui.news_sources.unwrap(), ["jin10"]);
            assert_eq!(cfg.tui.calendar_source.as_deref(), Some("wallstreetcn"));
            assert_eq!(cfg.run.mode.as_deref(), Some("live"));
        }
    }
    #[test]
    fn invalid_file_is_untouched() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let path = file.path().to_str().unwrap();
        std::fs::write(path, "[tui").unwrap();
        assert!(save_tui_data_sources(path, &[], "investing").is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "[tui");
    }

    #[test]
    fn save_round_trips_through_a_real_file() {
        let dir = std::env::temp_dir();
        let path = dir.join("adaq_save_roundtrip.toml");
        std::fs::write(
            &path,
            "[run]\nmode = \"live\"\n\n[tui]\ndefault_language = \"en\"\n",
        )
        .unwrap();
        save_tui_data_sources(
            path.to_str().unwrap(),
            &["cailianpress", "eastmoney", "financialjuice"],
            "wallstreetcn",
        )
        .expect("save should succeed");

        let cfg = load(Some(path.to_str().unwrap()));
        let sources = cfg.tui.news_sources.unwrap();
        assert_eq!(
            sources,
            vec![
                "cailianpress".to_string(),
                "eastmoney".to_string(),
                "financialjuice".to_string()
            ]
        );
        assert_eq!(cfg.tui.calendar_source.unwrap(), "wallstreetcn");
        assert_eq!(cfg.tui.default_language.unwrap(), "en");
        assert_eq!(cfg.run.mode.unwrap(), "live");

        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn save_updates_existing_keys_in_place() {
        let dir = std::env::temp_dir();
        let path = dir.join("adaq_save_update.toml");
        std::fs::write(
            &path,
            "[tui]\nnews_sources = [\"old\"]\ncalendar_source = \"investing\"\n",
        )
        .unwrap();
        save_tui_data_sources(path.to_str().unwrap(), &["new"], "investing").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("news_sources = [\"new\"]"));
        assert_eq!(text.matches("news_sources =").count(), 1);
        assert_eq!(text.matches("calendar_source =").count(), 1);
        std::fs::remove_file(&path).ok();
    }
}
