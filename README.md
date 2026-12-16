# adaq-news

> 中文文档 / Chinese: [README.zh-CN.md](README.zh-CN.md)

A news-acquisition library for the adaq quant platform, plus a macOS text-to-speech CLI.

- **Library `adaq_news`**: async financial-news fetching (Eastmoney is among the default live sources; Cailianpress is kept in the code but not polled by default in v1; English sources FinancialJuice / Google News / Yahoo Finance are also included). Cross-platform, no macOS dependency — publishable to crates.io for the adaq quant program to consume.
- **CLI `adaq-news`**: monitors news sources in real time, prints to the terminal, and speaks them via macOS `say`; English sources can be translated to Chinese and scored for market impact.

> Scope: this repo only **fetches and scrubs** news. Sentiment/market analysis is an upstream concern (the adaq quant program) that consumes `NewsItem.content`. The CLI's built-in "analysis" is an optional local-LLM enhancement and is not part of the library.

## Build

```bash
cargo build --release
```

Requires a Rust edition 2024 toolchain (rustc 1.85+).

## CLI usage

```bash
adaq-news                 # default: Eastmoney + FinancialJuice + Sina 7x24, display + TTS
adaq-news live            # same as above (default subcommand)
adaq-news em              # Eastmoney only
adaq-news fj              # FinancialJuice only (English source)
adaq-news gn              # Google News finance search only (English, reliable backup)
adaq-news yahoo           # Yahoo Finance only (English, best-effort, may be Cloudflare-blocked)
adaq-news en              # both English sources (FinancialJuice + Google News)
adaq-news jin10           # Jin10 (金十数据) Chinese flash feed only
adaq-news sina            # Sina Finance 7x24 (新浪财经 7x24) Chinese flash feed only
adaq-news ths             # Tonghuashun (同花顺) Chinese flash feed only
adaq-news cls             # Cailianpress only (endpoint currently dead; skips and warns once)
adaq-news once            # fetch once and exit (no loop)
adaq-news tui             # launch the interactive TUI (economic calendar + news, multi-language)
```

English sources (`financialjuice` / `google` / `yahoo`) are translated to Simplified Chinese before display/speech (see below), then spoken via `say`.

The live and once presets and the Chinese TUI default to Eastmoney, FinancialJuice and Sina 7x24 for linked articles, English macro coverage and Chinese flash news. The English TUI defaults to FinancialJuice and Google News. Saved selections take priority. Press `f` then `d` to preview the bilingual preset. Enter saves and Esc cancels, keeping your calendar selection. For the previous six-feed coverage in the TUI, also select Jin10, Tonghuashun and Google News.

### Global flags (place before the subcommand)

| Flag                         | Description                                                                  | Default                                                |
| ---------------------------- | ---------------------------------------------------------------------------- | ------------------------------------------------------ |
| `--config <PATH>`            | Path to the TOML config file                                                 | `./adaq-news.toml` (generated on first run if missing) |
| `--reset-config`             | Regenerate the default config and exit (asks before overwriting)             | —                                                      |
| `--no-speech`                | Disable TTS; display only                                                    | off                                                    |
| `--no-analysis`              | Disable AI market-impact analysis                                            | off                                                    |
| `--force-translate`          | Force translation of English news even when analysis is on                   | off                                                    |
| `--language <LANG>`          | Output language for translate/analysis prompts (e.g. `简体中文` / `English`) | `简体中文`                                             |
| `--general-backend <NAME>`   | Backend for both translation and analysis                                    | `ollama`                                               |
| `--translate-backend <NAME>` | Backend for translation only (unless --general-backend is set)                             | general                                                |
| `--analysis-backend <NAME>`  | Backend for analysis only (unless --general-backend is set)                                | general                                                |
| `--say-mode <MODE>`          | What to speak: `both` / `news` / `analysis`                                  | `analysis`                                             |
| `--rate <RATE>`              | macOS `say` speech rate (words/min)                                          | `380`                                                  |
| `--voice <VOICE>`            | macOS `say` voice, e.g. `Ting-Ting`                                          | system default                                         |
| `--backfill <MIN>`           | Backfill window in minutes (announce items this old at startup)              | `0`                                                    |
| `--interval <SEC>`           | Poll interval in seconds, applied to all sources                             | `15`                                                   |
| `--calendar`                 | Print the economic-calendar window, then exit (no news monitor)              | off                                                    |
| `--calendar-source <NAME>`   | Economic calendar source: `investing` / `wallstreetcn` (alias `wscn`)        | `investing`                                            |

Examples:

```bash
adaq-news                            # default rate 380, speaks (Chinese + English sources)
adaq-news fj                         # listen to FinancialJuice English live finance only
adaq-news gn                         # listen to Google News English finance only
adaq-news en --no-speech             # show Chinese translations of both English sources, no sound
adaq-news --voice Ting-Ting fj       # speak FJ with the named Chinese voice
adaq-news --rate 250                 # slower speech
adaq-news --rate 500 --no-speech     # faster, display only
adaq-news --backfill 30 once         # fetch the last 30 minutes of news then exit
adaq-news --no-analysis --say-mode news   # speak the original text only (no analysis)
adaq-news --calendar                       # print the economic-calendar window and exit
adaq-news --calendar --calendar-source wallstreetcn   # same, forcing the Wall Street CN source
```

## Structured output and diagnostics

~~~sh
adaq-news once --backfill 60 --format json
adaq-news live --format jsonl
adaq-news --calendar --format json
adaq-news doctor
~~~

- Set `format` in `[run]` or override it on the command line. `json` emits an array for `once` or calendar only. `jsonl` emits one record per line and supports live streams. Backfill defaults to zero, which excludes news published before startup.
- Each news record contains source, id, title, content, url, published_at and received_at. Times use RFC 3339 UTC. Missing values are `null`. Identify items by source and ID together. Structured output keeps each feed's records, skips models, speech and banners, and sends diagnostics to stderr. A one-shot fetch exits nonzero if every source fails.
- Text and TUI views collapse cross-feed repeats within five minutes over a 500-item window. Only whitespace is normalized. Numbers, signs and case remain significant. The TUI detail pane lists additional sources.
- `doctor` contacts all registered feeds and both calendar providers and sends a potentially billable `ping` to configured models. It exits nonzero for an empty or failed feed or calendar, or an unavailable model.

## Economic calendar

Text mode prints a **past-week economic-calendar** banner (past `calendar.days`, default 7). Two sources are supported:

- **`investing`** (default) — Investing.com economic calendar. The endpoint sits behind Cloudflare; if it fails, the CLI **auto-falls back** to Wall Street CN and prints a one-line notice.
- **`wallstreetcn`** (alias `wscn`) — Wall Street CN macro data calendar (plain HTTPS, no challenge page).

Use `--calendar` (or the `tui` subcommand) to show the calendar without starting the news monitor. Columns: time, region, event, importance (1–3), actual / forecast / previous.

```bash
adaq-news                         # startup banner: past 7 days of calendar events, then news monitor
adaq-news --calendar              # calendar only, then exit
adaq-news --calendar-source wscn  # force Wall Street CN
```

## TUI app

`adaq-news tui` launches an interactive terminal UI (ratatui + crossterm):

- Switch between Home, News and Calendar. Press `l` to change the interface language, `f` to select and save providers, and `H` to see latency, last success and cumulative errors.
- The TUI includes the next 24 hours of calendar events. A countdown highlights the nearest unreleased event with importance 3 or higher. Visual alerts change color at 30, 15, 5 and 1 minute before release.
- Press `p` to pause or resume automatic refreshes. Manual refreshes respect provider floors and rate limits. Use `adaq-news tui --backfill 1440` to include available stories from the past 24 hours.
- **Hotkeys** — `h` help, `r` refresh, `a`/`t`/`s` toggle analysis/translate/speech (mirrors the `[general]` config switches), `n` cycle the news data source, `c` cycle the calendar data source, `Tab`/←/→ switch tab, `j`/`k`/↑/↓ or `PgUp`/`PgDn`/`g`/`G` scroll, `Enter`/`Space` speak the selection, `q`/`Esc` quit.

The TUI reads the same `[calendar]` / `[run]` / `[general]` config and CLI overrides as the rest of the CLI.

## Translation & analysis (CLI only, not the library)

English items are translated to Simplified Chinese before display/speech, and can be scored for market impact. Both go through a configured LLM backend that speaks the **OpenAI-compatible** or **Anthropic-compatible** API:

- Built-in backend `ollama`: `http://localhost:11434/v1/chat/completions`, model `kaelri/hy-mt2:1.8b`.
- Built-in backend `lmstudio`: `http://localhost:1234/v1/chat/completions`, model `lmstudio-model` (set the model you loaded under `[llm.lmstudio]`).
- Any custom OpenAI/Anthropic-compatible endpoint can be defined under `[llm.<name>]` (`compatibility` / `url` / `model` / `api_key`).
- Backend resolution order: `--general-backend` > task-specific CLI flag > `[models].general` > task-specific config > built-in `ollama`.
- English translation policy: translated only when analysis is off, or when `--force-translate` is set; with analysis on, the original English is analyzed directly (no "translate just to analyze").
- Failure fallback: a failed translate/analyze call never aborts — translation keeps the original English, analysis is skipped (not spoken).

> Translation/analysis live only in the CLI (binary-local `src/llm/` module); the `adaq_news` library stays a pure fetch layer.

### Configuration file

On first run a default `adaq-news.toml` is written if absent; `--reset-config` regenerates it. Full schema:

```toml
[general]
no_speech = false
no_analysis = false
force_translate = false

[language]
output = "简体中文"          # prompt output language

[run]
mode = "live"              # live / cls / em / fj / gn / yahoo / en / jin10 / sina / ths / once
backfill = 0               # minutes
interval = 15              # seconds

[calendar]
source = "investing"       # investing / wallstreetcn (alias wscn); investing auto-falls back to wallstreetcn on failure
days = 7                   # look-back window in days (startup banner shows the past `days`)

[tui]
default_language = "en"    # en / zh — TUI startup language
default_tab = "calendar"   # calendar / news — which tab opens first

[tts]
say_mode = "analysis"      # both / news / analysis
rate = 380
voice = ""                 # empty = system default voice

[models]
general = "ollama"         # shared by translate + analysis; or set translate / analysis separately

[llm.ollama]
compatibility = "openai"
url = "http://localhost:11434/v1/chat/completions"
model = "kaelri/hy-mt2:1.8b"

[llm.my-anthropic]         # any custom endpoint
compatibility = "anthropic"
url = "https://api.anthropic.com/v1/messages"
model = "claude-x"
api_key = "sk-..."

[prompts]
translate = "翻译成{language}:{text}"
analysis = "分析新闻，用{language}精简回复其对股市的影响:{text}"
```

`{language}` is replaced at resolve time with `[language].output`; `{text}` is replaced with the news body. Falls back to the built-in prompts when unset.

## Using as a library (for the adaq quant program)

```rust
use adaq_news::{Eastmoney, Poller};
use std::time::Duration;

#[tokio::main]
async fn main() {
    let mut poller = Poller::new()
        .backfill(0)
        .with_source(Box::new(Eastmoney), Duration::from_secs(10));

    // single sweep
    for item in poller.poll_once().await {
        println!("{}: {}", item.source, item.content);
        // -> hand off to the sentiment layer
    }

    // or poll forever, one handler per new item
    poller
        .run(|item| println!("{}: {}", item.source, item.content))
        .await;
}
```

Core types:

- `NewsSource` — the news-source trait; add a source with a single `impl`.
- `NewsItem` — a normalized news item (`id` / `source` / `content` / `title` / `timestamp` / `url`).
- `Cursor` — an opaque per-source "how far we've read" marker: `Latest` when there is
  no position yet, `Resume(token)` afterwards. Owned by the `Poller`.
- `Poller` — drives sources on an interval and yields only items newer than the cursor and inside the backfill window.
- `CalendarSource` — economic-calendar source enum (`Investing` / `Wallstreetcn`); `CalendarSource::fetch(start, end)` fetches a single provider (sorted by time), and `CalendarSource::fetch_with_fallback(start, end)` applies the Investing→Wallstreetcn fallback and returns `CalendarFetch { events, served, fell_back }`. `Investing` auto-falls back to `Wallstreetcn` on failure.
- `CalendarEvent` — a normalized calendar event (`time` / `country` / `currency` / `importance` 1–3 / `title` / `actual` / `forecast` / `previous` / `source`).

## Known issues

- **Cailianpress (CLS) endpoint is dead**: the old `cls.cn/nodeapi/updateTelegraphList` returns an app-level 404 as of 2026 (API redone, seems to need signed requests). `sources/cailianpress.rs` stays in the code and the `cls` subcommand still works, ready to be wired back once the endpoint is fixed. The live preset excludes CLS.
- **Yahoo Finance** returned HTTP 404 during testing. Yahoo and CLS remain manually selectable and are skipped in the quick cycle.
- **FinancialJuice may be rate-limited**: FJ has anti-scraping; rapid requests temporarily return a challenge page (no items fetched, warned once). The minimum polling interval for this feed is 60 seconds; wait a bit after heavy testing.
- **Investing.com calendar sits behind Cloudflare**: the calendar endpoint occasionally returns a challenge page. The CLI's compiled `reqwest` TLS fingerprint usually passes where `curl` is blocked, but when it fails the calendar **auto-falls back** to Wall Street CN and prints a one-line notice (no crash). `wallstreetcn` is the reliable fallback source.

## Docs

- Changelog: [`CHANGELOG.md`](CHANGELOG.md) (中文: [`CHANGELOG.zh-CN.md`](CHANGELOG.zh-CN.md))
- Domain terms & boundaries: `CONTEXT.md`
- Architecture decisions (async runtime, etc.): `docs/adr/`

## License

Apache-2.0
