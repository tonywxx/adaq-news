//! adaq-news CLI — live financial news reader with macOS `say` TTS.
//!
//! The binary depends only on the `adaq_news` library for fetching; TTS and
//! display formatting live here so the library stays platform-agnostic.

use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use adaq_news::model::NewsItem;
use adaq_news::sources::registry::{is_english, sources_for_mode};
use adaq_news::{CalendarEvent, CalendarSource, Poller, RunMode};
use chrono::{DateTime, Duration as ChronoDuration, Local, Utc};
use clap::{Parser, Subcommand};
use reqwest::Client;
use tokio::sync::{Notify, mpsc};

mod cli_config;
mod llm;
mod tui;

use cli_config::SayMode;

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

    /// Print the past-week economic calendar and exit (no news loop)
    #[arg(long, global = true)]
    calendar: bool,

    /// Economic-calendar source: investing (default) or wallstreetcn
    #[arg(long, global = true)]
    calendar_source: Option<String>,

    #[command(subcommand)]
    cmd: Option<Commands>,
}

#[derive(Clone, Subcommand)]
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
    /// Jin10 (金十数据) only
    Jin10,
    /// Sina Finance 7x24 (新浪财经 7x24) only
    Sina,
    /// Tonghuashun (同花顺) only
    Ths,
    /// Interactive TUI app (calendar + news)
    Tui,
    /// Fetch once and exit (no loop)
    Once,
}

/// Map a CLI subcommand to its config `RunMode` (used as a CLI override).
fn commands_to_runmode(cmd: Option<Commands>) -> Option<RunMode> {
    cmd.map(|c| match c {
        Commands::Live => RunMode::Live,
        Commands::Cls => RunMode::Cls,
        Commands::Em => RunMode::Em,
        Commands::Fj => RunMode::Fj,
        Commands::Gn => RunMode::Gn,
        Commands::Yahoo => RunMode::Yahoo,
        Commands::En => RunMode::En,
        Commands::Jin10 => RunMode::Jin10,
        Commands::Sina => RunMode::Sina,
        Commands::Ths => RunMode::Tonghuashun,
        // The TUI has no RunMode; it runs the whole app in the terminal.
        Commands::Tui => RunMode::Live,
        Commands::Once => RunMode::Once,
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
        if let Err(e) = cli_config::write_default_config(&config_path) {
            eprintln!("错误：无法写入默认配置 {config_path}：{e}");
            std::process::exit(1);
        }
        println!("已生成默认配置文件 / Default config written: {config_path}");
        println!("（可编辑后重跑；程序退出 / edit it, then rerun; the program now exits）");
        return;
    }

    // First run: if the config file is missing, generate it with defaults.
    if !Path::new(&config_path).exists() {
        if let Err(e) = cli_config::write_default_config(&config_path) {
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
    let cfg = cli_config::load(Some(&config_path));
    let overrides = cli_config::CliOverrides {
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
        mode: commands_to_runmode(cli.cmd.clone()),
        calendar_source: cli
            .calendar_source
            .as_deref()
            .and_then(CalendarSource::parse),
    };
    let rc = cli_config::resolve(&cfg, &overrides);

    let interval = Duration::from_secs(rc.interval);
    let http = Client::new();

    // Interactive TUI mode: takes over the terminal with its own calendar and
    // news views, so the startup banner and the news loop below do not run.
    if matches!(cli.cmd, Some(Commands::Tui)) {
        let rc_for_tui = rc.clone();
        let config_path_for_tui = config_path.clone();
        match tokio::task::spawn_blocking(move || tui::run(&rc_for_tui, &config_path_for_tui)).await
        {
            Ok(Ok(())) => return,
            Ok(Err(e)) => {
                eprintln!("错误：TUI 退出异常：{e}");
                std::process::exit(1);
            }
            Err(e) => {
                eprintln!("错误：TUI 任务失败：{e}");
                std::process::exit(1);
            }
        }
    }

    // Economic calendar: print the past week's events at startup. With
    // `--calendar` this is the whole job (exit after); otherwise it is a
    // non-fatal banner before the news loop.
    let end = Utc::now();
    let start = end - ChronoDuration::days(rc.calendar_days as i64);
    let calendar_result = show_calendar(rc.calendar_source, start, end).await;
    if cli.calendar {
        if let Err(msg) = calendar_result {
            eprintln!("错误：获取财经日历失败：{msg}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(msg) = calendar_result {
        eprintln!("警告：获取财经日历失败（不影响新闻监控）：{msg}");
    }

    // Register the sources for the resolved run mode. The poller owns the cursor,
    // and the registry raises each source's interval to its floor. FinancialJuice
    // sits behind Cloudflare (throttled to ~1 req/min), so its floor keeps us from
    // hammering the 429 wall even when --interval is smaller.
    let mut poller = Poller::new()
        .backfill(rc.backfill)
        .on_error(|id, err| eprintln!("[{id}] fetch error: {err}"));
    for (source, src_interval) in sources_for_mode(rc.mode, interval) {
        poller = poller.with_source(source, src_interval);
    }

    // TTS is serialized by `say` itself (one background worker per process),
    // so a burst of news queues up and speaks one at a time. `present` calls
    // `say` directly; `say_wait` drains the queue on exit.
    match rc.mode {
        RunMode::Once => {
            for item in poller.poll_once().await {
                present(&http, &item, &rc).await;
            }
            // Let queued speech finish before exiting.
            say_wait().await;
        }
        _ => {
            println!("Listening for live financial news… (Ctrl-C to quit)");
            let rc_for_loop = rc.clone();
            poller
                .run(move |item| {
                    let http = http.clone();
                    let rc = rc_for_loop.clone();
                    tokio::spawn(async move {
                        present(&http, &item, &rc).await;
                    });
                })
                .await;
            // On shutdown, drain the speech queue so any queued news is spoken.
            say_wait().await;
        }
    }
}

/// Fetch and print the calendar events in `[start, end]`. The Investing→
/// Wallstreetcn fallback is owned by [`CalendarSource::fetch_with_fallback`],
/// so this only picks up the result and surfaces when a fallback happened.
async fn show_calendar(
    source: CalendarSource,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Result<(), String> {
    match source.fetch_with_fallback(start, end).await {
        Ok(fetch) => {
            if fetch.fell_back {
                eprintln!(
                    "[calendar] Investing.com 被拦截，已回退 华尔街见闻 / blocked; fell back to Wallstreetcn."
                );
            }
            print_calendar(&fetch.events, fetch.served, (end - start).num_days());
            Ok(())
        }
        Err(msg) => Err(msg),
    }
}

/// Render the fetched events as a compact per-line listing, oldest first.
fn print_calendar(events: &[CalendarEvent], source: CalendarSource, days: i64) {
    println!(
        "─── 财经日历 · 近 {days} 天 · {} ───",
        source.display_name()
    );
    for ev in events {
        let t = ev.time.with_timezone(&Local);
        let region = if ev.country.is_empty() {
            &ev.currency
        } else {
            &ev.country
        };
        let mut line = format!(
            "{} {} · {} {}",
            t.format("%m-%d %H:%M"),
            region,
            ev.title,
            "★".repeat(ev.importance as usize)
        );
        if let Some(a) = &ev.actual {
            line.push_str(&format!(" 实际 {a}"));
        }
        if let Some(f) = &ev.forecast {
            line.push_str(&format!(" 预测 {f}"));
        }
        if let Some(p) = &ev.previous {
            line.push_str(&format!(" 前值 {p}"));
        }
        println!("{line}");
    }
    println!("── 共 {} 条 ──", events.len());
}

async fn present(http: &Client, item: &NewsItem, rc: &cli_config::RuntimeConfig) {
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
    let do_translate = cli_config::should_translate(is_english, analyze_on, rc.force_translate);

    // Show the original text, and for English sources append a Chinese
    // translation below it. The translation (or original for non-English
    // sources) is what gets spoken.
    let content = item.content.clone();
    let translation = if do_translate {
        Some(llm::translate(http, &content, &mc.translate_backend, &mc.translate_prompt).await)
    } else {
        None
    };
    // Analyze the text that will actually be spoken (translation for English
    // sources, original for Chinese ones). `None` => backend unavailable, skip.
    let spoke = translation.as_deref().unwrap_or(&content);
    let analysis = if analyze_on {
        llm::analyze(http, spoke, &mc.analysis_backend, &mc.analysis_prompt).await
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

    // Enqueue for speech. `say` serializes internally, so a burst of items
    // plays one at a time rather than overlapping. `say_mode` picks the parts.
    if !rc.no_speech {
        // When analysis is absent (disabled or backend unavailable) there is
        // nothing to read under `Analysis`/`Both`, so fall back to the news
        // content instead of going silent.
        let parts = if analysis.is_none() {
            vec![spoke.to_string()]
        } else {
            speech_parts(spoke, &analysis, say_mode)
        };
        for part in parts {
            say(&part, rc.rate, &rc.voice);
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

/// A single queued TTS request.
struct SpeechMsg {
    text: String,
    rate: u32,
    voice: Option<String>,
}

/// Process-wide speech queue. Every `say` pushes a request here; one background
/// worker drains them and runs a single macOS `say` at a time, so a burst of
/// news (the TUI startup, a live backlog) speaks sequentially instead of
/// overlapping — no matter how many places call `say`. The worker is spawned
/// lazily on first use and lives for the whole process.
static SPEECH_TX: OnceLock<mpsc::UnboundedSender<SpeechMsg>> = OnceLock::new();
/// Requests queued + in flight, so `say_wait` can block until the queue drains.
static SPEECH_OUTSTANDING: OnceLock<AtomicUsize> = OnceLock::new();
/// Wakes `say_wait` the moment the queue goes idle.
static SPEECH_IDLE: OnceLock<Notify> = OnceLock::new();
/// Wakes the worker to abort an in-flight `say` when `say_stop` is called.
static SPEECH_STOP: OnceLock<Notify> = OnceLock::new();
/// When set, the worker discards queued items instead of speaking them.
static SPEECH_STOPPED: OnceLock<AtomicBool> = OnceLock::new();

/// Lazily start the speech worker and return its sender.
fn speech_tx() -> &'static mpsc::UnboundedSender<SpeechMsg> {
    SPEECH_TX.get_or_init(|| {
        let (tx, mut rx) = mpsc::unbounded_channel::<SpeechMsg>();
        SPEECH_OUTSTANDING.get_or_init(|| AtomicUsize::new(0));
        SPEECH_IDLE.get_or_init(Notify::new);
        SPEECH_STOP.get_or_init(Notify::new);
        SPEECH_STOPPED.get_or_init(|| AtomicBool::new(false));
        // Spawn on the current tokio runtime (CLI and TUI both run one).
        let handle = tokio::runtime::Handle::current();
        handle.spawn(async move {
            let stop = SPEECH_STOP.get().unwrap();
            while let Some(msg) = rx.recv().await {
                // Once stopped, drop queued items without speaking them.
                if SPEECH_STOPPED.get().unwrap().load(Ordering::SeqCst) {
                    let outstanding = SPEECH_OUTSTANDING.get().unwrap();
                    if outstanding.fetch_sub(1, Ordering::SeqCst) == 1 {
                        SPEECH_IDLE.get().unwrap().notify_one();
                    }
                    continue;
                }
                say_now(&msg.text, msg.rate, &msg.voice, stop).await;
                let outstanding = SPEECH_OUTSTANDING.get().unwrap();
                if outstanding.fetch_sub(1, Ordering::SeqCst) == 1 {
                    SPEECH_IDLE.get().unwrap().notify_one();
                }
            }
        });
        tx
    })
}

/// Speak `text` via the macOS `say` command, queued so every call plays
/// one-at-a-time (no overlapping audio regardless of call site). No-op off
/// macOS or for empty text. Returns immediately; playback happens in the
/// background worker. Rate/voice are per-call so each caller keeps its settings.
pub fn say(text: &str, rate: u32, voice: &Option<String>) {
    if text.is_empty() {
        return;
    }
    SPEECH_OUTSTANDING
        .get_or_init(|| AtomicUsize::new(0))
        .fetch_add(1, Ordering::SeqCst);
    let _ = speech_tx().send(SpeechMsg {
        text: text.to_string(),
        rate,
        voice: voice.clone(),
    });
}

/// Block until the speech queue is empty and any in-flight `say` has finished.
/// Used on CLI exit so queued news is spoken before the process returns.
pub async fn say_wait() {
    let (Some(outstanding), Some(idle)) = (SPEECH_OUTSTANDING.get(), SPEECH_IDLE.get()) else {
        return;
    };
    loop {
        if outstanding.load(Ordering::SeqCst) == 0 {
            return;
        }
        idle.notified().await;
    }
}

/// Stop speech immediately: kill any in-flight `say` process and discard
/// everything still queued, then wait for the worker to go idle. Used on TUI
/// quit so leaving the app doesn't keep reading news aloud.
pub async fn say_stop() {
    if let Some(stopped) = SPEECH_STOPPED.get() {
        stopped.store(true, Ordering::SeqCst);
    }
    // Wake the worker: kill the in-flight say and start discarding the queue.
    if let Some(stop) = SPEECH_STOP.get() {
        stop.notify_one();
    }
    say_wait().await;
}

/// Actually run the macOS `say` command at `rate` words/min. No-op (and
/// non-fatal) off macOS. Aborts and kills the child if `stop` fires mid-speech,
/// so callers can cut speech off (e.g. on TUI quit).
async fn say_now(text: &str, rate: u32, voice: &Option<String>, stop: &Notify) {
    let mut cmd = tokio::process::Command::new("say");
    cmd.arg("-r").arg(rate.to_string());
    if let Some(v) = voice {
        cmd.arg("-v").arg(v);
    }
    let mut child = match cmd.arg(text).spawn() {
        Ok(c) => c,
        Err(_) => return,
    };
    tokio::select! {
        res = child.wait() => { let _ = res; },
        _ = stop.notified() => {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::cli_config::SayMode;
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
