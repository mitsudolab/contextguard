# Security Policy

## Supported Scope

ContextGuard is intended to run locally as a developer-side proxy. The current
scope covers:

- request forwarding
- streaming pass-through
- context optimization inside JSON request bodies
- local metrics endpoints

## Secret Handling Rules

- Never commit API keys, bearer tokens, cookies, or session exports.
- Keep `.env` local and out of version control.
- Prefer passing provider credentials from the calling tool instead of storing
  them in ContextGuard state.

## Threat Model Notes

- ContextGuard must not log request bodies by default.
- The proxy must not persist prompt content beyond in-memory dedupe state.
- Dedupe is session-scoped and opt-in via header.
- Public release artifacts must not bundle user secrets.

## Reporting

Open a private security advisory or contact the repository maintainer directly
before publishing a vulnerability that could leak prompts, credentials, or
provider responses.
