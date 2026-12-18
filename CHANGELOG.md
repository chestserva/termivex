# Changelog

All notable changes to **Termivex** will be documented in this file.

## [0.3.11] - 2026-12-19

New **Tunnel Hex Core** brand icon, HD desktop UI polish, and updated README with an interactive 1:1 live-data demo GIF.

### Added & Changed
- **New Brand Icon (`Tunnel Hex Core`)**:
  - Replaced all app icons (`assets/icons/icon.png`, `32/64/128/256/512.png`, `icon.ico`) with the new brushed-titanium hexagonal tunnel & terracotta `>_` emblem on a clean transparent superellipse silhouette, and upgraded the embedded in-app titlebar logo to `128x128` for crisp HiDPI rendering.
- **HD UI Polish Across Vault, Terminal & AI Chat (`termivex-app`)**:
  - Standardized page header CTAs to `.hd()` (`32px`) and toolbar controls to `.hd_compact()` / `.hd_icon()` across Hosts, Projects, Keychain, Port Forwarding, Snippets, and SFTP.
  - Added a 3px terracotta left accent indicator on active sidebar navigation items, vertical group dividers in the terminal workspace action bar, mini progress gauges (`CPU`, `RAM`, `DISK`) in the Linux Server Status Bar, subtle elevation/border polish on Host cards and the AI composer card, and crisp vector attachment badges in chat bubbles.
- **README & GitHub Repo Showcase (`README.md`, `assets/demo.gif`)**:
  - Replaced the outdated `v0.3.1` static `social-preview.png` with a lightweight 1:1 (`760x760`, 233 KB) animated demo GIF (`assets/demo.gif`) showcasing Vault hosts, native SSH terminal telemetry, and Claude Code live screen context + interactive approval cards, and updated feature docs to match `v0.3.11`.

## [0.3.10] - 2026-12-18

Live workspace & terminal screen awareness for AI agents, unified Agent titlebar switcher, and clean Antigravity model + effort selection.

### Added & Changed
- **Live Workspace & Redacted Terminal Screen Context (`termivex-core`, `termivex-app`)**:
  - Added per-turn `live_context` across all AI harnesses (`claude-code`, `codex`, `opencode`, `pi`, `omp`, `antigravity-cli`), automatically sharing the active tab, open tabs, CWD, split panes, open side panels (`Files` / `Docker`), live server metrics, active Vault page, and the last 60 non-empty lines of the focused terminal screen on every turn (fresh and resumed).
  - Screen contents pass through `redact_secrets()` before leaving Termivex and honor Zero-Trust host policies (Vault hosts with `agent_access = None` keep screen output hidden).
  - Added a clickable **`Screen On / Screen Off / Screen Locked`** toggle pill in the chat composer footer strip.
- **Unified `[ Agent | Columns ]` Segmented Pill (`termivex-app`)**:
  - Combined the previously separate `Agents Mode` and right-sidebar icon buttons into a single recessed segmented control with clear tooltips and high-contrast solid terracotta active states for either Docked Sidebar (`Ctrl+Shift+A`) or Full-Screen Agents Mode.
- **Deduplicated Antigravity CLI Models & Context-Aware `Effort` Bar (`termivex-core`, `termivex-app`)**:
  - Grouped tiered Antigravity models (`Gemini 4 Hydrogen`, `Gemini 4 Carbon`, `Gemini 4 Neon`, `Claude Opus 5.5`, `Claude Sonnet 5.5`) into single clean model rows controlled by the `Effort` bar, resolving `(model, effort)` back to the exact CLI tier ID on send and hiding the `Effort` bar for single-tier models like `Orchestrator (Neon)`.

## [0.3.9] - 2026-12-18

Native rounded client-side window polish matching OS desktop aesthetics.

### Changed & Fixed
- **Rounded Client-Side Window Corners & Subtle Frame Rim (`termivex-app`)**:
  - Set `theme.window_radius = 10px` and `theme.window_border` so floating Linux Wayland/X11 windows render smooth OS-style rounded corners with transparent corner masks, soft drop shadows, concentric top-right Close-button rounding, and automatic square edges when maximized or tiled.
  - Propagated `window_corner_radii(window, cx)` across all corner-touching surfaces (root frame, Vault sidebar & views, Terminal Workspace & Server Status Bar, Files/Docker side panels, right Agent Drawer, and full-screen Agents Mode) so no square backgrounds bleed through the bottom corners.

## [0.3.8] - 2026-12-18

Terminal keyboard input hotfix restoring shell `Tab` autocompletion and `Shift+Tab` / `Ctrl+C` reliability.

### Fixed
- **Terminal `Tab` / `Shift+Tab` / `Ctrl+C` Key Capture (`termivex-app`)**:
  - Added a dedicated `"Terminal"` key context on `TerminalView` with explicit `SendTab`, `SendBackTab`, and `SendCtrlC` actions bound above `gpui-base`'s `Root` focus-traversal (`Tab` / `TabPrev`) and `Copy` (`Ctrl+C`) bindings.
  - Pressing `Tab` inside a focused local or SSH terminal now sends `\t` directly to the shell for autocomplete (instead of moving focus to the titlebar `+` button), while `Shift+Tab` sends `\x1b[Z` and `Ctrl+C` reliably sends SIGINT (`\x03`). Focus traversal and copy continue to work normally in dialogs, forms, and the inline terminal search bar.

## [0.3.7] - 2026-12-07

Linux Wayland / KDE Plasma desktop integration & build reliability release.

### Fixed
- **Unified Client-Side Titlebar & Native Wayland App Icon (`termivex-app`)**:
  - Requested client-side window decorations (`WindowDecorations::Client`) and set `app_id = "termivex"` + window title `"Termivex"` in `WindowOptions`, eliminating the duplicate KDE Plasma / KWin server-side titlebar and generic Wayland `W` placeholder icon while showing Termivex's real icon in the taskbar, panel, and Alt+Tab switcher.
  - Adjusted `TitleBar` right padding so native `Minimize / Maximize / Close` window controls sit flush with the top-right corner across Linux and Windows (and preserve macOS traffic-light clearance).
- **CachyOS / Arch Build Fix (`.cargo/config.toml`)**:
  - Set `AWS_LC_SYS_USE_SYSTEM = "0"` so `aws-lc-sys` always builds its vendored, symbol-prefixed static library instead of colliding with `/usr/lib/libcrypto.so` (OpenSSL) on distros that ship a system `aws-lc` package.

## [0.3.6] - 2026-12-07

Interactive Claude Code permission approvals in native chat (`Ask` & `Accept Edits` modes).

### Added & Fixed
- **Interactive Claude Code Tool Approval Cards (`termivex-core`)**:
  - Upgraded the Claude Code chat transport to bidirectional SDK `stream-json` (`--input-format stream-json --output-format stream-json --permission-prompt-tool stdio`) with `control_request` / `control_response` handling.
  - Whenever Claude Code requests permission for any tool in `Ask` / `Accept Edits` mode (MCP tools such as `cua-driver`, `Bash`, `Edit`/`Write`, `WebFetch`/`WebSearch`, etc.), Termivex now displays its native inline Approval Card (**Allow once**, **Allow for session**, **Always allow**, **Deny**) instead of Claude Code auto-denying the tool call.
  - Supports graceful `control_request: interrupt` cancellation and `control_cancel_request` cleanup, while sending the prompt over stdin (eliminating argv length and variadic-flag limits).

## [0.3.5] - 2026-12-07

Hotfix release restoring compatibility with recent **Claude Code CLI** releases (`--allowedTools` / `--mcp-config` variadic option parsing).

### Fixed
- **Claude Code Native Chat CLI Arguments (`termivex-core`)**:
  - Terminated Claude Code option parsing with `--` before the user prompt so variadic flags (`--allowedTools <tools...>`, `--mcp-config <configs...>`) never swallow the prompt (fixing `"<prompt>" was read as a value of --allowedTools, not as a prompt`), and prompts starting with `-` are passed safely.
  - Merged session-scoped `mcp__termivex__*` permissions into a single comma-separated `--allowedTools` value (`Bash(tvx:*),mcp__termivex__*`) when injecting `tvx mcp` via `--mcp-config`.

## [0.3.4] - 2026-12-04

Quality-of-life & reliability release polishing the 1-click updater, Windows fresh-install experience, and desktop notifications.

### Added
- **Parallel Multi-Connection Update Downloader (`termivex-updater`)**:
  - Automatically probes GitHub Releases CDN for HTTP `Range` support and downloads release binaries over 6 independent concurrent TCP streams with per-chunk retry, live aggregate progress, automatic single-stream fallback, and streaming SHA-256 verification.
  - Replaced the fixed 30-second total request timeout on binary downloads with `connect_timeout(30s)` + `read_timeout(60s)` so busy or slower connections never abort mid-download.
- **Self-Contained Windows NSIS Installer (App-Local VC++ Runtime)**:
  - Bundled official Microsoft Visual C++ CRT redistributable DLLs (`vcruntime140.dll`, `vcruntime140_1.dll`, `msvcp140.dll`) next to `termivex.exe` and `tvx.exe` so fresh Windows 10/11 installations launch out of the box without requiring a separate VC++ Redistributable install (still per-user, no UAC/admin prompt).
- **Auto-Dismissing Notification Banners**:
  - Top info and error banners now automatically dismiss after 5 seconds (with generation tracking so newer notifications are never cleared early), while keeping manual `Dismiss` and `Esc`.

### Changed & Fixed
- **Polite, Non-Technical Updater Notices**: Replaced raw HTTP/transport error strings in the Update modal with clear, gentle end-user messages (`Couldn't Complete Update` / `Try Again`).
- **Cleaner Recordings UI**: Removed the redundant "`asciinema` command not found on PATH" warning banner from the Recordings view and Start Recording modal since Termivex provides native built-in recording and Replay.

## [0.3.3] - 2026-12-04

Major feature release introducing **Bring-Your-Own AI Agent Harnesses**, a **Zero-Trust Local Agent Broker (`tvx` & `tvx mcp`)**, a native GPU-accelerated **AI Chat UI & Full-Screen Agents Mode**, a **Universal Slash Command & Live `/mcp` System**, and a **True 1-Click Arch Linux / Omarchy Polkit Updater**.

### Added
- **Zero-Trust AI Agent Broker, Guided Agent Hub & `tvx` CLI**:
  - Local user-only Agent Broker (`termivex-core::agent`) connecting external AI coding harnesses to your Vault SSH hosts without ever exposing SSH credentials, passwords, or private keys to any model or subprocess.
  - Per-host **Host Permissions Matrix** (`None` default, `ReadOnly`, `Propose`, `Ask`, `Auto`, with `production`/`prod`-tagged hosts capped at `Ask`), bulk-by-tag access updates, **Risk Guard** destructive-command detection (`rm -rf`, `systemctl stop/restart`, `docker rm`, `reboot`, `chmod -R`, etc.), automatic **secret redaction** on tool outputs, an encrypted **Audit Log Viewer**, and a **Global Kill Switch (`Ctrl+Shift+K` / `Cmd+Shift+K`)** that immediately cancels active operations and revokes broker session tokens.
  - Standalone `tvx` CLI (`crates/termivex-cli`) exposing brokered SSH operations (`tvx hosts`, `tvx check`, `tvx status`, `tvx run`, `tvx run-many`, `tvx read`, `tvx propose-edit`, `tvx docker`).
  - Guided **Agents** hub backed by `agents/harnesses.toml` supporting 6 built-in harnesses (**Claude Code**, **OpenAI Codex CLI**, **OpenCode**, **Pi**, **Oh My Pi / `omp`**, **Antigravity CLI**) with official full-color brand icons, custom CLI agent registration (`custom_agents` DB), login-shell `PATH` & prerequisite inspection, conflict warnings, safe installer script preview (typed into a Termivex terminal without auto-pressing Enter), browse-only official **ACP Registry** (`cdn.agentclientprotocol.com`) discovery showing install commands, `cargo xtask gen-agent-docs`, and weekly manifest CI validation.
- **Native AI Chat UI, Full-Screen Agents Mode & Resizable Right Agent Sidebar**:
  - Dynamically resizable right Agent Sidebar (`Ctrl+Shift+A` / `Cmd+Shift+A`, `340px–960px`, persisted in SQLite `app_settings`) and dedicated full-screen **Agents Mode** with persistent SQLite chat threads (`agent_chat_threads`), Default Harness & Default Permission persistence, live zero-hardcoded model discovery directly from all 6 CLIs, reasoning effort & permission popovers, `Enter` send / `Shift+Enter` newline, and `Ctrl+V` screenshot/file paste with attachment thumbnails.
  - Native GPUI Markdown rendering with elevated Code Cards & copy checkmark feedback, live `Working for Ns` clock & collapsible grouped activity timelines, circular GPU-rendered Context progress ring, visible vertical scrollbar, automatic scroll-to-latest on open & Jump-to-Latest (`↓`) button, and a compact single-line harness header.
- **Built-in `tvx mcp` Stdio Server & Hybrid Structured Transports**:
  - Added `tvx mcp` pure-Rust MCP JSON-RPC 2.0 stdio server exposing all 8 Termivex Broker tools natively (`termivex_hosts`, `termivex_check`, `termivex_status`, `termivex_run`, `termivex_run_many`, `termivex_read`, `termivex_propose_edit`, `termivex_docker`), automatically injected per session for Claude Code (`--mcp-config`), Codex (`config.mcp_servers` + `env_vars` so broker tokens never appear in argv), and ACP sessions (`mcpServers`) without modifying global user configs.
  - Upgraded chat turn execution to hybrid structured transports: Claude `stream-json`, Codex `app-server` JSON-RPC (`thread/start|resume` → `turn/start`, `turn/interrupt` cancel), Pi `--mode rpc` (with `--session-id` resume), and generic ACP JSON-RPC stdio (`omp`, `opencode`, `antigravity-cli`).
- **Universal Slash Command Menu (`/` & `$`), Live `/mcp` Panel & `@` Mentions**:
  - Data-driven `[harnesses.commands]` profiles in `agents/harnesses.toml` supporting zero-cost per-transport command catalog discovery: Claude Code (`control_request: initialize` + live `system/init` & `commands_changed` + `.claude/commands/**/*.md` fallback), generic ACP (`available_commands_update` verified on `omp`, `opencode`, and `antigravity-cli`), Pi (`pi --mode rpc` `get_commands`), and Codex (`codex app-server` `skills/list` + `$name` skills + `/goal`).
  - Defensive `SKILL.md` folder scanner (no symlinks, depth ≤ 24, ≤ 1,000 files, ≤ 256 KB per file) with root-mtime cache invalidation, automatic rescan on window focus, and bounded/orphan-free process-group probes (max 2 concurrent, 10s timeout).
  - Shared GPUI Slash Command Picker anchored above the chat composer (`COMMANDS` header + harness badge, `Termivex` / `Agent` / `Skills` sections, prefix + fuzzy filtering, `↑`/`↓`/`Tab`/`Enter`/`Esc` + mouse selection) with direct routing for Termivex host commands (`/hosts`, `/access`, `/audit`, `/kill`, `/new`, `/clear`, `/model`, `/effort`, `/plan`, `/stop`). Terminal-mode PTY tabs remain unaffected.
  - Added Orca-style live streaming **`/mcp`** server drawer with per-server toggle switches and **`@` File & Vault Host Mention Picker**.
- **Hard Read-Only Hosts & Direct-SSH Guard**:
  - `read-only` hosts now refuse anything outside the curated safe read-only commands outright (no approval path), as well as `propose_edit` and Docker `start`/`stop`/`restart`. Raise a host to `ask` to allow changes with approval.
  - Agent sessions get `ssh`/`scp`/`sftp` guard shims (the `tvx` binary) first on `PATH`. Destinations are resolved through `ssh -G` (config aliases, ProxyJump) and DNS; any Vault host — including hosts hidden from agents — is refused with a pointer to `tvx run`, and the attempt is written to the agent audit log. Other destinations (e.g. `git@github.com`) pass through untouched. Defense in depth: calling `/usr/bin/ssh` by absolute path is not intercepted.
- **Real Interactive Approval Prompts for ACP & Codex Chat**:
  - ACP `session/request_permission` and Codex `app-server` approval requests (commands, file changes, extra sandbox permissions, message-only MCP confirmations) now pause the turn and show an inline approval card above the composer with the harness's own choices (Allow once / Allow for session / Deny).
  - Permission modes: **Ask** prompts for everything (Codex `approvalPolicy: untrusted`); **Accept Edits** auto-allows file edits and read-only tools but still asks for commands (Codex `on-request`); **Full Access** auto-allows (Codex `never` + `danger-full-access`). Stop/cancel answers pending prompts as cancelled.
- **True 1-Click Arch Linux / Omarchy Polkit Updater & Auto-Relaunch**:
  - Replaced manual `sudo pacman -U` copy-command fallback on Arch Linux / Omarchy and read-only Linux installs with native `pkexec` privilege elevation (`pkexec pacman -U --noconfirm <pkg>` / `pkexec install -m 0755`), triggering the desktop Polkit password dialog and automatically relaunching the updated Termivex binary cleanly detached.

### Changed & Fixed
- **Windows 11 Titlebar Click Fix**: Occluded interactive titlebar control clusters (Termivex home/vault button, open tabs, tab close buttons, `+`, Agents Mode, and right sidebar toggle) from `WindowControlArea::Drag` so Windows `WM_NCHITTEST` routes clicks as normal client controls instead of entering the `HTCAPTION` window-drag loop, while keeping the empty titlebar spacer draggable and double-click maximizable. Clicking the Termivex home button also ensures the left sidebar is expanded.
- **Release Packaging Bundles `tvx` Everywhere**: Linux `.tar.gz`, Arch `.pkg.tar.zst`, AUR `PKGBUILD`s, macOS `.app`/`.dmg`, and the Windows NSIS installer now build and ship both `termivex` and `tvx`.
- **ACP History Replay & Subprocess Environment Isolation**: Prevented ACP `session/load` history replay from rendering as the active turn's assistant reply, and stripped inherited host-app environment variables so spawned harnesses never misreport to a parent editor.

## [0.3.2] - 2026-12-04

Major feature release delivering all three roadmap phases (11 major capabilities) in 100% pure Rust with zero new external crate dependencies, full backward compatibility with existing vaults, and a standardized crisp UI pass across the desktop app.

### Added
- **`ssh://` URL Handler, CLI Entry Point & Single-Instance IPC**:
  - Added CLI subcommands: `termivex connect <host-alias>`, `termivex open --sftp <host-alias>`, `termivex ssh://[user@]host[:port]`, `termivex register-ssh-handler`, `--help`, and `--version`.
  - Local user-only single-instance IPC (owner-only `0600` Unix domain socket on Linux/macOS; loopback TCP + random 256-bit secret token on Windows) forwards CLI & `ssh://` URL invocations directly to an already-running Termivex window.
  - Cross-platform OS URL scheme registration (`xdg-mime` + `.desktop` on Linux, `HKCU\Software\Classes\ssh` on Windows, `CFBundleURLTypes` + `lsregister` on macOS) and updated `packaging/arch/termivex.desktop` + macOS `Info.plist`.
- **Snippet Template Variables & Multi-Host Execution**:
  - Added `{{var}}` and `{{var:default}}` template variable parsing & rendering (while safely ignoring Go templates like `{{json .}}`).
  - Added interactive **Run Snippet** modal with variable inputs, live rendered preview, segmented `Active Terminal | Multi-Host Exec` switcher, multi-host Vault + `~/.ssh/config` selector, concurrent SSH execution (`SshManager::run_oneshot_exec`), and per-host exit status / stdout / stderr result cards with copy support.
- **Command Palette (`Ctrl+K` / `Cmd+K`)**:
  - Zero-dependency fuzzy matcher and keyboard-driven palette (`↑`/`↓`, `Enter`, `Esc`) searching open terminal tabs, saved Vault hosts, `~/.ssh/config` hosts, snippets, local projects, and workspace/app actions.
- **Opt-In Session Recording (asciinema v2 `.cast`) & Recordings Library**:
  - Records any local or SSH terminal pane to standard asciinema v2 `.cast` files with owner-only file permissions (`0600` / Windows owner-only ACL).
  - Explicit pre-recording security notice modal (warning that echoed secrets/tokens are captured), editable output path, live `REC · MM:SS` timer in the workspace action bar and multi-pane headers, and automatic file finalization on stop or pane/tab close.
  - Added dedicated **Recordings** sidebar tab listing all saved `.cast` files with metadata (duration, dimensions, size, timestamp), **built-in in-app Replay** (no external CLI required), external `asciinema play` launch, explicit warning banner + OS install command when `asciinema` is missing from `PATH`, Open Folder, Copy Path, and Delete.
- **SSH Agent, Agent Forwarding & FIDO2 Hardware Keys**:
  - Cross-platform local SSH Agent authentication (`SSH_AUTH_SOCK` + 1Password & Bitwarden socket auto-discovery on Linux/macOS; OpenSSH Agent named pipe & PuTTY Pageant on Windows) via new **SSH Agent** Auth Method in HostForm and automatic agent support for `~/.ssh/config` hosts.
  - Per-host **SSH Agent Forwarding** (`forward_agent`, strictly **off by default** with an explicit security warning in HostForm; unsolicited server forwarding channels are explicitly rejected when disabled).
  - Live **System SSH Agent** identity panel in Keychain highlighting **FIDO2 hardware security keys** (`sk-ssh-ed25519@openssh.com`, `sk-ecdsa-sha2-nistp256@openssh.com`) loaded in the agent, plus clear guidance when attempting to load raw `sk-*` key files without an agent.
- **Docker & Podman Side Panel**:
  - Auto-detects `docker` or `podman` over an existing SSH connection, parses Docker NDJSON (`docker ps -a --format '{{json .}}'`) and Podman JSON output, and surfaces clear actionable errors when the user lacks `/var/run/docker.sock` permission or the daemon is stopped.
  - Live streaming container logs (`logs -f --tail 200`) over an independent cancellable SSH exec channel, start/stop/restart with inline confirmation and strict container ID validation, and one-click **Exec** opening an interactive container shell (`bash` → `sh` fallback) as a new terminal tab reusing the live SSH connection.
- **Server Status Bar (Linux SSH Hosts)**:
  - Compact 26px bottom bar in active Linux SSH tabs showing live **CPU %**, **RAM**, **Disk (`/`)**, **Load Average**, and **Uptime** collected over a separate SSH exec channel (`SshManager::exec_on_session`) from `/proc` and `df -Pk /`.
  - Visibility-aware polling automatically pauses when tabs are hidden or disconnected, detects non-Linux hosts gracefully and hides the bar, and supports per-host opt-out and configurable poll intervals (`2s / 3s / 5s / 10s` quick toggle + HostForm settings).
- **End-to-End Encrypted Cloud Sync (User-Owned Storage)**:
  - Client-side zero-knowledge vault sync over **S3-compatible** (AWS S3, Cloudflare R2, MinIO with pure-Rust AWS SigV4), **WebDAV** (HTTPS + Basic Auth), and **Git repositories** (`git` CLI with `GIT_TERMINAL_PROMPT=0`), reusing the encrypted `.tvex` format (`Argon2id + ChaCha20-Poly1305`) with a sync passphrase separate from the OS keyring (in-memory per session by default, with optional opt-in OS Keyring storage).
  - Lossless per-record 3-way merge and interactive conflict resolution modal (`Keep Local` / `Keep Remote` / `Keep Both`), backed by local encrypted `sync_config` and `sync_state` tables.
  - Added security documentation in `docs/sync-threat-model.md`.
- **Split Panes & Broadcast Input**:
  - Arbitrary horizontal and vertical split panes per tab with resizable dividers, per-pane focus borders, compact pane headers (status dot, title, `PROD` badge, `BCAST` toggle, close button), independent per-pane auto-reconnect overlays, and a searchable **Split Host** picker modal (Local Shell, Vault hosts, and `~/.ssh/config`).
  - **Broadcast Input** (`Ctrl+Shift+I` / `Cmd+Shift+I`) routing typed keystrokes, snippets, and bracketed pastes simultaneously across selected panes, paired with a high-visibility `"Broadcasting to N panes"` banner, 1-click Stop button, and a **Production Safety Guard** confirmation modal whenever any `production`/`prod`-tagged host is included.
  - Keyboard shortcuts for splitting (`Ctrl+Shift+E`/`Cmd+D` right, `Ctrl+Shift+O`/`Cmd+Shift+D` down), cycling focus (`Ctrl+Shift+]`/`[` or `Cmd+]`/`[`), closing the focused pane (`Ctrl+Shift+W`/`Cmd+W`), and toggling broadcast (`Ctrl+Shift+I`/`Cmd+Shift+I`).
- **Auto-Reconnect & tmux / zellij Integration**:
  - Configurable per-host SSH keepalive interval (default `15s`) and cross-platform wake-from-sleep session probing.
  - Exponential backoff auto-reconnect (`1s → 30s`) with interactive passphrase and keyboard-interactive 2FA prompting (`AuthPrompt` modal), preserving existing terminal scrollback behind a non-blocking `"Reconnecting… (attempt n)"` overlay with **Retry Now** and **Cancel** buttons.
  - Per-host **Attach to tmux / zellij session** option (`tmux new-session -A -s <name>` / `zellij attach -c <name>`) with sanitized session names, clean fallback to plain shell, and a one-time notice when the multiplexer is missing on the server.
- **SSH Client Import Wizard**: Import hosts, groups/folders, `ProxyJump` chains, and SSH keys from **OpenSSH Config** (`Include`, wildcards, negation, quoting, `ProxyJump`, `ProxyCommand`, `IdentityFile`), **PuTTY** (UTF-8 / UTF-16 LE `.reg` exports & `~/.putty/sessions/`), **MobaXterm** (`.mxtsessions`), and **WindTerm** (`user.sessions`). Includes duplicate detection by `(host, port, user)`, choice to import keys into Keychain (fingerprint-deduplicated) or link by filesystem path, dry-run mode, and a per-host summary report.
- **Redesigned Sidebar Footer**: Replaced ambiguous sidebar Export/Import controls with clear **Backup Vault / Restore Vault (`.tvex`)** rows and a compact version/update status pill.
- **Linked Identity Files & Vault `ProxyCommand`**: Backward-compatible SQLite migration adding nullable `identity_file_path` and `proxy_command` columns to `hosts`, preserving full compatibility with existing vaults and `.tvex`/`.tvault` backups.

### Changed
- **HD Button & Modal UI Standardization**: Replaced cramped 20px `.xsmall()` labeled pills across all 14 desktop views with crisp 28px/32px hairline-bordered buttons (`HdButtonExt`), standardized 40px modal dropdown pickers and segmented controls, and enforced `min_w_0` text wrapping on all security notice banners and snippet output previews.

## [0.3.1] - 2026-12-03

### Added
- **1-Click Update & Restart**: In-app updater now streams live download progress (percentage + MB), verifies `SHA256SUMS.txt`, atomically replaces the running executable or macOS `.app` bundle, and relaunches Termivex automatically (with a `sudo pacman -U` copy-command fallback for system-managed Linux installs).
- **Windows NSIS Installer (`-setup.exe`)**: Per-user NSIS installer (`%LOCALAPPDATA%\Programs\Termivex`, no admin/UAC prompt required) with Start Menu & Desktop shortcuts, Add/Remove Programs entry, uninstaller, embedded Windows `.ico` resource, and silent `/S /RELAUNCH` self-update support.

## [0.3.0] - 2026-12-03

### Added
- **Full Rust + GPUI Rewrite**: Rebuilt the entire desktop UI natively in Rust using `gpui-kit` (zero Electron, zero WebView, zero Node.js).
- **Native Terminal Engine (`termivex-terminal`)**: Powered by `alacritty_terminal` with truecolor support, warm-dark Termivex ANSI palette, OSC `9;9` & OSC `7` CWD tracking, ConPTY-safe resize deduplication, and `Shift+Enter` newline encoding.
- **SSH Host Key Verification (TOFU)**: Added `known_hosts` storage, interactive fingerprint approval dialog, MITM key-change warnings, and fingerprint revocation in Keychain.
- **OS Keyring Vault Encryption**: Replaced hardcoded vault key with per-install random 256-bit keys stored in the native OS keyring (`keyring` crate) with user-only keyfile fallback.
- **GitHub Releases Auto-Updater (`termivex-updater`) & CI/CD**: Migrated release distribution from Cloudflare R2 to GitHub Actions + GitHub Releases with ETag caching and `SHA256SUMS.txt` verification.
- **Rebrand to Termivex**: New brand identity, icons (`assets/icons/`), `.tvex` encrypted vault format (with backwards-compatible `.tvault` import), and MIT open-source license.

### Fixed
- `VaultDb::get_host` and `VaultDb::get_project` now perform indexed `WHERE id = ?1` lookups instead of full-table scans.
- `list_host_summaries` no longer exposes decrypted passwords to UI views.
- OpenSSH session exit codes are now captured accurately on `ChannelMsg::Close` so clean exits (`exit` / `Ctrl+D`) close tabs automatically.
- Arch Linux `PKGBUILD` no longer depends on `webkit2gtk-4.1`, `gtk3`, or `nodejs`.
