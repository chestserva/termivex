# Feature Plan: `ssh://` URL Handler + CLI (`termivex connect` / `open --sftp`)

- **Roadmap item:** Phase 3, Feature 11 — `ssh://` URL handler + CLI
- **Working branch:** `feat/ssh-client-import`
- **Status:** Approved — implementing as part of Phase 3

---

## 1. Goal

Let users launch Termivex SSH & SFTP sessions directly from the terminal CLI or by clicking `ssh://user@host:port` links in browsers/docs across Linux, Windows, and macOS — automatically reusing an already-running Termivex window via authenticated local IPC!

---

## 2. Design

- **Core (`crates/termivex-core/src/cli_ipc.rs`):**
  - **CLI Parser (`parse_cli_args`):**
    - `termivex connect <host-alias>`
    - `termivex open --sftp <host-alias>`
    - `termivex ssh://[user@]host[:port]` (OS URL handler invocation)
    - `termivex register-ssh-handler` (registers Termivex as OS `ssh://` handler)
    - `termivex --help` / `termivex --version`
  - **`ssh://` URI Parser (`parse_ssh_uri`):** Validates `ssh://`, extracts optional `user`, `host` (supporting IPv6 `[::1]`), and optional `port` (`1..=65535`), rejecting whitespace or shell metacharacters.
  - **Single-Instance Local IPC (zero new crates):**
    - **Unix:** `tokio::net::UnixListener` / `UnixStream` at `<appDataDir>/termivex-ipc.sock` restricted to `0600`.
    - **Windows:** Loopback `127.0.0.1:<ephemeral>` + 256-bit random auth token stored in `<appDataDir>/termivex-ipc.json` restricted to current-user ACL (`restrict_to_current_user`).
    - When a CLI invocation runs while Termivex is already open, it forwards the `IpcRequest` to the running instance and exits `0`; otherwise it boots the GUI and executes the startup action automatically!
  - **Cross-Platform `ssh://` OS Registration (`register_ssh_url_handler`):**
    - **Linux:** Writes `~/.local/share/applications/termivex-ssh.desktop` (`MimeType=x-scheme-handler/ssh;`) and runs `xdg-mime default termivex-ssh.desktop x-scheme-handler/ssh`.
    - **Windows:** Writes `HKCU\Software\Classes\ssh` (`URL Protocol=""`, `shell\open\command`) via `reg.exe` (no UAC needed).
    - **macOS:** Invokes `lsregister` on the enclosing `.app` bundle (and adds `CFBundleURLTypes` for `ssh` in macOS bundle packaging).
- **App (`crates/termivex-app/src/main.rs`):**
  - Parses CLI args before starting GPUI; tries IPC handoff first; starts IPC listener inside running app to open SSH tabs, SFTP view for matching Vault or `~/.ssh/config` hosts, or ad-hoc `ssh://` targets!
  - Exposes **`Register ssh:// URL Handler`** action in the Command Palette (`Ctrl/Cmd+K`) as well as `termivex register-ssh-handler`.
- **Dependencies / Schema:** Zero new crates, zero DB schema changes.
