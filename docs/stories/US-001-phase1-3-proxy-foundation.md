# US-001 Phase 1-3 Proxy Foundation

## Lane

High-risk

## Why

This story changes external provider behavior, public request handling, and
prompt transformation logic for a repo that will become public open source.

## Acceptance Criteria

- A Rust binary proxy exists with health, config, stats, and provider routes.
- SSE responses are streamed through instead of buffered.
- JSON request bodies can be optimized conservatively.
- Large fenced code blocks are minified and AST-compressed for supported
  languages.
- Repeated blocks can be deduplicated safely within an explicit caller session.
- The repository contains CI workflows and open-source hygiene docs.
- The repo does not commit secrets, local env files, or build artifacts.

## Validation Path

- `cargo fmt --check`
- `cargo clippy --all-targets --all-features -- -D warnings`
- `cargo test --all-targets --all-features`
- `cargo build --release`

## Note

Local validation is intentionally deferred to GitHub Actions for this delivery
because the VPS should not spend local runtime on the project build.
