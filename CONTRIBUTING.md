# Contributing to Termivex

Thank you for your interest in contributing to **Termivex**!

## Workspace Layout

- `crates/termivex-core` — UI-agnostic core logic (Vault DB, Crypto, SSH, PTY, SFTP, Port Forwarding, Files, Clipboard).
- `crates/termivex-terminal` — Terminal emulator engine (`alacritty_terminal`), ANSI palette, OSC CWD scanner, keyboard encoder.
- `crates/termivex-updater` — GitHub Releases update checker and SHA-256 verifier.
- `crates/termivex-app` — Native GPUI desktop application.

## Development Setup

```bash
# Run core, terminal, and updater tests
cargo test --workspace --exclude termivex

# Check formatting and lints
cargo fmt --all -- --check
cargo clippy --workspace --exclude termivex --all-targets -- -D warnings

# Run the desktop app
cargo run --bin termivex
```

## Pull Request Guidelines

1. Keep PRs focused on a single feature or bug fix.
2. Add unit tests in `termivex-core`, `termivex-terminal`, or `termivex-updater` for non-UI logic.
3. Ensure `cargo fmt`, `cargo clippy`, and `cargo test` pass before submitting.
4. Never commit secrets, personal vault files, or hardcoded credentials.
