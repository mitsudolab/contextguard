# Contributing

## Ground Rules

- Keep the repository free of secrets.
- Prefer small, reviewable changes with tests.
- Preserve streaming compatibility and caller-owned authentication.
- Treat payload-mutation changes as high-risk and document them.

## CI-First Validation

This project is designed to validate through GitHub Actions first. If you add a
new check, wire it into `.github/workflows/ci.yml`.

## Change Checklist

- update docs when behavior changes
- add or update tests
- keep `.gitignore` strict
- avoid committing generated artifacts
