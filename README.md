<div align="center">
  <img src="assets/icons/256x256.png" alt="Termivex Logo" width="96" height="96" />
  <h1>Termivex</h1>
  <p><strong>Native GPU-accelerated SSH/SFTP Client, Terminal &amp; Zero-Trust AI Agent Workspace built in 100% pure Rust.</strong></p>

  <p>
    <a href="https://github.com/chestserva/termivex/actions/workflows/ci.yml">
      <img src="https://github.com/chestserva/termivex/actions/workflows/ci.yml/badge.svg" alt="CI" />
    </a>
    <a href="https://github.com/chestserva/termivex/releases/latest">
      <img src="https://img.shields.io/github/v/release/chestserva/termivex?color=d97757" alt="Latest Release" />
    </a>
    <a href="LICENSE">
      <img src="https://img.shields.io/badge/license-MIT-8fae7b.svg" alt="MIT License" />
    </a>
    <img src="https://img.shields.io/badge/rust-100%25%20native%20GPUI-d97757.svg" alt="100% Pure Rust" />
  </p>

  <br />
  <img src="assets/demo.gif" alt="Termivex — Native GPU-accelerated SSH Client, Terminal & Zero-Trust AI Agent Workspace" width="600" />
</div>

---

## Overview

**Termivex** is a fast, native desktop SSH client, SFTP file manager, tunnel controller, local terminal, and **Zero-Trust AI Agent Harness & Broker** built entirely in **Rust** using **GPUI** (Zed's GPU-accelerated UI framework) and **`alacritty_terminal`**.

There is no Electron, no WebView2/WebKitGTK, no Node.js runtime, and no bundled LLM or cloud lock-in — just a crisp native binary (`termivex` + `tvx`) with fixed-cell GPU terminal rendering, bring-your-own AI coding agents (**Claude Code**, **OpenAI Codex CLI**, **OpenCode**, **Pi**, **Oh My Pi**, **Antigravity CLI**, plus the official **ACP Registry**), per-host Zero-Trust SSH access controls, and instant startup on Linux, Windows, and macOS.

---

## Key Features

### AI Agent Harnesses & Zero-Trust Broker (Bring Your Own Agent)
- **Zero Bundled Models or API Keys**: Termivex never ships an LLM, never asks for your AI API keys, and never silently installs binaries. Connect the AI coding agents you already run (**Claude Code**, **OpenAI Codex CLI**, **OpenCode**, **Pi**, **Oh My Pi / `omp`**, **Antigravity CLI**, custom CLI harnesses, or agents discovered from the official **ACP Registry**) directly to your SSH infrastructure through Termivex's local **Zero-Trust Agent Broker** (`tvx` & `tvx mcp`).
- **Native Chat UI, Unified Agent Switcher & Live Screen Context**: Chat with any installed harness in a dynamically resizable right sidebar (`Ctrl+Shift+A` / `Cmd+Shift+A`, `340px–960px` persisted across restarts) or switch to full-screen **Agents Mode** via the unified `[ Agent | Columns ]` titlebar switcher. Features live zero-hardcoded model discovery directly from each CLI (with deduplicated Antigravity thinking tiers), context-aware reasoning effort & permission popovers, live per-turn workspace & redacted terminal screen awareness with a **`Screen On / Off`** toggle pill, `Enter` send / `Shift+Enter` newline, `Ctrl+V` screenshot/file paste with thumbnails, GPUI Markdown rendering with elevated Code Cards & copy checkmark feedback, live `Working for Ns` + collapsible activity timelines, a circular GPU-rendered Context progress ring, visible scrollbar, auto-scroll to latest & Jump-to-Latest (`↓`), and SQLite thread persistence.
- **Hybrid Structured Transports & Built-in `tvx mcp` Stdio Server**: Runs each harness natively over its structured protocol — Claude `stream-json`, Codex `app-server` JSON-RPC, Pi `--mode rpc`, and generic ACP (`omp`, `opencode`, `antigravity-cli`) — with session resume and clean cancellation. Every chat session automatically receives Termivex's pure-Rust **`tvx mcp`** stdio server scoped strictly to that session (Claude `--mcp-config`, Codex `config.mcp_servers` + `env_vars`, ACP `mcpServers`), exposing all 8 Broker tools (`hosts`, `check`, `status`, `run`, `run_many`, `read`, `propose_edit`, `docker`) without ever touching your global agent configs.
- **Universal Slash Command Menu (`/` & `$`), Live `/mcp` Panel & `@` Mentions**: Shared GPUI slash command picker combining Termivex host/broker commands (`/hosts`, `/access`, `/audit`, `/kill`, `/new`, `/clear`, `/model`, `/effort`, `/plan`, `/stop`), live zero-cost per-transport agent catalogs, and defensively scanned `SKILL.md` folders (re-scanned automatically when Termivex regains window focus). Run `/mcp` for a live streaming MCP server drawer with per-server toggles, or type `@` to attach workspace files or Vault host aliases to your prompt. Terminal-mode PTY tabs remain untouched so each CLI's native TUI works normally.
- **Zero-Trust Access Matrix, Hard Read-Only & Direct-SSH Guard**:
  - Every Vault host defaults to **`None`** (completely invisible to agents) and can be explicitly granted `ReadOnly`, `Propose`, `Ask`, or `Auto` access individually or in bulk by tag (`production`/`prod`-tagged hosts are capped at `Ask`).
  - **Hard Read-Only**: Hosts set to `ReadOnly` reject anything outside curated safe read-only commands outright (no approval bypass), as well as file edits and Docker mutations.
  - **Direct-SSH Guard**: Agent sessions put `ssh`/`scp`/`sftp` guard shims (`tvx`) first on `PATH`, resolving targets via `ssh -G` and DNS so agents cannot bypass the Broker by shelling directly to any Vault host (including hidden hosts) while non-Vault hosts like `git@github.com` pass through untouched.
  - **Real Interactive Approvals, Secret Redaction, Audit Log & Kill Switch**: Both Broker Risk Guard prompts (`rm -rf`, `systemctl`, `docker rm`, `reboot`, etc.) and live Claude Code `can_use_tool` / ACP `session/request_permission` / Codex `app-server` approval prompts pause execution with inline approval cards (Allow once / Allow for session / Always allow / Deny). Tool outputs and shared terminal screen snapshots are redacted for secrets before reaching any model, all actions are logged in an encrypted Audit Log, and the **Global Kill Switch (`Ctrl+Shift+K` / `Cmd+Shift+K`)** immediately cancels running agents and revokes broker tokens.
- **Guided Agent Hub & Official ACP Registry**: Detects installed harnesses across your login-shell `PATH`, checks prerequisites (e.g. Node.js version), warns on legacy or conflicting binaries, lets you browse the official ACP Registry with transparent install commands, previews remote install scripts before running, and types install commands into a Termivex terminal **without auto-pressing Enter**.

<!-- AGENTS_TABLE_START -->
| Agent Harness | License | Adapter | Recommended Install | Guide |
| --- | --- | --- | --- | --- |
| [Claude Code](https://code.claude.com) | Proprietary | `mcp` | Native Installer (Recommended) | [docs/agents/claude-code.md](docs/agents/claude-code.md) |
| [OpenAI Codex CLI](https://github.com/openai/codex) | Apache-2.0 | `mcp` | Standalone Installer (Recommended) | [docs/agents/codex.md](docs/agents/codex.md) |
| [OpenCode](https://opencode.ai) | MIT | `mcp` / `acp` | Install Script V2 (Recommended) | [docs/agents/opencode.md](docs/agents/opencode.md) |
| [Pi Coding Agent](https://pi.dev) | MIT | `cli` | Official Installer (Recommended) | [docs/agents/pi.md](docs/agents/pi.md) |
| [omp (Oh My Pi)](https://omp.sh) | MIT | `mcp` / `acp` | Install Script (SHA-256 verified, Recommended) | [docs/agents/omp.md](docs/agents/omp.md) |
| [Antigravity CLI](https://antigravity.google/product/antigravity-cli) | Proprietary | `mcp` / `acp` | Official Installer (Recommended) | [docs/agents/antigravity-cli.md](docs/agents/antigravity-cli.md) |
<!-- AGENTS_TABLE_END -->

### GPU-Accelerated Native Terminal
- Powered by **`alacritty_terminal`** with a dedicated fixed-cell GPU canvas renderer for pixel-accurate vertical column alignment (including Nerd Font glyphs, `eza`, `starship`, `vim`, `htop`, and modern TUIs).
- Full 256-color and truecolor support, alternate screen buffer, scrollback with jump-to-bottom indicator, and in-terminal search.
- Smart clipboard paste (text with bracketed-paste support, files, or screenshots saved to temp PNG), `Shift+Enter` multi-line CLI input, and resize deduplication.
- **Split Panes & Broadcast Input**: Arbitrarily split any terminal tab horizontally or vertically with resizable dividers (`Split →`, `Split ↓`, or `Split Host` picker for local shells, Vault hosts, and `~/.ssh/config` hosts), cycle pane focus with keyboard shortcuts, and toggle **Broadcast Input** across selected panes (keystrokes and bracketed paste) with a high-visibility `"Broadcasting to N panes"` banner, per-pane `BCAST` toggles, and an explicit confirmation guard whenever a `production`/`prod`-tagged host is in the broadcast group.
- **Session Recording (asciinema v2 `.cast`) & Recordings Sidebar**: Opt-in per-pane terminal recording with an explicit security notice before capture, live `REC · MM:SS` indicator in the action bar & pane header, automatic flush on stop/pane close, and owner-only file permissions (`0600` / Windows owner-only ACL). Manage all saved recordings from the dedicated **Recordings** sidebar tab with **built-in in-app Replay** (works even without `asciinema` installed), external `asciinema play` launch, missing-`asciinema` CLI detection warning with install command helper, Open Folder, Copy Path, and Delete.
- **Keyboard-Driven Command Palette (`Ctrl+K` / `Cmd+K`)**: Instant zero-latency fuzzy search across open terminal tabs, saved Vault hosts, `~/.ssh/config` hosts, command snippets, projects, and workspace/app actions (split, broadcast, record, Docker, Files, Cloud Sync, Import, Backup/Restore).
- Automatic pane/tab close on shell/SSH exit (`exit` / `Ctrl+D`) with unsaved-file protection when the Files Panel has pending edits.

### Native SSH Client (`russh`) & `~/.ssh/config` Integration
- **One-click connect** directly from full-width Vault Host cards or your automatically discovered **`~/.ssh/config`** hosts (with `Include`, wildcard inheritance, `ProxyJump`, and `ProxyCommand` support).
- **Auto-Reconnect & tmux / zellij Integration**: Configurable SSH keepalives, cross-platform wake-from-sleep dead-session probing, exponential backoff (`1s → 30s`) with interactive passphrase/2FA prompts, non-blocking `"Reconnecting…"` overlay that preserves existing terminal scrollback, and per-host auto-attach to **`tmux`** (`tmux new-session -A -s <name>`) or **`zellij`** with seamless fallback and one-time notice if uninstalled.
- **Live Linux Server Status Bar**: Compact bottom bar showing real-time **CPU**, **RAM**, **Disk (`/`)** mini gauges, **Load Average**, and **Uptime** fetched over a separate exec channel on the existing SSH connection (reading `/proc` and `df` — zero extra packages or TCP connections), automatically pausing when the tab is hidden, gracefully hiding on non-Linux hosts, with per-host opt-out and configurable poll interval.
- **SSH Client Import Wizard**: Migrate existing hosts, folder groups, jump-host chains, and SSH keys from **OpenSSH (`~/.ssh/config`)**, **PuTTY** (Windows `.reg` exports & `~/.putty/sessions/`), **MobaXterm** (`.mxtsessions`), and **WindTerm** (`user.sessions`) with duplicate detection, key import or path-linking, dry-run preview, and a detailed summary report. *(Termius users can export via `termius export-ssh-config` and import with OpenSSH Config.)*
- Multi-hop **ProxyJump** chains (up to 5 hops) and cross-platform **`ProxyCommand`** support, including **Cloudflare Tunnel (`cloudflared`)** on Linux, macOS, and Windows.
- Quick-connect omnibar (`ssh user@host[:port]` or `~/.ssh/config` alias), host grouping, tags, password/key auth, and startup commands.

### Security by Default
- **OS Keyring Vault Encryption**: Stored passwords and private keys are encrypted at rest with **ChaCha20-Poly1305** using a unique per-install 256-bit key persisted in the OS credential store (Linux Secret Service, Windows Credential Manager, macOS Keychain, with owner-only `0600` keyfile fallback for headless environments).
- **SSH Host Key Verification (TOFU)**: Interactive server fingerprint verification on first connect with an explicit MITM warning modal if a previously trusted server key ever changes.
- **Portable Encrypted Vault Backups (`.tvex`)**: Export and import your entire vault across machines sealed with **Argon2id + ChaCha20-Poly1305**. Imports merge safely without overwriting local changes and remain backward-compatible with legacy `.tvault` backups.
- **End-to-End Encrypted Cloud Sync (User-Owned Storage)**: Synchronize your vault across machines via **S3-compatible storage** (AWS S3, Cloudflare R2, MinIO), **WebDAV** (Nextcloud, Synology, etc.), or a **Git repository** using client-side **Argon2id + ChaCha20-Poly1305** encryption (`.tvex`) with a sync passphrase separate from the OS keyring and lossless per-record 3-way conflict resolution (`Keep Local` / `Keep Remote` / `Keep Both`). See [docs/sync-threat-model.md](docs/sync-threat-model.md) for what storage providers can and cannot see.

### Dual-Pane SFTP & Integrated Files Panel
- **Dual-Pane SFTP Transfer**: Searchable host picker covering both Vault hosts and `~/.ssh/config` hosts (including Cloudflare Tunnels), local and remote directory navigation, upload, download, remote folder creation, and deletion.
- **Integrated Files Panel + Code Editor**: Open a side-by-side file tree and syntax-highlighted editor (powered by tree-sitter) next to any Local, WSL, or SSH terminal tab with live CWD tracking (OSC `9;9` / OSC `7`), conflict detection, and unsaved-changes guards.
- **Docker & Podman Side Panel**: Inspect containers over any connected SSH session (`docker` or `podman` auto-detected), filter by state/name, stream live logs (`logs -f --tail 200`), start/stop/restart containers with explicit confirmation, open an interactive container shell (`Exec`) as a new terminal tab without re-authenticating, and get clear guidance on Docker socket permission errors.

### SSH Keychain, Port Forwarding, Projects & Snippets
- **SSH Keychain & System SSH Agent / Hardware Keys**: Generate `Ed25519`, `ECDSA`, or `RSA` key pairs, import OpenSSH PEM keys, copy public keys, inspect/revoke trusted `known_hosts`, and export keys locked to owner-only permissions (`0600` / Windows owner-only ACL). Authenticate directly via your local **SSH Agent** (`SSH_AUTH_SOCK`, 1Password, Bitwarden, Windows OpenSSH Agent named pipe, and PuTTY Pageant), inspect loaded agent identities including **FIDO2 hardware keys** (`sk-ssh-ed25519@openssh.com` via SSH agent), and enable per-host **SSH Agent Forwarding** (off by default with an explicit security warning). *(Direct USB/CTAP2 signing of `sk-*` key files without an SSH agent is not yet supported by `russh`; load FIDO2 keys into your SSH agent via `ssh-add -K` or 1Password/Bitwarden.)*
- **Port Forwarding & SOCKS5 Tunnels**: Manage Local (`-L`), Remote (`-R`), and Dynamic SOCKS5 (`-D`) tunnels over Vault or `~/.ssh/config` hosts with live connection counts and transfer metrics.
- **Projects**: Bookmark local workspaces and open a terminal directly inside the project directory in one click.
- **Command Snippets with Template Variables & Multi-Host Execution**: Save reusable shell commands supporting `{{var}}` and `{{var:default}}` placeholders (safely ignoring Docker/Go templates like `{{json .}}`), fill variables via a live-preview prompt, and run snippets in the active terminal or concurrently across multiple selected SSH hosts with per-host exit status, stdout/stderr results, and 1-click copy.
- **`ssh://` URL Scheme Handler & CLI Entry Point**: Open hosts or SFTP directly from your terminal, scripts, or browser (`termivex connect <alias>`, `termivex open --sftp <alias>`, `termivex ssh://user@host:port`, `termivex register-ssh-handler`). Reuses an already-running Termivex window via local user-only IPC (`0600` Unix socket / authenticated Windows loopback).
- **1-Click GitHub Releases Auto-Updater**: Checks GitHub Releases with ETag caching, streams live download progress, verifies SHA-256 checksums against `SHA256SUMS.txt`, and performs 1-click self-update & restart on Linux, macOS (`.app`), and Windows (NSIS). System-managed Linux installs (Arch/Omarchy `pacman` packages, `/usr/bin`) elevate through `pkexec`, so your desktop's Polkit password dialog appears and Termivex reopens on the new version — no copy-paste commands.

---

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+K` / `Cmd+K` | Open / close fuzzy Command Palette |
| `Ctrl+Shift+A` / `Cmd+Shift+A` | Toggle Right AI Agent Sidebar |
| `Ctrl+Shift+K` / `Cmd+Shift+K` | Global AI Agent Kill Switch (stop all active agents & revoke tokens) |
| `Ctrl+Shift+T` / `Cmd+T` | Open a new local terminal tab |
| `Ctrl+Shift+W` / `Cmd+W` | Close focused pane (or tab if single pane) |
| `Ctrl+Shift+E` / `Cmd+D` | Split focused pane right (horizontal) |
| `Ctrl+Shift+O` / `Cmd+Shift+D` | Split focused pane down (vertical) |
| `Ctrl+Shift+]` / `Cmd+]` | Focus next split pane |
| `Ctrl+Shift+[` / `Cmd+[` | Focus previous split pane |
| `Ctrl+Shift+I` / `Cmd+Shift+I` | Toggle broadcast input across panes |
| `Ctrl+Shift+B` / `Cmd+B` | Toggle sidebar collapse (in Vault view) |
| `Ctrl+Shift+F` / `Cmd+F` | Toggle in-terminal search |
| `Ctrl+Shift+C` / `Cmd+C` | Copy selection or visible terminal screen |
| `Ctrl+Shift+V` / `Cmd+V` | Smart paste into focused pane (or all broadcasting panes) |
| `Shift+PageUp` / `Shift+PageDown` | Scroll terminal history |
| `Esc` | Close active modal or dismiss notification banner |

---

### CLI, `tvx` Agent Broker & `ssh://` URL Usage

```bash
# Connect to a saved Vault host or ~/.ssh/config alias (reuses running Termivex window)
termivex connect prod-api

# Open dual-pane SFTP directly connected to a host
termivex open --sftp prod-api

# Open an ssh:// URI (or click ssh:// links in your browser/docs)
termivex ssh://deploy@10.0.0.10:2222

# Register Termivex as your OS ssh:// URL handler (Linux / Windows / macOS)
termivex register-ssh-handler

# Zero-Trust Agent Broker CLI (inside a Termivex agent session)
tvx hosts
tvx status prod-api
tvx run prod-api -- "uptime && df -h /"
tvx mcp   # Pure-Rust MCP JSON-RPC 2.0 stdio server (auto-injected per chat session)
```

---

## Architecture

Termivex is organized as a clean 6-crate Cargo workspace separating core infrastructure, terminal emulation, updater, broker CLI, and GPUI desktop UI:

```text
crates/
├── termivex-core/      # UI-agnostic engine (SQLite VaultDb, Crypto/Keyring, SSH/TOFU, PTY, SFTP, Tunnels, Agent Broker & Chat)
├── termivex-terminal/  # VT100/xterm emulator (alacritty_terminal), warm-dark ANSI palette, OSC 9;9 & 7, key encoder
├── termivex-updater/   # GitHub Releases updater with ETag caching, SHA-256 verification & 1-click Polkit/NSIS/macOS install
├── termivex-cli/       # `tvx` Agent Broker CLI, `tvx mcp` stdio server & Direct-SSH Guard shims
├── termivex-app/       # Native GPU-accelerated desktop application built with GPUI Kit
└── xtask/              # Workspace automation (`cargo xtask gen-agent-docs`)
```

---

## Installation

### Prebuilt Binaries
Download the latest release for **Windows (NSIS installer)**, **macOS (Apple Silicon & Intel `.dmg`)**, **Linux (`.tar.gz`)**, or **Arch Linux / Omarchy (`.pkg.tar.zst`)** from the [GitHub Releases](https://github.com/chestserva/termivex/releases) page. Every package bundles both **`termivex`** and **`tvx`**.

### Arch Linux / Omarchy / CachyOS
Install directly from the release package:
```bash
sudo pacman -U termivex-*-x86_64.pkg.tar.zst
```
Or build locally from source:
```bash
git clone https://github.com/chestserva/termivex.git
cd termivex/packaging/arch
makepkg -si
```

### Build from Source

**Prerequisites:**
- **Rust stable** (`1.100+`, edition 2024)
- **Linux system libraries**: Vulkan loader, `libxkbcommon`, `libxcb`, `wayland`, `fontconfig`, `pkg-config`, `openssl` / `dbus` (for Secret Service keyring)

```bash
git clone https://github.com/chestserva/termivex.git
cd termivex
cargo build --release --bin termivex --bin tvx
./target/release/termivex
```

---

## Development & Testing

```bash
# Format code
cargo fmt --all

# Lint workspace (zero warnings enforced)
cargo clippy --workspace --all-targets -- -D warnings

# Run full workspace test suite (core, terminal, updater, app)
cargo test --workspace
```

---

## Acknowledgments

Termivex is made possible by the Rust open-source ecosystem. Special thanks to the authors and maintainers of:

- **[Alacritty (`alacritty_terminal`)](https://github.com/alacritty/alacritty)** *(Apache-2.0)* — VT100/xterm terminal emulation engine
- **[Zed GPUI](https://github.com/zed-industries/zed)** & **[gpui-kit](https://crates.io/crates/gpui-kit)** *(Apache-2.0)* — GPU-accelerated native Rust UI framework and components
- **[russh](https://github.com/Eugeny/russh)** & **[russh-sftp](https://crates.io/crates/russh-sftp)** *(Apache-2.0)* — Pure-Rust async SSH and SFTP protocol implementation
- **[portable-pty (WezTerm)](https://github.com/wezterm/wezterm)** *(MIT)* — Cross-platform native PTY support
- **[Lucide Icons](https://lucide.dev)** *(ISC)* — Crisp monochrome vector iconography

## Contributing

Contributions, bug reports, and feature suggestions are welcome. Please review [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request.

## Security

If you discover a security vulnerability, please report it responsibly following [SECURITY.md](SECURITY.md).

## License

Termivex is open-source software licensed under the [MIT License](LICENSE).
