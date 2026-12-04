# Feature Plan: Server Status Bar

- **Roadmap item:** Phase 2, Feature 5 — Server status bar
- **Working branch:** `feat/ssh-client-import`
- **Status:** Draft plan — awaiting approval before implementation

---

## 1. Goal

Show real-time **CPU, RAM, Disk (`/`), Load Average, and Uptime** for the active Linux SSH host in a sleek, compact bottom status bar — fetched over a **separate exec channel** on the existing SSH connection (zero extra TCP connections or PTY noise), automatically pausing when the tab is hidden, gracefully hiding on non-Linux hosts, and allowing per-host opt-out and configurable poll interval.

---

## 2. Architecture & Approach

### 2.1 Reusable Exec Channel on Live SSH Session (`crates/termivex-core/src/ssh_manager.rs`)
- `ActiveSshSession` already holds the live `Arc<tokio::sync::Mutex<Handle<ClientHandler>>>`.
- Add `SshManager::exec_on_session(&self, session_id: &str, cmd: &str, timeout: Duration) -> AppResult<ExecOutput>`:
  - Opens an independent `channel_open_session()` on the existing authenticated SSH handle.
  - Runs `ch.exec(true, cmd)` with a strict timeout (default `5s`), collects stdout/stderr/exit code, and closes the channel cleanly.
  - Never touches the interactive terminal PTY channel or scrollback.
  - *(Also directly reusable by Feature 6 — Docker Panel!)*

### 2.2 Pure Status Collector & Parser (`crates/termivex-core/src/server_status.rs`)
- **Single-roundtrip POSIX command** (works on Debian, Ubuntu, Arch, RHEL, Alpine/BusyBox, etc. without requiring any extra packages):
  ```sh
  sh -c 'if [ "$(uname -s)" != "Linux" ] || [ ! -r /proc/stat ]; then echo "UNSUPPORTED_OS"; exit 0; fi; echo "===STAT==="; head -n 1 /proc/stat; echo "===MEM==="; grep -E "^(MemTotal|MemAvailable|MemFree|Buffers|Cached):" /proc/meminfo; echo "===LOAD==="; cat /proc/loadavg; echo "===UPTIME==="; cat /proc/uptime; echo "===DISK==="; df -Pk / 2>/dev/null | tail -n 1'
  ```
- **Pure parser (`parse_linux_status_output(raw, prev_cpu) -> StatusProbeResult`)**:
  - `StatusProbeResult::UnsupportedOs` when `UNSUPPORTED_OS` is returned or `/proc/stat` is missing → UI permanently stops polling and hides the bar for that session.
  - `StatusProbeResult::Metrics { snapshot: ServerStatusSnapshot, cpu_sample: CpuSample }`:
    - **CPU %:** Delta of `(total - idle_all) / total` across two `/proc/stat` samples (`user + nice + system + idle + iowait + irq + softirq + steal`). First poll schedules a fast 1s warm-up tick so live CPU % appears almost immediately without sleeping on the remote host.
    - **RAM:** `MemTotal` & `MemAvailable` (fallback `MemFree + Buffers + Cached` for older kernels) → used bytes, total bytes, and percentage.
    - **Disk (`/`):** Parsed from `df -Pk /` (POSIX 1K-blocks; handles both GNU coreutils and BusyBox) → used bytes, total bytes, and percentage.
    - **Load:** `load1`, `load5`, `load15` from `/proc/loadavg`.
    - **Uptime:** Formatted cleanly (`14d 3h`, `5h 22m`, `12m`).
- **Fixture tests:** Real fixture outputs from Ubuntu/Debian (GNU `df`), Alpine/BusyBox, old kernel without `MemAvailable`, wrapped/long device names in `df`, macOS/BSD (`UNSUPPORTED_OS`), and CPU delta edge cases (0 delta / counter wrap).

### 2.3 Per-Host Opt-Out & Poll Interval (Backward-Compatible Schema Addition)
- Add two backward-compatible columns to `hosts` via idempotent `ensure_column` migration (same pattern as Features 1 & 2):
  - `status_bar_enabled INTEGER NOT NULL DEFAULT 1` (per-host opt-out toggle; default ON).
  - `status_poll_secs INTEGER` (optional per-host poll interval in seconds; `None` defaults to `3s`, clamped to `2..=60s`).
- `HostConfig` / `HostSummary` / `HostInput` use `#[serde(default = "default_true")]` and `#[serde(default)]` so all legacy `vault.sqlite3`, `.tvex`, and `.tvault` files continue loading seamlessly (covered by regression tests).

### 2.4 Tab Visibility-Aware Polling & Compact Status Bar UI (`crates/termivex-app`)
- **Lifecycle & visibility gating:**
  - A lightweight background poller runs ONLY while:
    1. A terminal tab is active (`active_tab_id == Some(tab.id)`),
    2. The focused pane is a connected SSH session (`TabStatus::Connected`),
    3. The host has not opted out (`status_bar_enabled == true`), and
    4. The host has not been flagged as `UnsupportedOs`.
  - Switching to another tab, switching back to the Vault sidebar, closing the pane, or disconnecting immediately stops polling (zero wasted SSH exec channels while hidden!).
  - Switching back to a connected Linux SSH tab resumes polling seamlessly.
- **Compact 26px Bottom Status Bar (Warm-Dark Termivex Style):**
  - Shown at the bottom of the terminal workspace when metrics are available (or subtle `Fetching server status…` during first probe; completely hidden if unsupported/local/opted-out).
  - Monospace metrics with threshold coloring (`OK_SOFT` <70%, `WARN_SOFT` 70–89%, `DANGER_SOFT` ≥90%):
    - `CPU 14%` · `RAM 2.4/8.0G (30%)` · `DISK / 18/50G (36%)` · `LOAD 0.24 0.19 0.15` · `UP 14d 6h`
  - Right side: clickable poll interval pill (`3s` → cycles `2s / 3s / 5s / 10s`) and compact hide button (`×`) to mute for the current session.
- **HostForm controls (`views/modals.rs`):**
  - Inside the existing **Resilience & Terminal Multiplexer** card (or **Monitoring** sub-row), add a standard segmented toggle for **Server Status Bar** (`Enabled` | `Disabled`) + **Poll Interval (sec)** input (`3` default), matching our standardized modal UI.

---

## 3. Files to Create / Modify

### New files
- `crates/termivex-core/src/server_status.rs` — POSIX probe command, pure `/proc` + `df` parser, CPU delta calculator, human formatting helpers, and fixture-based unit tests.

### Modified files
- `crates/termivex-core/src/lib.rs` — expose `pub mod server_status;`.
- `crates/termivex-core/src/ssh_manager.rs` — add `ExecOutput` and `SshManager::exec_on_session`.
- `crates/termivex-core/src/db.rs` — backward-compatible `status_bar_enabled` & `status_poll_secs` columns + legacy migration regression test.
- `crates/termivex-core/src/importer/mod.rs` — default new `HostInput` fields cleanly.
- `crates/termivex-app/src/app_models.rs` — per-pane `ServerStatusState` + `HostFormModal` fields.
- `crates/termivex-app/src/main.rs` — visibility-aware status poller + sleek 26px bottom Server Status Bar in `render_terminal_workspace`.
- `crates/termivex-app/src/views/hosts.rs` & `crates/termivex-app/src/views/modals.rs` — HostForm status bar toggle & poll interval input.
- `README.md` & `CHANGELOG.md` — document Server Status Bar feature.

---

## 4. Dependencies & Platform Coverage

- **New crates:** **Zero.**
- **Client platforms:** Linux, Windows, macOS (identical GPUI rendering & `russh` exec channel).
- **Remote server platforms:** Linux hosts supported out-of-the-box; macOS, BSD, Windows, and network appliances (Cisco/MikroTik) are detected gracefully and hide the bar with zero errors.

---

## 5. Open Questions (Please Confirm Before Coding)

1. **Backward-compatible `hosts` columns:** Oke tambah 2 kolom opsional/default di tabel `hosts` (`status_bar_enabled` default `1`, `status_poll_secs` nullable default `3s`) dengan migrasi idempoten agar kompatibel dengan vault & `.tvex`/`.tvault` lama?
2. **Default poll interval:** Default **`3` detik** (bisa diklik langsung di status bar buat ganti `2s / 3s / 5s / 10s` atau diatur per-host di HostForm) — oke bro?
