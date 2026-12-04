# Contributing to Termivex

Thank you for your interest in contributing to **Termivex**!

## Workspace Layout

- `crates/termivex-core` — UI-agnostic core logic (Vault DB, Crypto, SSH, PTY, SFTP, Port Forwarding, Files, Clipboard, Agent Broker & Agent Hub).
- `crates/termivex-terminal` — Terminal emulator engine (`alacritty_terminal`), ANSI palette, OSC CWD scanner, keyboard encoder.
- `crates/termivex-updater` — GitHub Releases update checker and SHA-256 verifier.
- `crates/termivex-cli` — Lightweight `tvx` CLI binary (zero GPUI dependency) used by AI agents to call the local Termivex Agent Broker.
- `crates/termivex-app` — Native GPUI desktop application.
- `crates/xtask` — Workspace automation commands (e.g. `cargo xtask gen-agent-docs`).

## Development Setup

```bash
# Run full workspace test suite
cargo test --workspace

# Check formatting and lints
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings

# Run the desktop app
cargo run --bin termivex
```

## Add a New AI Agent Harness

Termivex's **Agents** Hub is driven entirely by [`agents/harnesses.toml`](agents/harnesses.toml) — no UI code changes are required to add or update a supported AI coding agent harness.

### 1. Edit `agents/harnesses.toml`

Add a new `[[harnesses]]` entry following the schema in [`crates/termivex-core/src/agent/manifest.rs`](crates/termivex-core/src/agent/manifest.rs):

- **Identity & metadata**: `id` (lowercase slug), `name`, `homepage`, `docs`, `license`, `open_source`, `account`.
- **Detection**: `binaries`, `version_args`, `candidate_dirs_unix`, `candidate_dirs_windows`, optional `legacy_npm_packages` & `legacy_conflict_hint`.
- **Auth detection**: `auth_env_vars` (variable names only — Termivex checks presence only and **never** reads values or credential files) and `login_steps`.
- **Integration**: `adapter_preference` (`"mcp"` or `"cli"`), `supports_acp`, `context_files`, optional `mcp_config_path`, `mcp_config_format`, `skills_dir`.
- **Prerequisites (`[[harnesses.prerequisites]]`)**: exact `check_bin`, `os`, optional `min_version`, `install_url`, and `optional`.
- **Install methods (`[[harnesses.install_methods]]`)**: per-OS `command`, `update_command`, `uninstall_command`, `needs`, `requires_admin`, `pipes_remote_script`, `script_url`, `recommended`, and `post_install`.
- **Provenance (required)**:
  - `sources = ["https://..."]` — direct links to the official documentation pages you verified every command against.
  - `verified_at = "YYYY-MM-DD"` — date of verification.
  - Never invent install commands from memory. If a method cannot be verified against official docs, omit it or mark `unverified = true`.
  - Never include `sudo` in install commands — set `requires_admin = true` instead so the UI warns the user.

### 2. Regenerate Docs & README Table

Run the `xtask` generator so `docs/agents/<id>.md` and the Supported Agents table in `README.md` stay in sync with `agents/harnesses.toml`:

```bash
cargo xtask gen-agent-docs
```

Verify nothing is stale:

```bash
cargo xtask gen-agent-docs --check
```

### 3. Add a Detection Fixture Test

Add or extend a unit test in `crates/termivex-core/src/agent/hub.rs` (using a temporary fixture directory with mock binaries — never relying on tools installed on the developer machine) and verify:

```bash
cargo test -p termivex-core -- agent::
```

## Pull Request Guidelines

1. Keep PRs focused on a single feature or bug fix.
2. Add unit tests in `termivex-core`, `termivex-terminal`, `termivex-updater`, or `termivex-cli` for non-UI logic.
3. Ensure `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `cargo xtask gen-agent-docs --check` pass before submitting.
4. Never commit secrets, personal vault files, or hardcoded credentials.
