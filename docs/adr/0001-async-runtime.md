# ADR 0001 — Use async (tokio + reqwest) for the news library

## Status

Accepted

## Context

`adaq-news` is a library to be published to crates.io and consumed by the adaq
quant platform, which is expected to be async. The library must poll multiple HTTP
sources concurrently and hand new items to consumers (eventually for sentiment
scoring). The runtime model is forced onto every downstream consumer, so it is hard
to reverse.

## Decision

Build the library on **tokio + reqwest (async)**. The public surface is `async fn`
based: `NewsSource::fetch` and `Poller::run`.

## Consequences

- Consumers must run a tokio runtime. Acceptable because adaq is async.
- The library stays platform-agnostic — no macOS-specific code; TTS lives in the
  binary. It can run on Linux servers in the quant backend.
- Larger dependency tree than a sync approach, but idiomatic and enables
  non-blocking multi-source polling.

## Alternatives considered

- **Sync via `ureq`** — lighter, no runtime to drive, simpler CLI. Rejected: blocks
  on network and is less natural for streaming new items to a quant engine.
- **Both behind a feature flag** — maximum flexibility. Rejected for now: doubles
  maintenance surface with no concrete need yet. Revisit if a sync-only consumer
  appears.
