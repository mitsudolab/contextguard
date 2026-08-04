# Architecture

## Current Delivery Scope

This repository implements Phase 1-3:

- proxy ingress and provider forwarding
- conservative request optimization
- AST-aware code compression and deduplication

Phase 4 dashboard work is intentionally outside the initial blast radius. The
JSON stats endpoint is the stable contract for future UI work.

## Request Flow

```text
client request
  -> provider selection
  -> request-body guardrails
  -> JSON payload optimization
     -> minify code blocks
     -> AST compress large bodies
     -> dedupe repeated blocks within a caller session
  -> upstream request
  -> streamed upstream response
  -> stats update
```

## Safety Boundaries

- No provider secret is stored in the repository.
- Auth headers are forwarded, not rewritten.
- Multipart and non-JSON payloads are passed through untouched.
- Dedupe requires explicit session identity from the caller.
- Metrics keep counts and estimates only, not raw prompt text.

## Compression Rules

- Tree-sitter compression only applies to supported languages.
- Compression only elides large function bodies and preserves signatures.
- If parsing fails, the original code block is kept.
- Compression output clearly marks hidden sections so downstream tools can see
  why lines were omitted.

## Future Phase 4

The next layer should read from `/api/v1/stats` and remain optional. The core
proxy must stay runnable as a single binary with no dashboard dependency.
