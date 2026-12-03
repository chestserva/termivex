# Feature Plan: Auto-Reconnect + tmux / zellij Integration

- **Roadmap item:** Phase 1, Feature 2 — Auto-reconnect + tmux integration
- **Working branch:** `feat/ssh-client-import` (continuing on current feature branch per user preference before merging to `main`)
- **Status:** Draft plan — awaiting approval (including backward-compatible schema migration) before implementation

---

## 1. Goal

Eliminate dropped SSH sessions caused by flaky Wi-Fi, VPN switches, or laptop sleep:
1. Detect dead SSH connections quickly via configurable keepalives and cross-platform wake-from-sleep detection.
2. Automatically reconnect with exponential backoff using Vault credentials (prompting the user if a key passphrase or keyboard-interactive 2FA code is required).
3. Keep the existing terminal scrollback intact behind a non-blocking `"Reconnecting… (attempt n)"` overlay with **Retry Now** and **Cancel** buttons.
4. Offer per-host **Attach to tmux session** (plus optional **zellij** support) so reconnects drop the user straight back into the same remote session, falling back gracefully to a plain shell with a one-time notice if `tmux`/`zellij` is not installed.

---

## 2. Architecture & Approach

### 2.1 Distinguishing Clean Exit vs. Unexpected Network Drop

- Extend `TerminalExitPayload` (`crates/termivex-core/src/events.rs`) with `unexpected_disconnect: bool`.
- Track user-initiated closes (`SshManager::close_session`) with an `Arc<AtomicBool>` per session.
- In `SshManager`'s session reader loop:
  - If the user closed the tab (`user_closed == true`) or the remote shell sent `ChannelMsg::ExitStatus`, then `unexpected_disconnect = false` → tab auto-closes as before.
  - If the SSH channel closes **without** `ExitStatus` and **without** a user-initiated close (TCP reset, keepalive timeout, Wi-Fi drop, sleep disconnect), then `unexpected_disconnect = true` → triggers auto-reconnect instead of closing the tab!

### 2.2 Keepalive & Cross-Platform Wake-From-Sleep Detection

- **Configurable SSH keepalive**: Pass per-host `keepalive_interval_secs` (default `15s`, range `5..=300s`, `keepalive_max = 3`) into `russh::client::Config` (replacing the hardcoded `30s` value).
- **Wake-from-sleep monitor (`crates/termivex-core/src/reconnect.rs`)**:
  - A lightweight background tokio task checks every `3s` for wall-clock jumps (`SystemTime::now()` advancing > `12s` past the expected `3s` tick).
  - Works identically on **Linux, macOS, and Windows** with **zero extra crates** and no platform-specific daemon bindings.
  - On wake detection, triggers an immediate liveness check across active SSH handles (`SshManager::probe_active_sessions`) by sending a lightweight SSH channel/keepalive check with a short timeout (`4s`), so dead sockets transition to `Reconnecting` within seconds instead of hanging until OS TCP timeout.

### 2.3 Exponential Backoff & Interactive Credential Prompting

- **Backoff schedule (`crates/termivex-core/src/reconnect.rs`)**:
  - Pure, unit-testable `BackoffSchedule`: `1s → 2s → 4s → 8s → 16s → 30s` (capped at `30s`, reset to `1s` on successful connect).
  - Cancellable at any moment via a `tokio::sync::watch` cancellation channel per tab; also supports an immediate **"Retry Now"** trigger that skips the remaining sleep timer.
- **Interactive passphrase & 2FA prompting (`CoreEvent::AuthInputPrompt`)**:
  - Add `AuthInputPrompt` + `InteractiveAuthPrompter` to `crates/termivex-core/src/events.rs` (same proven `oneshot` bridge pattern as `InteractiveHostKeyVerifier`).
  - Handles two interactive auth cases cleanly during connect & reconnect:
    1. **Passphrase-protected linked key** (`identity_file_path` or Vault key needing passphrase): prompts user with masked input rather than failing silently. Passphrase is held only for the handshake in memory, never logged or written to disk.
    2. **Keyboard-interactive / 2FA (`russh` `authenticate_keyboard_interactive_start/respond`)**: if password/key auth requests a second factor (TOTP/PAM prompt), forwards the server's prompt text to the UI modal and submits the user's answer.
  - If the user clicks Cancel on the auth prompt, reconnect stops cleanly rather than looping infinitely.

### 2.4 tmux & zellij Session Attachment

- Per-host settings:
  - `multiplexer`: `None` (plain shell) | `Some("tmux")` | `Some("zellij")`
  - `multiplexer_session`: `Option<String>` (default `"main"` when multiplexer is enabled; sanitized strictly to `[A-Za-z0-9_.-]` so shell injection is impossible).
- **Clean detection & attachment flow** inside `SshManager::open_pty_shell_from_handle`:
  1. When `multiplexer` is set, open a short-lived probe `exec` channel on the authenticated SSH handle running `sh -lc "command -v tmux >/dev/null 2>&1"` (or `zellij`).
  2. **Found (exit 0)**: Request PTY (`xterm-256color`) and run `channel.exec(true, ...)` with login shell PATH:
     - tmux: `sh -lc "exec tmux new-session -A -s '<session>'"`
     - zellij: `sh -lc "exec zellij attach -c '<session>'"`
     - Reconnecting after a network drop immediately re-attaches to `<session>` with all running commands intact!
  3. **Missing (non-zero)**: Fall back seamlessly to normal `channel.request_shell(true)` and emit `CoreEvent::SessionNotice` so the UI displays a **one-time notice** (`"tmux is not installed on <host> — started a plain shell instead."`) without showing ugly `command not found` noise in the terminal.
- Works for both Vault hosts and reconnects; if a host also has `startup_command`, it still runs when falling back to plain shell (or inside new sessions as configured).

### 2.5 Non-Blocking Reconnect UI Overlay & Host Settings (`crates/termivex-app`)

- Extend `TabStatus` in `crates/termivex-app/src/app_models.rs`:
  ```rust
  TabStatus::Reconnecting {
      attempt: u32,
      retry_in_secs: Option<u64>,
      last_error: Option<String>,
  }
  ```
- Store per-tab reconnect controller (`reconnect_cancel: Option<tokio::sync::watch::Sender<ReconnectControl>>` and `multiplexer_notice_shown: bool`) on `WorkspaceTab`.
- **Scrollback preservation**: On unexpected SSH disconnect, keep `tab.terminal` untouched, append a subtle status line (`● Connection lost — reconnecting...`), and render a **non-blocking floating overlay card** pinned at the top-right of the terminal pane (does NOT occlude scrolling or copying from existing scrollback!):
  - Shows `"Reconnecting… (attempt N)"`, countdown / last error summary, **`Retry Now`**, and **`Cancel`**.
  - On successful reconnect: rebinds `tab.session_id`, `tab.terminal.bind_session(...)`, and `tab.files_panel` to the new session ID, sends current terminal `(cols, rows)` resize, clears the overlay, and prints `● Reconnected`.
  - If cancelled, sets `TabStatus::Disconnected` and shows a 1-click **`Reconnect`** button in the terminal action bar.
- **Host Form modal (`crates/termivex-app/src/views/modals.rs`)**:
  - Add a clean compact **"Resilience & Multiplexer"** section to `HostFormModal`:
    - `Auto-reconnect` toggle (on by default)
    - `Keepalive (sec)` input (default `15`)
    - `Multiplexer` selector (`None` | `tmux` | `zellij`) + `Session name` input (`main`) when enabled.
- **Auth Prompt Modal (`ActiveModal::AuthPrompt`)**:
  - Masked input dialog triggered by `CoreEvent::AuthInputPrompt` (supports key passphrase & 2FA prompts cleanly, dismisses/cancels on `Esc`).

---

## 3. Files to Create / Modify

### New files
- `crates/termivex-core/src/reconnect.rs` — `BackoffSchedule`, wake-from-sleep wall-clock jump detector, multiplexer session-name sanitizer & command builder, unit tests.

### Modified files
- `crates/termivex-core/src/lib.rs` — expose `pub mod reconnect;` and wire `InteractiveAuthPrompter` on `CoreState`.
- `crates/termivex-core/src/db.rs` — backward-compatible migration adding 4 columns to `hosts` + `#[serde(default)]` + legacy DB & `.tvex` regression test updates.
- `crates/termivex-core/src/events.rs` — `unexpected_disconnect` on `TerminalExitPayload`, `CoreEvent::AuthInputPrompt`, `CoreEvent::SessionNotice`, `AuthPrompter` / `InteractiveAuthPrompter`.
- `crates/termivex-core/src/ssh_manager.rs` — per-host keepalive config, `user_closed` flag, `probe_active_sessions`, interactive passphrase/2FA auth fallback, `tmux`/`zellij` probe + exec attach + fallback notice.
- `crates/termivex-core/src/pty_manager.rs` — set `unexpected_disconnect: false` on local PTY exits.
- `crates/termivex-app/src/app_models.rs` — `TabStatus::Reconnecting`, `ReconnectControl`, `AuthPromptModal`, `ActiveModal::AuthPrompt`, HostForm fields.
- `crates/termivex-app/src/main.rs` — handle `unexpected_disconnect` with auto-reconnect loop, wake-from-sleep listener, non-blocking Reconnecting overlay, `Reconnect` action bar button, `SessionNotice` one-time toast, `AuthInputPrompt` modal.
- `crates/termivex-app/src/views/hosts.rs` & `modals.rs` — wire new HostForm fields (`Auto-reconnect`, `Keepalive`, `tmux/zellij` session) and `ActiveModal::AuthPrompt`.
- `crates/termivex-app/src/terminal_view.rs` — helper `rebind_session` (preserves scrollback & current `(cols, rows)` cleanly when reconnecting!).
- `README.md` & `CHANGELOG.md` — document Auto-Reconnect and tmux/zellij integration.

---

## 4. Dependencies

**Zero new crates required.** Everything builds on existing workspace dependencies (`tokio`, `russh`, `rusqlite`, `serde`).

---

## 5. On-Disk Format & Schema Impact (Requires Approval)

Per Ground Rule #5, proposing 4 backward-compatible columns on `hosts`:
- `auto_reconnect INTEGER NOT NULL DEFAULT 1`
- `keepalive_interval_secs INTEGER` (`NULL` → default `15s`)
- `multiplexer TEXT` (`NULL` | `"tmux"` | `"zellij"`)
- `multiplexer_session TEXT` (`NULL` → `"main"` when multiplexer is enabled)

Compatibility guarantee:
- Idempotent `ensure_column` migration on startup (existing vaults upgrade transparently).
- `#[serde(default)]` (with `default_true()` for `auto_reconnect`) on `HostConfig`, `HostSummary`, and `HostInput` so all existing `.tvex` and legacy `.tvault` backups deserialize identically.
- Regression test extended to verify v0.3.1 SQLite DB and v0.3.1 `.tvex` JSON still load cleanly with `auto_reconnect = true`, `keepalive_interval_secs = None`, `multiplexer = None`.

---

## 6. Cross-Platform Coverage

- **Linux, Windows, macOS:**
  - SSH keepalives, exponential backoff, interactive passphrase/2FA prompts, non-blocking overlay, and remote `tmux`/`zellij` attachment work identically across all three OSes.
  - Wake-from-sleep wall-clock drift detection works identically on Linux, Windows, and macOS without OS-specific APIs.

---

## 7. Test Plan & Verification

- **Unit tests (`termivex-core`):**
  - `BackoffSchedule` progression (`1, 2, 4, 8, 16, 30, 30`) and reset.
  - Sleep-jump detector threshold (normal ticks ignored; sleep jumps > `12s` trigger wake).
  - Multiplexer session name sanitizer (valid names preserved; spaces/metacharacters/shell injection stripped or rejected) and command generation for `tmux` and `zellij`.
  - `InteractiveAuthPrompter` resolve/cancel/timeout behavior.
  - Legacy v0.3.1 SQLite DB migration and legacy `.tvex` JSON loading with the 4 new host fields.
- **Integration test / manual verification notes:**
  - Document and (if Docker is available locally) test against a local `openssh-server` container: connect with `tmux` enabled, sever network (`docker network disconnect` / container pause), observe non-blocking `Reconnecting… (attempt n)` overlay with preserved scrollback, restore network, confirm automatic re-attach to the exact same `tmux` session.
- **Workspace gate:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build --bin termivex`.

---

## 8. Open Questions (Please Confirm Before Coding)

1. **Schema migration approval:** OK to add `auto_reconnect`, `keepalive_interval_secs`, `multiplexer`, and `multiplexer_session` to `hosts` (backward-compatible migration + `#[serde(default)]` + legacy regression tests)?
2. **Include `zellij` alongside `tmux`?** Both share the exact same UI/code path (`None | tmux | zellij`) with almost zero extra code — OK to include `zellij` too?
3. **Auto-reconnect default:** Keep `auto_reconnect` **ON by default** for SSH hosts (15s keepalive), with a per-host toggle to turn it off?
