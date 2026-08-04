# ADR 0001: Rust Core And Safe Open-Source Boundaries

## Status

Accepted

## Date

2026-08-04

## Context

ContextGuard must become a public open-source repository while handling
performance-sensitive proxy work, request streaming, and high-risk prompt
mutation logic. The implementation must avoid committing any user secret and
should validate mainly in CI rather than through ad hoc local execution on the
VPS.

## Decision

- Use Rust for the Phase 1-3 core.
- Use `axum` for ingress routing and `reqwest` for upstream forwarding.
- Keep optimization conservative and JSON-scoped.
- Expose only sanitized config and aggregate metrics endpoints.
- Make dedupe opt-in with an explicit caller session header.
- Gate quality through GitHub Actions instead of assuming a mutable local build
  environment.

## Consequences

### Positive

- Good fit for low-latency proxy behavior.
- Strong type boundaries around high-risk payload transforms.
- Easier to publish as a single-binary open-source project.
- Safer default posture for public release.

### Negative

- Tree-sitter integration raises dependency complexity.
- Exact token counting is deferred in favor of a conservative estimate.
- Multi-provider schema support remains best-effort until later protocol
  adapters are added.
