## [Unreleased]

### Changed

- **Default news selection.** Live, Once and the Chinese TUI now use Eastmoney, FinancialJuice and Sina 7x24. In the source picker, press `d` to preview this selection and Enter to save. Existing saved sources and calendar choices remain in effect.
- Investing calendar queries now follow pagination cursors to include recent and upcoming releases beyond the first page.
- **One fetch seam for every HTTP read.** `sources/http.rs` and `sources/pipeline.rs`
  are replaced by `sources/fetch.rs`, which now owns the request headers, the client
  timeouts, the `Retry-After` parsing, the anti-bot-body check, and rate-limit retry.
  Previously the RSS sources mapped 429/503 to `RateLimited` while the Chinese flash
  sources and the calendar mapped it to `UpstreamStatus` (or ignored status entirely),
  and three different HTTP clients carried three different timeouts — including one
  with none. The calendar reads through the same seam as the news sources.
- **The three Chinese flash sources collapse into one adapter.** `sina7x24.rs`,
  `jin10.rs` and `tonghuashun.rs` are replaced by `sources/flash.rs`: a `FlashSpec`
  row (endpoint, item path, field mapping, scrub recipe) plus one `FlashFeed`
  implementation, the shape `RssSource` already used. Their ~150 lines of identical
  boilerplate, five copies of the WAF guard, and five cursor-decode sites are gone;
  identity and presentation come from the registry row, so a source's id is written
  once.
- **`SourceSpec` is data.** `build: fn() -> Box<dyn NewsSource>` becomes a `Feed`
  enum, and the three-letter tag and colour the TUI renders join the table
  (`registry::source_tag`), replacing two lookup tables in `tui/draw.rs` and eight
  `build_*` wrappers.
- **`Cursor` says what it means.** It is now `Cursor::Latest | Cursor::Resume(token)`
  instead of a `String` whose empty value was documented to mean "start at the newest"
  while five of six sources decoded it to the unix epoch. The dedup bound and the
  backfill window now have one owner each (`dedup::keep_newer`, `Poller`).
- **`NewsError` no longer names its transport.** `Http(String, reqwest::Error)`
  carries a message string, so `reqwest` is out of the public interface — which
  `NewsSource`'s own docs had already promised.
- **`Poller`'s observers are consistent.** `on_progress` received a display name while
  `on_error` received an id; both now receive the id and callers resolve labels
  through the registry.
- **Eastmoney timestamps are read as Beijing time.** `showtime` was parsed as UTC,
  shifting every Eastmoney item eight hours early relative to the other Chinese feeds,
  which read the same format as Beijing wall-clock.
- **The TUI is a reducer.** `TuiEvent` → `App::reduce` → `Vec<Command>`; speaking,
  writing the config, and spawning background work happen in `perform`, not inside a
  key handler. The picker, the news list, the calendar table, and the detail pane move
  into `tui/{picker,news_store,calendar_store,detail_store}.rs` as internal slices with
  their own tests. `news_mode` is now `Option<RunMode>`: a hand-picked source set no
  longer leaves `n` resuming from a preset the user was never on. The four store modules
  that were sitting unwired are these slices now, and the picker's cursor clamps like
  every other list instead of wrapping. `draw` now takes `&App`: the renderer lays out
  a copy of each list's cursor, which is equivalent here because the selection is the
  only thing that moves the viewport.
- **`cli_config::resolve` is a function, not an exit.** It returns `Result`, and the
  CLI decides to print and exit(2) at the top of `main`. Every schema section is
  destructured, so adding a config key is a compile error until `resolve` says how it
  resolves — previously a field could be added to `[general]`, parse fine, and be
  never read.
- **One calendar provider per concept.** `[tui].calendar_source` used to be an
  independent key that silently outranked `[calendar].source`, so setting the latter
  changed the CLI and not the TUI. Precedence is now ranked in `resolve`: the picker's
  memory, then `--calendar-source` / `[calendar].source`, then the startup language.
- **The economic calendar retries a throttle before falling back.** A 429/503 now
  gets one more attempt at the same provider, waiting by `Retry-After` but capped at
  3s — previously it fell through to Wallstreetcn on the first throttle. The retry
  helper is shared with the news sources, and takes the backoff as a function because
  a background poll can honour a long `Retry-After` while a startup banner cannot.
- **`CliOverrides` is the clap argument set.** `Cli` flattens it instead of
  mirroring its 14 fields, so the 19-line hand-written `Cli → CliOverrides` copy is
  gone and a flag can no longer drift from the value the resolver reads. Presence
  flags are plain `bool`s; `resolve` treats `false` as "not given" so the config
  file still wins. Adding an option is now one field in `CliOverrides` plus one key
  in a `[section]`, and `resolve`'s exhaustive destructuring makes skipping either a
  compile error.
- **`--calendar-source` rejects an unknown provider.** It was an `Option<String>`
  parsed with `and_then`, so `--calendar-source bogus` silently fell through to the
  config — while `--say-mode` went through clap's `value_enum` and errored. Both
  flags now go through clap and fail with the accepted values listed. (A misspelled
  `[calendar].source` *in the file* still falls back to the default, as before.)
- **Unknown config keys are an error.** Every `[section]` gets
  `#[serde(deny_unknown_fields)]`, so a typo in `adaq-news.toml` is reported instead of
  ignored.
- **`should_translate` becomes `enrichment::plan`.** The "only English sources are
  translated, and translation is what you do instead of analysis unless asked for both"
  rule was re-implemented in `present()` (via `cli_config`) and in `load_detail()` (via
  the cache); it is one function now, and the detail pane takes the resulting `Plan`
  rather than deriving its own loading state.
- **One keybinding table, not two.** The help overlay's English and Chinese lists had
  to be edited in lockstep and already disagreed on a key name (`Enter / Space` vs
  `Enter / 空格`). `i18n::HELP` is now a single `(key, en, zh)` table — keys are not
  localisable, only descriptions are — and `I18n::help_lines` projects the column.
- **Library surface:** `Jin10`, `Sina7x24` and `Tonghuashun` are no longer exported
  types; `FlashFeed`/`FlashSpec` and `registry::FeedColor` are. `RunMode` gains
  `RunMode::ALL`, and `ids_for_mode` returns `&'static [&'static str]` — reading a
  preset's ids no longer constructs its adapters first.

- **Poller fetches due sources concurrently.** `Poller::poll_once` and `Poller::run`
  now drive due sources through a `FuturesUnordered` instead of awaiting them one
  after another, honoring ADR-0001's "poll concurrently" decision. A slow source
  (e.g. FinancialJuice backing off 30–90s) no longer stalls the rest of the batch.
  Public interface unchanged.
- **`NewsSource` interface no longer leaks `reqwest::Client`.** `fetch(&self, since)`
  drops the transport parameter; sources construct their own client via
  `fetch::feed_client()`. Mock sources in tests no longer need to accept an unused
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

- 123 tests (47 → 170). Every source adapter is driven against an `httptest` mock
  through its own endpoint seam, the TUI's transition table is asserted with no
  terminal, and the config file search order is a pure function.
- Four render tests drive the real `draw` through `ratatui`'s `TestBackend` and assert
  the news list, the calendar table, the help overlay and the data-source picker by
  their rendered content — which also pins that rendering needs only `&App`.
- `FinancialJuice` — previously the one source with no end-to-end coverage — is now
  constructed from two adapters at the seam, so its retry-then-fallback path is tested
  against captured RSS and X bodies.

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
