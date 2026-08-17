//! adaq-news CLI — live financial news reader with macOS `say` TTS.
//!
//! The binary depends only on the `adaq_news` library for fetching; TTS and
//! display formatting live here so the library stays platform-agnostic.

use std::path::Path;
use std::time::Duration;

use adaq_news::Poller;
use adaq_news::config;
use adaq_news::config::{RunMode, SayMode};
use adaq_news::model::NewsItem;
use adaq_news::sources::registry::{is_english, sources_for_mode};
use clap::{Parser, Subcommand};
use reqwest::Client;
use tokio::sync::mpsc;

mod translate;

#[derive(Parser)]
#[command(
    name = "adaq-news",
    version,
    about = "adaq financial news TTS reader (Cailianpress / Eastmoney / FinancialJuice / Google News)"
)]
struct Cli {
    /// Path to a TOML config file. Defaults to ./adaq-news.toml.
    #[arg(long, global = true)]
    config: Option<String>,

    /// Regenerate the default adaq-news.toml (overwriting any existing file),
    /// then exit. Warns before overwriting.
    #[arg(long, global = true)]
    reset_config: bool,

    /// Disable macOS `say` TTS (display only)
    #[arg(long, global = true)]
    no_speech: bool,

    /// Disable AI real-time stock-impact analysis
    #[arg(long, global = true)]
    no_analysis: bool,

    /// Force Chinese translation of English news even when AI analysis is on
    /// (by default, English news with analysis enabled is not translated)
    #[arg(long, global = true)]
    force_translate: bool,

    /// Output language for translation + analysis prompts (e.g. "简体中文",
    /// "English"). Default: 简体中文.
    #[arg(long, global = true)]
    language: Option<String>,

    /// Backend name for BOTH translation and analysis (e.g. "ollama",
    /// "lmstudio", or a name defined under [llm] in the config). When
    /// given, --translate-backend / --analysis-backend are ignored.
    #[arg(long, global = true)]
    general_backend: Option<String>,

    /// Backend name for translation.
    #[arg(long, global = true)]
    translate_backend: Option<String>,

    /// Backend name for AI analysis.
    #[arg(long, global = true)]
    analysis_backend: Option<String>,

    /// What `say` should speak: both / news / analysis (overrides config)
    #[arg(long, value_enum, global = true)]
    say_mode: Option<SayMode>,

    /// Backfill window in minutes (default 0 = only new items after start)
    #[arg(long, global = true)]
    backfill: Option<u64>,

    /// Polling interval in seconds (applies to all sources)
    #[arg(long, global = true)]
    interval: Option<u64>,

    /// macOS `say` speech rate in words/min (default 380)
    #[arg(long, global = true)]
    rate: Option<u32>,

    /// macOS `say` voice (e.g. "Ting-Ting"); defaults to the system voice
    #[arg(long, global = true)]
    voice: Option<String>,

    #[command(subcommand)]
    cmd: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Monitor all news sources (default)
    Live,
    /// Cailianpress only
    Cls,
    /// Eastmoney only
    Em,
    /// FinancialJuice (English) only
    Fj,
    /// Google News (English) only — reliable backup
    Gn,
    /// Yahoo Finance (English) only — best-effort, may be Cloudflare-blocked
    Yahoo,
    /// Both English sources (FinancialJuice + Google News)
    En,
    /// Fetch once and exit (no loop)
    Once,
}

/// Map a CLI subcommand to its config `RunMode` (used as a CLI override).
fn commands_to_runmode(cmd: Option<Commands>) -> Option<config::RunMode> {
    cmd.map(|c| match c {
        Commands::Live => config::RunMode::Live,
        Commands::Cls => config::RunMode::Cls,
        Commands::Em => config::RunMode::Em,
        Commands::Fj => config::RunMode::Fj,
        Commands::Gn => config::RunMode::Gn,
        Commands::Yahoo => config::RunMode::Yahoo,
        Commands::En => config::RunMode::En,
        Commands::Once => config::RunMode::Once,
    })
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();

    // Resolve the config file path. Without --config we use ./adaq-news.toml.
    let config_path = cli
        .config
        .clone()
        .unwrap_or_else(|| "adaq-news.toml".to_string());

    // --reset-config: (re)write the default config, warning + asking for
    // confirmation before overwriting an existing file.
    if cli.reset_config {
        if Path::new(&config_path).exists() {
            eprintln!("警告：{config_path} 已存在，即将覆盖。建议先备份后再覆盖。");
            eprintln!(
                "Warning: {config_path} already exists and will be overwritten. Back it up first."
            );
            eprint!("确认覆盖？/ Overwrite? [Y/n] ");
            use std::io::Write;
            let _ = std::io::stdout().flush();
            let mut answer = String::new();
            if std::io::stdin().read_line(&mut answer).is_err() {
                eprintln!("错误：无法读取输入，已取消。/ Input error; aborted.");
                return;
            }
            let answer = answer.trim().to_ascii_lowercase();
            // Empty (just Enter) or 'y' confirms; anything else aborts.
            if !answer.is_empty() && answer != "y" && answer != "yes" {
                println!("已取消，未覆盖 / Aborted; {config_path} left unchanged.");
                return;
            }
        }
        if let Err(e) = config::write_default_config(&config_path) {
            eprintln!("错误：无法写入默认配置 {config_path}：{e}");
            std::process::exit(1);
        }
        println!("已生成默认配置文件 / Default config written: {config_path}");
        println!("（可编辑后重跑；程序退出 / edit it, then rerun; the program now exits）");
        return;
    }

    // First run: if the config file is missing, generate it with defaults.
    if !Path::new(&config_path).exists() {
        if let Err(e) = config::write_default_config(&config_path) {
            eprintln!("错误：无法写入默认配置 {config_path}：{e}");
            std::process::exit(1);
        }
        println!(
            "首次运行：已生成默认配置文件 {config_path}，可编辑后重跑（当前使用默认设置继续）。"
        );
        println!(
            "First run: default config written to {config_path}; edit and rerun to customize (continuing with defaults)."
        );
    }

    // Load config and resolve the full runtime configuration. CLI flags
    // override the file, which overrides the built-in defaults.
    let cfg = config::load(Some(&config_path));
    let overrides = config::CliOverrides {
        no_speech: cli.no_speech.then_some(true),
        no_analysis: cli.no_analysis.then_some(true),
        force_translate: cli.force_translate.then_some(true),
        language: cli.language.clone(),
        general_backend: cli.general_backend.clone(),
        translate_backend: cli.translate_backend.clone(),
        analysis_backend: cli.analysis_backend.clone(),
        say_mode: cli.say_mode,
        rate: cli.rate,
        voice: cli.voice.clone(),
        backfill: cli.backfill,
        interval: cli.interval,
        mode: commands_to_runmode(cli.cmd),
    };
    let rc = config::resolve(&cfg, &overrides);

    let no_speech = rc.no_speech;
    let interval = Duration::from_secs(rc.interval);
    let rate = rc.rate;
    let voice = rc.voice.clone();
    let http = Client::new();

    // Register the sources for the resolved run mode. The poller owns the cursor,
    // and the registry raises each source's interval to its floor. FinancialJuice
    // sits behind Cloudflare (throttled to ~1 req/min), so its floor keeps us from
    // hammering the 429 wall even when --interval is smaller.
    let mut poller = Poller::new().backfill(rc.backfill);
    for (source, src_interval) in sources_for_mode(rc.mode, interval) {
        poller = poller.with_source(source, src_interval);
    }

    // Serialize TTS: a single worker plays announcements one at a time, so a
    // burst of incoming news (e.g. the startup backfill) queues up and speaks
    // sequentially instead of overlapping. `say_tx` is cloned into each item
    // task; `main` keeps the original so it can drop it and drain on exit.
    let (say_sender, say_receiver) = mpsc::channel::<String>(64);
    let say_handle = if no_speech {
        None
    } else {
        let worker_voice = voice.clone();
        Some(tokio::spawn(async move {
            say_worker(say_receiver, rate, worker_voice).await;
        }))
    };
    let say_tx = if no_speech { None } else { Some(say_sender) };

    match rc.mode {
        RunMode::Once => {
            for item in poller.poll_once().await {
                present(&http, &item, &say_tx, &rc).await;
            }
            // Let queued speech finish before exiting.
            drop(say_tx);
            if let Some(handle) = say_handle {
                let _ = handle.await;
            }
        }
        _ => {
            println!("Listening for live financial news… (Ctrl-C to quit)");
            let say_tx_for_loop = say_tx.clone();
            let rc_for_loop = rc.clone();
            poller
                .run(move |item| {
                    let http = http.clone();
                    let say_tx = say_tx_for_loop.clone();
                    let rc = rc_for_loop.clone();
                    tokio::spawn(async move {
                        present(&http, &item, &say_tx, &rc).await;
                    });
                })
                .await;
            // On shutdown, drain the speech queue (in-flight tasks drop their
            // senders once they finish, unblocking the worker).
            drop(say_tx);
            if let Some(handle) = say_handle {
                let _ = handle.await;
            }
        }
    }
}

async fn present(
    http: &Client,
    item: &NewsItem,
    say_tx: &Option<mpsc::Sender<String>>,
    rc: &config::RuntimeConfig,
) {
    let say_mode = rc.say_mode;
    let analyze_on = !rc.no_analysis;
    let mc = &rc.model;
    let time = item
        .timestamp
        .map(|t| t.format("%H:%M:%S").to_string())
        .unwrap_or_else(|| "––:––:––".to_string());
    let src = item.source;

    // English news is translated only when analysis is off, or when
    // --force-translate is set; with analysis on it defaults to analyzing the
    // original English (so we don't translate just to analyze the translation).
    let is_english = is_english(src);
    let do_translate = config::should_translate(is_english, analyze_on, rc.force_translate);

    // Show the original text, and for English sources append a Chinese
    // translation below it. The translation (or original for non-English
    // sources) is what gets spoken.
    let content = item.content.clone();
    let translation = if do_translate {
        Some(
            translate::translate(http, &content, &mc.translate_backend, &mc.translate_prompt).await,
        )
    } else {
        None
    };
    // Analyze the text that will actually be spoken (translation for English
    // sources, original for Chinese ones). `None` => backend unavailable, skip.
    let spoke = translation.as_deref().unwrap_or(&content);
    let analysis = if analyze_on {
        translate::analyze(http, spoke, &mc.analysis_backend, &mc.analysis_prompt).await
    } else {
        None
    };

    print!("───[{time}]───<{src}>\n{content}");
    if let Some(t) = &translation {
        print!("\n‹译› {t}");
    }
    if let Some(a) = &analysis {
        print!("\n‹析› {a}");
    }
    println!();

    // Enqueue for speech instead of speaking inline, so a burst of items plays
    // one at a time rather than overlapping. `say_mode` picks which parts speak.
    if let Some(tx) = say_tx {
        for part in speech_parts(spoke, &analysis, say_mode) {
            let _ = tx.send(part).await;
        }
    }
}

/// The ordered TTS fragments for one item, given the text to speak (`spoke` =
/// translation for English sources, else the original) and the optional
/// analysis. Pure — no IO — so the `SayMode` → parts mapping is unit-testable
/// without hitting the LLM backend.
///
/// - `News`: the body only.
/// - `Analysis`: the analysis only (nothing when analysis is absent).
/// - `Both`: the body, then `"分析：" + analysis` when present.
fn speech_parts(spoke: &str, analysis: &Option<String>, say_mode: SayMode) -> Vec<String> {
    match say_mode {
        SayMode::News => vec![spoke.to_string()],
        SayMode::Analysis => analysis.clone().into_iter().collect(),
        SayMode::Both => {
            let mut parts = vec![spoke.to_string()];
            if let Some(a) = analysis {
                parts.push(format!("分析：{a}"));
            }
            parts
        }
    }
}

/// Single-consumer worker: plays queued announcements sequentially via the
/// macOS `say` command at `rate` words/min. Only one `say` runs at a time, so
/// overlapping audio can't happen. Exits when every sender has been dropped.
async fn say_worker(mut rx: mpsc::Receiver<String>, rate: u32, voice: Option<String>) {
    while let Some(text) = rx.recv().await {
        say(&text, rate, &voice).await;
    }
}

/// Speak `text` via the macOS `say` command at `rate` words/min. No-op (and
/// non-fatal) off macOS.
async fn say(text: &str, rate: u32, voice: &Option<String>) {
    let mut cmd = tokio::process::Command::new("say");
    cmd.arg("-r").arg(rate.to_string());
    if let Some(v) = voice {
        cmd.arg("-v").arg(v);
    }
    let _ = cmd.arg(text).status().await;
}

#[cfg(test)]
mod tests {
    use super::config::SayMode;
    use super::speech_parts;

    #[test]
    fn news_mode_speaks_body_only() {
        let parts = speech_parts("hello", &None, SayMode::News);
        assert_eq!(parts, vec!["hello".to_string()]);
    }

    #[test]
    fn analysis_mode_speaks_analysis_only() {
        let parts = speech_parts("hello", &Some("dip".into()), SayMode::Analysis);
        assert_eq!(parts, vec!["dip".to_string()]);
    }

    #[test]
    fn analysis_mode_without_analysis_enqueues_nothing() {
        let parts = speech_parts("hello", &None, SayMode::Analysis);
        assert!(parts.is_empty());
    }

    #[test]
    fn both_mode_body_then_analysis() {
        let parts = speech_parts("hello", &Some("dip".into()), SayMode::Both);
        assert_eq!(parts, vec!["hello".to_string(), "分析：dip".to_string()]);
    }

    #[test]
    fn both_mode_without_analysis_speaks_body_only() {
        let parts = speech_parts("hello", &None, SayMode::Both);
        assert_eq!(parts, vec!["hello".to_string()]);
    }
}
