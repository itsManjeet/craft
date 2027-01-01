# Contributing to `craft`

Thank you for your interest in contributing to `craft`!

## Development Setup

Requirements:
- Rust toolchain (edition 2024)
- Standard CLI utilities for full test coverage: `git`, `tar`, `patch`, `unzip`, `curl`

Build and test:

```bash
cargo fmt --check
cargo clippy --all-targets
cargo test
```

## Architecture & Conventions

`craft` is intentionally structured as a single minimal crate with clean, focused modules under `src/`:

- Keep external dependencies minimal and justified.
- Keep abstractions small and trait-based (`HttpClient`, `Registry`, `Adapter`).
- Write portable tests that do not require cross-compilers (e.g., `aarch64-linux-gnu-gcc`) or network access.
- Avoid introducing breaking changes to `Craft.toml` or `Craft.lock` without updating tests and `README.md`.

## Submitting Changes

1. Create a focused branch for your change.
2. Add or update integration tests in `tests/`.
3. Verify `cargo fmt --check`, `cargo clippy --all-targets`, and `cargo test` pass.
4. Open a pull request with a clear description of what changed and why.

## Licensing

By contributing to `craft`, you agree that your contributions will be licensed under the same license as the project: **GPL-3.0-or-later** (see [LICENSE](LICENSE)).

## Code of Conduct

Please follow our [Code of Conduct](CODE_OF_CONDUCT.md) in all project interactions.
