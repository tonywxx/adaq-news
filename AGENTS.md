# AGENTS.md

## Project State

This is a fresh Rust project scaffold named `adaq-news` (package metadata in `Cargo.toml`). As of the initial commit it contains only a hello-world binary (`src/main.rs`) with no dependencies, modules, or tests defined yet. There is no established architecture beyond the standard Cargo layout — treat any structure added going forward as the new baseline.

- Rust edition: **2024** (`Cargo.toml`)
- Build system: Cargo (`Cargo.toml`, `Cargo.lock`)
- `.gitignore` excludes build output (`target/`), local env files (`.env`), and several tool-specific dirs (`tony/`, `graphify-out/`, `.codegraph/`, `.codex/`, `.opencode/`, `.workbuddy/`, `.codebuddy/`)

## Commands

Standard Cargo toolchain (no project-specific wrappers or Makefile exist):

- Build: `cargo build`
- Run: `cargo run`
- Release build: `cargo build --release`
- Test all: `cargo test`
- Run a single test: `cargo test <test_name>` (filters by substring) or `cargo test -- --exact <module::test_name>`
- Lint: `cargo clippy` (add `--fix` to auto-apply)
- Format: `cargo fmt` (check only: `cargo fmt --check`)

## Notes

- `edition = "2024"` requires a recent Rust toolchain — verify with `rustc --version` before adding dependencies that assume older editions.
- `Cargo.lock` is committed (binary crate), so dependency version changes are tracked in it.
- No tests, lints, or CI are configured yet; add them as the project grows rather than assuming they exist.

## Agent skills

### Issue tracker

Issues live in the repo's GitHub Issues (uses the `gh` CLI). See `docs/agents/issue-tracker.md`.

### Triage labels

Five canonical roles, labels equal to their names: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context layout: one `CONTEXT.md` + `docs/adr/` at the repo root. See `docs/agents/domain.md`.
