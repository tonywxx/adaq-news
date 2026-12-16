# AGENTS.md

## Project State

`adaq-news` is an async financial-news / economic-calendar **fetching library** plus a
CLI and a ratatui TUI, in one Cargo package (`src/lib.rs` is the published library,
`src/main.rs` the binary). The library is the fetch layer only: no sentiment scoring,
no macOS-only code (TTS lives in the binary). Domain vocabulary lives in `CONTEXT.md`;
architecture decisions in `docs/adr/`.

Shape worth knowing before editing:

- `sources/fetch.rs` is the fetch seam — the *only* owner of HTTP headers, timeouts,
  and the upstream-status policy (429/503 → `RateLimited`, non-feed body →
  `UnparseableBody`). Do not re-derive status handling in a source.
- `sources/flash.rs` is one deep adapter behind every "JSON array of timestamped
  items" feed; a new such feed is a `FlashSpec` row plus a registry row, not a module.
- `sources/registry.rs` is the single table for source identity, label, colour,
  polling floor, and preset membership. `draw.rs` must not grow its own source tables.
- `tui/mod.rs` is a reducer: `TuiEvent` → `App::reduce` → `Vec<Command>`. State
  transitions stay free of I/O so they stay unit-testable; put side effects in
  `perform`, not in `reduce`.
- `model::Cursor` is `Latest | Resume(token)`, never an empty-string convention.
- `cli_config::CliOverrides` **is** the clap argument set (`Cli` flattens it), so a
  flag and the value the resolver sees are the same field. Adding an option = one
  field there + one key in a `[section]` struct; `resolve` destructures both, so an
  option that is declared but never resolved is a compile error, not a silent no-op.
  Flags are presence-only `bool`s: passing one means `true`, and `false` means
  "not given", so an absent flag still defers to the config file.
- `tui/i18n.rs::HELP` is the one keybinding table (`key`, english, chinese). Add a
  binding to `App::reduce_key` and to that table; do not re-add a per-language list.

Toolchain and layout:

- Rust edition: **2024** (`Cargo.toml`)
- Build system: Cargo (`Cargo.toml`, `Cargo.lock`)
- `.gitignore` excludes build output (`target/`), local env files (`.env`), and several tool-specific dirs (`tony/`, `graphify-out/`, `.codegraph/`, `.codex/`, `.opencode/`, `.workbuddy/`, `.codebuddy/`)

## Commands

Standard Cargo toolchain (no project-specific wrappers or Makefile exist):

- Build: `cargo build`
- Run: `cargo run`
- Run the TUI: `cargo run -- tui`
- Print the calendar and exit: `cargo run -- --calendar`
- Release build: `cargo build --release`
- Test all: `cargo test`
- Run a single test: `cargo test <test_name>` (filters by substring) or `cargo test -- --exact <module::test_name>`
- Lint: `cargo clippy` (add `--fix` to auto-apply)
- Format: `cargo fmt` (check only: `cargo fmt --check`)

## Notes

- `edition = "2024"` requires a recent Rust toolchain — verify with `rustc --version` before adding dependencies that assume older editions.
- `Cargo.lock` is committed (binary crate), so dependency version changes are tracked in it.
- CI (`.github/workflows/ci.yml`) gates on `cargo fmt --all -- --check`,
  `cargo clippy --all-targets -- -D warnings`, and `cargo test` across Linux, macOS and
  Windows. Run all three before pushing; `-D warnings` means one new warning fails the
  build.
- Offline tests are the norm: sources and calendar are driven against `httptest` local
  mocks through each adapter's endpoint seam, and the TUI's reducer is asserted without a
  terminal. Do not add a test that needs the network.

## Agent skills

### Issue tracker

Issues live in the repo's GitHub Issues (uses the `gh` CLI). See `docs/agents/issue-tracker.md`.

### Triage labels

Five canonical roles, labels equal to their names: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context layout: one `CONTEXT.md` + `docs/adr/` at the repo root. See `docs/agents/domain.md`.
