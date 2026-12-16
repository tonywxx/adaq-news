//! CLI-side configuration: TOML loading, CLI-override resolution, and TTS
//! settings. The LLM [`Backend`](crate::llm::Backend) type, prompt rendering,
//! and translation/analysis calls live in the `llm` module, so this module stays
//! a pure config layer.
//!
//! Deep-module split:
//! - `schema` — TOML shape and resolved types (no logic)
//! - `persist` — file I/O: load / write_default / save_tui_data_sources
//! - `resolve` — CLI > config > built-in resolution
//!
//! Public surface stays narrow: consumers import from `crate::cli_config`
//! only; sub-modules are an internal seam.

pub mod persist;
pub mod resolve;
pub mod schema;

pub use persist::{load, save_tui_data_sources, write_default_config};
pub use resolve::resolve;
pub use schema::{CliOverrides, ModelConfig, RuntimeConfig, SayMode};
