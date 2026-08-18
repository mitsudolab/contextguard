# ContextGuard

ContextGuard is a local reverse proxy that sits between developer tools and LLM provider APIs:

```text
[IDE / Agent / CLI] -> [ContextGuard] -> [OpenAI / Anthropic / Gemini / compatible upstream]
```

This repository currently ships **Phase 1-3** of the product roadmap:

1. Base HTTP proxy with SSE pass-through.
2. Context minifier plus token/cost estimation.
3. Tree-sitter powered code compression and per-session deduplication.

Phase 4 (full dashboard UI) is intentionally deferred. The proxy already exposes
`/api/v1/stats` so a future TUI or web dashboard can attach without changing the
core request path.

## Design Goals

- Add minimal overhead while preserving streaming responses.
- Stay local-first: no hosted control plane, no secret storage in the repo.
- Accept OpenAI-compatible traffic first, while keeping provider routing generic.
- Optimize context conservatively so the proxy never invents code or mutate
  credentials.
- Keep the repo safe for public open-source release.

## Open-Source Safety

- Do **not** commit real provider API keys.
- Do **not** place `.env` files in the repository.
- The proxy forwards the caller's existing `Authorization` header; it does not
  require secrets in source control.
- `.gitignore` blocks common local secrets and build artifacts by default.

## Quick Start

1. Install Rust stable.
2. Copy `.env.example` to `.env` or export the environment variables manually.
3. Point your tool at `http://127.0.0.1:8787`.
4. Preserve the original provider path, for example:

```text
POST http://127.0.0.1:8787/v1/chat/completions
Authorization: Bearer <your-provider-key>
```

Provider selection options:

- Default route: uses `CONTEXTGUARD_DEFAULT_PROVIDER`
- Explicit route: `/providers/openai/...`, `/providers/anthropic/...`
- Request override header: `x-contextguard-provider: openai`
- Accepted aliases: `oai`, `openai-compatible`, `claude`, `anthropic-compatible`, `google`, `google-ai-studio`, `generativelanguage`

Optional optimization headers:

- `x-contextguard-session`: stable session id for safe deduplication.
- `x-contextguard-optimize: off`: bypass minify/compress logic for a request.

ContextGuard consumes its `x-contextguard-*` request headers locally and does not
forward them to provider upstreams.

Per-request response telemetry:

- `x-contextguard-selected-provider`
- `x-contextguard-optimized`
- `x-contextguard-bytes-saved`
- `x-contextguard-estimated-tokens-saved`
- `x-contextguard-minified-blocks`
- `x-contextguard-dedupe-hits`
- `x-contextguard-ast-compactions`

Operational memory guardrails:

- `CONTEXTGUARD_DEDUPE_MAX_SESSIONS`: cap retained dedupe sessions in memory.
- `CONTEXTGUARD_DEDUPE_MAX_BLOCKS_PER_SESSION`: cap remembered block hashes per session.
- Set either value to `0` to disable dedupe retention completely.

## What Phase 1-3 Includes

### Phase 1: Proxy + Streaming

- HTTP reverse proxy built on `axum` + `reqwest`
- Binary-safe pass-through
- Server-Sent Events streaming without buffering the upstream response
- `/healthz`, `/api/v1/config`, `/api/v1/stats`

### Phase 2: Context Minifier + Token Counter

- Request-body inspection for common LLM JSON payload fields
- Conservative code-block whitespace/comment stripping
- Approximate token estimation before and after optimization
- Running dollar-saved estimate for future dashboard use

### Phase 3: Tree-sitter Compression + Deduplication

- Tree-sitter parsing for Rust, Go, Python, JavaScript, TypeScript
- Large function bodies replaced by structural placeholders
- Per-session dedupe cache keyed by request header and block hash
- Bounded dedupe retention so long-running proxy sessions do not grow memory without limit
- Compression metadata surfaced in stats headers and metrics

## Routes

- `GET /healthz`
- `GET /api/v1/config`
- `GET /api/v1/stats`
- `ANY /providers/:provider/*path`
- `ANY /*path`

`/api/v1/stats` now includes per-provider request counts and pass-through totals,
so operators can see which upstream family is actually being exercised.

## CI/CD

GitHub Actions are included for:

- formatting
- clippy
- tests
- release-mode cross-platform build artifacts

This repo is intentionally set up so validation happens in CI rather than by
running local build pipelines on the VPS.

## Architecture Notes

- Provider auth is caller-owned; ContextGuard forwards auth headers.
- Deduplication is disabled unless the caller provides `x-contextguard-session`.
- AST compression only touches large code blocks and keeps signatures visible.
- Non-JSON and multipart requests pass through untouched.

See:

- `docs/architecture.md`
- `docs/decisions/0001-rust-core-and-safe-open-source-boundaries.md`
- `docs/stories/US-001-phase1-3-proxy-foundation.md`
