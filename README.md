<div align="center">
  <img src="assets/icons/icon.svg" alt="Termivex Logo" width="96" height="96" />
  <h1>Termivex</h1>
  <p><strong>Native GPU-accelerated SSH, SFTP, Keychain, Port Forwarding &amp; Terminal Manager built in 100% pure Rust.</strong></p>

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
  <img src="assets/social-preview.png" alt="Termivex — Native GPU-accelerated SSH & Terminal Manager" width="820" />
</div>

---

## Overview

**Termivex** is a fast, native desktop SSH client, SFTP file manager, tunnel controller, and local terminal built entirely in **Rust** using **GPUI** (Zed's GPU-accelerated UI framework) and **`alacritty_terminal`**.

There is no Electron, no WebView2/WebKitGTK, and no Node.js runtime — just a single native binary with crisp typography, strict fixed-cell GPU terminal rendering, low memory usage, and instant startup on Linux, Windows, and macOS.

---

## Key Features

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
- **Live Linux Server Status Bar**: Compact bottom bar showing real-time **CPU**, **RAM**, **Disk (`/`)**, **Load Average**, and **Uptime** fetched over a separate exec channel on the existing SSH connection (reading `/proc` and `df` — zero extra packages or TCP connections), automatically pausing when the tab is hidden, gracefully hiding on non-Linux hosts, with per-host opt-out and configurable poll interval.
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

### AI Agent Hub & Broker (Bring Your Own Agent)
- **Zero Bundled Models or API Keys**: Termivex never ships an LLM, never asks for your AI API keys, and never silently installs binaries. Instead, the **Agents** sidebar lets you connect your own installed AI coding agents (**Claude Code**, **OpenAI Codex CLI**, **OpenCode**, **Pi**, **Oh My Pi**, **Antigravity CLI**, or custom CLI agents) to your SSH infrastructure through Termivex's local **Agent Broker** (`tvx` CLI).
- **Native Chat UI & Resizable Agent Sidebar**: Chat directly with any installed harness in a dynamically resizable right sidebar (`340px–960px`, persisted across restarts) or full-screen **Agents Mode** with live model discovery, reasoning effort & permission popovers, `Ctrl+V` screenshot/file paste, Markdown rendering with elevated Code Cards, live `Working for Ns` + grouped activity timelines, visible scrollbar, Jump-to-Latest, right-edge Message Rail ticks, and SQLite chat persistence.
- **Universal Slash Command Menu (`/` and `$`)**: Shared GPUI slash command picker across all chat harnesses combining Termivex broker commands (`/hosts`, `/access`, `/audit`, `/kill`, `/new`, `/clear`, `/model`, `/effort`, `/plan`, `/stop`), live zero-cost agent catalogs (Claude `control_request: initialize` + `system/init`, generic ACP `available_commands_update` for `omp`/`opencode`/`agy`, Pi `--mode rpc` `get_commands`, Codex `app-server` `skills/list`), and defensively scanned `SKILL.md` folders driven by `[harnesses.commands]` profiles in `agents/harnesses.toml`. Terminal-mode PTY tabs are untouched so each CLI's native TUI slash menu works as expected.
- **Structured Chat Transports & `tvx mcp`**: Each harness runs over its own structured protocol — Claude `stream-json`, Codex `app-server` JSON-RPC, Pi `--mode rpc`, and generic ACP (`omp`, `opencode`, `antigravity-cli`) — with session resume and clean cancellation. Every chat session gets the built-in `tvx mcp` stdio server injected for that session only (Claude `--mcp-config`, Codex `config.mcp_servers`, ACP `mcpServers`), exposing the Termivex Broker tools natively without touching your global agent configs.
- **ACP Registry & `@` Mentions**: Browse agents from the official ACP Registry in the Agent Hub, with each agent's install command (`npx`, `uvx`, or release archive) shown for you to run — nothing is downloaded automatically — and type `@` in the composer to attach workspace files or Vault host aliases to a prompt. Skill folders are re-scanned whenever the Termivex window regains focus.
- **Per-Host Access Control & Risk Guard**: Every Vault host defaults to `None` (invisible to agents) and can be explicitly granted `ReadOnly`, `Propose`, `Ask`, or `Auto` access (`production`/`prod`-tagged hosts are automatically capped at `Ask`). Risky commands (`rm -rf`, `systemctl stop/restart`, `docker rm`, `reboot`, `chmod -R`, etc.) always require explicit native confirmation, outputs are redacted for secrets before reaching any agent, and a global **Kill Switch (`Ctrl+Shift+K` / `Cmd+Shift+K`)** immediately cancels active agent operations.
- **Guided Agent Hub**: Detects installed harnesses across your login-shell `PATH`, checks prerequisites (e.g., Node.js version), warns on legacy package or multi-binary conflicts, previews remote installer scripts before running, and types install commands into a Termivex terminal **without auto-pressing Enter**.

<!-- AGENTS_TABLE_START -->
| Agent Harness | License | Adapter | Recommended Install | Guide |
| --- | --- | --- | --- | --- |
| [Claude Code](https://code.claude.com) | Proprietary | `mcp` | Native Installer (Recommended) | [docs/agents/claude-code.md](docs/agents/claude-code.md) |
| [OpenAI Codex CLI](https://github.com/openai/codex) | Apache-2.0 | `mcp` | Standalone Installer (Recommended) | [docs/agents/codex.md](docs/agents/codex.md) |
| [OpenCode](https://opencode.ai) | MIT | `mcp` | Install Script V2 (Recommended) | [docs/agents/opencode.md](docs/agents/opencode.md) |
| [Pi Coding Agent](https://pi.dev) | MIT | `cli` | Official Installer (Recommended) | [docs/agents/pi.md](docs/agents/pi.md) |
| [omp (Oh My Pi)](https://omp.sh) | MIT | `mcp` / `acp` | Install Script (SHA-256 verified, Recommended) | [docs/agents/omp.md](docs/agents/omp.md) |
| [Antigravity CLI](https://antigravity.google/product/antigravity-cli) | Proprietary | `mcp` / `acp` | Official Installer (Recommended) | [docs/agents/antigravity-cli.md](docs/agents/antigravity-cli.md) |
<!-- AGENTS_TABLE_END -->

---

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+K` / `Cmd+K` | Open / close fuzzy Command Palette |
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

### CLI & `ssh://` URL Usage

```bash
# Connect to a saved Vault host or ~/.ssh/config alias (reuses running Termivex window)
termivex connect prod-api

# Open dual-pane SFTP directly connected to a host
termivex open --sftp prod-api

# Open an ssh:// URI (or click ssh:// links in your browser/docs)
termivex ssh://deploy@10.0.0.10:2222

# Register Termivex as your OS ssh:// URL handler (Linux / Windows / macOS)
termivex register-ssh-handler
```

---

## Architecture

Termivex is organized as a clean 4-crate Cargo workspace separating core infrastructure logic from the GPUI desktop layer:

```text
crates/
├── termivex-core/      # UI-agnostic engine (SQLite VaultDb, Crypto/Keyring, SSH/TOFU, PTY, SFTP, Tunnels, Files)
├── termivex-terminal/  # VT100/xterm emulator (alacritty_terminal), warm-dark ANSI palette, OSC 9;9 & 7, key encoder
├── termivex-updater/   # GitHub Releases updater with ETag caching & SHA-256 checksum verification
└── termivex-app/       # Native GPU-accelerated desktop application built with GPUI Kit
```

---

## Installation

### Prebuilt Binaries
Download the latest release for **Windows (NSIS installer)**, **macOS (Apple Silicon & Intel `.dmg`)**, **Linux (`.tar.gz`)**, or **Arch Linux (`.pkg.tar.zst`)** from the [GitHub Releases](https://github.com/chestserva/termivex/releases) page.

### Arch Linux / CachyOS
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
cargo run --release --bin termivex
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
