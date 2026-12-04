# Plan: Phase B — Agent Hub (`agents/harnesses.toml`, Detection & Guided Install)

> Implements Phase B of `termivex-ai-agent-spec.md` under the renamed **`Agents`** sidebar section.

## Core Principles
1. **Data, not hardcoded Rust**: All 6 harnesses (`claude-code`, `codex`, `opencode`, `pi`, `omp`, `gemini-cli`) are defined in `agents/harnesses.toml` with explicit `source` URLs and `verified_at = "2026-12-04"`. A copy is bundled into `termivex-core` (`include_str!`) so Agent Hub works 100% offline.
2. **Zero silent installs**: Termivex NEVER runs an install, update, or uninstall command automatically and NEVER injects `sudo`. Clicking **"Open in Terminal"** types the exact command into a local terminal tab **without pressing Enter**, accompanied by a visible review banner.
3. **Zero credential-file inspection**: Auth status checks ONLY whether documented environment variable names are present (boolean yes/no — never values), never reading `~/.claude`, `~/.codex`, `~/.pi`, or any token store.
4. **Tamper-proof manifest updates**: Optional remote manifest refresh verifies a pinned Ed25519 signature (via `ring` / minisign format) before accepting any updated manifest; otherwise falls back to the bundled copy.

## Architecture
- `agents/harnesses.toml`: Versioned manifest schema (`schema_version = 1`) for Claude Code, Codex CLI, OpenCode (V2 + V1 conflict), Pi (`@earendil-works/pi-coding-agent` + legacy `@mariozechner/...` conflict), omp (Oh My Pi), and Gemini CLI.
- `crates/termivex-core/src/agent/manifest.rs`: Typed TOML parser, bundled loader, Ed25519 signature verification helper, version parser, and install-method inference from resolved binary paths.
- `crates/termivex-core/src/agent/hub.rs`:
  - Login-shell PATH resolver (Unix `$SHELL -l -c` with sentinel markers & 2s timeout; Windows user+system PATH) merged with candidate install directories (`~/.local/bin`, `~/.opencode/bin`, `~/.bun/bin`, `npm prefix -g`, `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/share/mise/shims`, `%USERPROFILE%\.local\bin`).
  - Prerequisite detector (`node`, `bun`, `git`, `brew`, `npm`, `winget`, `scoop`, `mise`, `pacman`, `paru`, `nix`, `curl`, `bash`, `wsl`).
  - Version prober (`<bin> --version`, 3s timeout, no network) & multi-binary / legacy package conflict detector.
  - Custom CLI agent registry stored in Vault SQLite (`custom_agents` table, backward-compatible).
- `crates/termivex-app/src/views/agents.rs`:
  - Sidebar renamed from `Agent Broker` → **`Agents`** (`IconName::Bot`).
  - Segmented sub-tabs: **`Hub`** | **`Permissions`** | **`Sessions & Audit`**.
  - Per-harness HD cards (status badge, version, license + Open Source pill, account info, auth env status, conflicts, Install Guide / Update / Uninstall / Launch Shell buttons).
  - Guided Install / Update / Uninstall Modal: live prerequisite checklist (`✓`/`✗`), OS-filtered method picker, exact command + Copy, **"Open in Terminal"** (types without Enter + review banner + auto re-detect on tab exit), **"View Script"** preview for piped remote scripts, admin-required badge, login next step, and troubleshooting list.
  - **Custom Agent** registration modal (`binary_path`, `name`, `adapter`, `context_file`).
- Open-source tooling:
  - `crates/xtask` (`cargo xtask gen-agent-docs`): generates `docs/agents/<id>.md` install guides and updates the README Supported Agents table from `agents/harnesses.toml`.
  - `.github/workflows/check-agent-manifest.yml`: weekly CI link & registry check opening an `agent-manifest` issue on breakage.
  - `CONTRIBUTING.md`: *"Add a new harness"* contribution guide.
