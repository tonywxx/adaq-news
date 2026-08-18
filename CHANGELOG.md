# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- **Poller fetches due sources concurrently.** `Poller::poll_once` and `Poller::run`
  now drive due sources through a `FuturesUnordered` instead of awaiting them one
  after another, honoring ADR-0001's "poll concurrently" decision. A slow source
  (e.g. FinancialJuice backing off 30–90s) no longer stalls the rest of the batch.
  Public interface unchanged.
- **`NewsSource` interface no longer leaks `reqwest::Client`.** `fetch(&self, since)`
  drops the transport parameter; sources construct their own client via
  `http::shared_client()`. Mock sources in tests no longer need to accept an unused
  client.
- **Library config split from CLI config.** The library's `config` module was
  removed; `RunMode` moved into `sources/registry.rs`. TTS/LLM settings
  (`SayMode`, `Backend`, prompts, resolution) moved to the binary's new
  `src/cli_config.rs`. The published library no longer carries CLI-only concerns,
  matching CONTEXT.md's "fetch layer only" boundary.
- **`RssSource` adapter collapses the shallow RSS sources.** `google_news.rs` and
  `yahoofinance.rs` were pure pass-throughs; they are replaced by a data-driven
  `RssSource` (endpoint/referer/id), instantiated from registry rows. Adding an RSS
  feed is now one registry row, not a new module.
- **FinancialJuice fallback goes through the `NewsSource` seam.** The X-scraper is
  now an `XFinancialJuice` adapter; the throttled-feed fallback is a plain adapter
  swap (`fetch_with_fallback`), unit-testable without a network.
- **Library no longer prints.** Poller warnings are routed through an optional
  `Poller::on_error` callback (the CLI wires it to stderr); all library `eprintln!`
  calls were removed.
- **New Chinese flash sources: Jin10, Sina 7x24, and Tonghuashun.** `jin10`
  scrapes `jin10.com/flash_newest.js` (JSONP, Beijing-time cursor); `sina` reads
  the Sina 7x24 feed (`zhibo_id=152`); `ths` reads the Tonghuashun realtime
  feed (`news.10jqka.com.cn`, unix-second cursor). All three are added to the
  default `live`/`once` source set and have their own CLI subcommands.

### Added

- **Economic calendar.** New `adaq_news::calendar` module with `CalendarEvent`
  and `CalendarSource` (`Investing` / `Wallstreetcn`). Investing.com sits behind
  Cloudflare and **auto-falls back** to Wall Street CN on failure (one-line
  notice, no crash). CLI gains `--calendar` (print the past-week window and
  exit) and `--calendar-source <investing|wallstreetcn>` plus a `[calendar]`
  config section (`source`, `days`). Every launch prints a past-week calendar
  banner before any news output.
- **Interactive TUI (`adaq-news tui`).** A ratatui + crossterm app with a
  *Calendar* tab (same past-week feed) and a *News* tab (source list + detail
  pane with translation/analysis). Multi-language (English default, `l` to
  toggle EN/中文; `h` help, `r` refresh), runtime toggles for
  analysis/translate/speech (`a`/`t`/`s`), and source switching (`n` news,
  `c` calendar). The language toggle also drives the data sources: **English →
  English news sources + Investing.com calendar; Chinese → all news sources +
  Wall Street CN calendar** (still overridable with `n` / `c`). TUI startup
  settings are configurable via a new `[tui]` config section
  (`default_language`, `default_tab`). Reads the same `[calendar]` / `[run]` /
  `[general]` config and CLI overrides as the rest of the CLI.
- `sources/jin10.rs`, `sources/sina7x24.rs`, `sources/tonghuashun.rs` with
  httptest coverage.
- `util::parse_beijing_time` for the `YYYY-MM-DD HH:MM:SS` +08:00 timestamps.
- `scrub::extract_trailing_ascii_paren` for half-width `(…)` attribution
  (Tonghuashun mixes both bracket widths).

### Fixed

- `strip_dateline` callers passed the suffix with the consumed `日` character
  (`"日电，"` / `"日讯，"`), so the dateline was never stripped. Callers now pass
  the suffix without `日` (`"电，"` / `"讯，"`); Jin10 strips HTML before the
  dateline because its bodies carry inline tags.

### Removed

- `src/config.rs` (library config module)
- `src/sources/google_news.rs`, `src/sources/yahoofinance.rs` (shallow wrappers)

### Tests

- Added: FinancialJuice fallback-through-the-seam tests; config tests moved
  with the module to `src/cli_config.rs`.
- Added: httptest coverage for `rss::fetch_rss`, `eastmoney`, `cailianpress`,
  `jin10`, `sina7x24`, `tonghuashun` (parse + cursor dedup + rate-limit/WAF
  classification); unit tests for `dedup::keep_newer`, `scrub::*`,
  `registry::{sources_for_mode, is_english}`; a poller concurrency regression
  test (slow source does not stall the batch).
- 34 → 65 tests, `cargo clippy --all-targets` clean, `cargo fmt --check` clean.

## [0.1.0] - 2026-08-17

### Added

- Async financial-news library (`Poller` / `NewsSource` / `NewsItem` / `Cursor`)
  and macOS TTS CLI.
- Sources: Cailianpress, Eastmoney, FinancialJuice (RSS + X fallback), Google News,
  Yahoo Finance.
- TOML config with CLI overrides; translation & market-impact analysis via
  OpenAI-/Anthropic-compatible LLM backends.
- ADR-0001 (async runtime), CONTEXT.md domain glossary, CI and release workflows.

## Next steps

Planned work, ordered by value. Not yet committed as issues.

### Regression tests (done)

- ~~httptest HTTP mock tests for `rss::fetch_rss`, `eastmoney`, `cailianpress`~~ — done.
- ~~Unit tests for `dedup::keep_newer`, `scrub::*`, `registry::{sources_for_mode, is_english}`~~ — done.
- ~~Concurrency regression test (slow source does not stall the batch)~~ — done.

### Follow-up refactors

- ~~`cli_config.rs` still mixes SayMode / Backend / TOML schema — split by concern if
  it grows~~ — done; `Backend`/`ApiCompatibility`/prompt rendering moved to the binary-local `src/llm/` module.
- `RssSource` and `FinancialJuice` both wrap `rss::fetch_rss`; if a third retry
  policy appears, extract a shared rate-limit retry wrapper.
- Wire Cailianpress back into default polling once its endpoint is fixed (domain
  boundary in CONTEXT.md).
- Jin10 bodies mix translated English and Chinese items (the feed includes both);
  consider filtering by language if that is undesired.

---

> 中文版：[CHANGELOG.zh-CN.md](CHANGELOG.zh-CN.md)
