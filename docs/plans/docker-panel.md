# Feature Plan: Docker & Podman Panel

- **Roadmap item:** Phase 2, Feature 6 — Docker panel
- **Working branch:** `feat/ssh-client-import`
- **Status:** Draft plan — awaiting approval before implementation

---

## 1. Goal

Let sysadmins inspect and manage **Docker** and **Podman** containers on any connected SSH host directly beside their terminal — listing containers, streaming live logs over a separate SSH exec channel, starting/stopping/restarting containers with confirmation, and clicking **"Exec"** to open an interactive shell inside a container as a new terminal tab — while handling missing runtimes and Docker socket permission errors with clear, actionable guidance.

---

## 2. Architecture & Approach

### 2.1 Pure Docker / Podman Engine & Parser (`crates/termivex-core/src/docker.rs`)
- **Runtime detection (`detect_runtime`):**
  - Single exec check over the existing SSH session (`command -v docker` → `ContainerRuntime::Docker`; else `command -v podman` → `ContainerRuntime::Podman`; else `NotInstalled`).
- **Container listing (`docker ps -a --format '{{json .}}'` / `podman ps -a --format '{{json .}}'`):**
  - Pure parser `parse_containers_json(raw: &str)` supporting:
    - Docker NDJSON (`ID`, `Names` string, `Image`, `State`, `Status`, `Ports` string, `Command` string, `RunningFor`/`CreatedAt`).
    - Podman NDJSON & JSON array (`Id`/`ID`, `Names` as string or `Vec<String>`, `Ports` as string or structured port objects, `Command` as string or `Vec<String>`).
- **Clear error classification (`classify_docker_error(stderr)`):**
  - Detects Docker socket permission errors (`permission denied`, `/var/run/docker.sock`) → returns `DockerError::PermissionDenied` with actionable hint (`sudo usermod -aG docker $USER` + re-login, or rootless Docker/Podman).
  - Detects daemon stopped (`Cannot connect to the Docker daemon`) → returns `DockerError::DaemonNotRunning` (`sudo systemctl start docker`).
- **Safe command builders (strict ID validation):**
  - Validates container IDs (`^[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$`) before constructing `start`, `stop`, `restart`, `logs -f --tail 200`, or `exec -it <id> sh -c 'if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi'` commands — zero shell-injection surface.

### 2.2 Streaming Exec & Container PTY Exec (`crates/termivex-core/src/ssh_manager.rs`)
- **Streaming log exec (`SshManager::spawn_streaming_exec`):**
  - Opens a separate exec channel on the live SSH `Handle`, streams stdout & stderr lines into a bounded/unbounded `mpsc` channel, and accepts a `oneshot` cancel handle so closing logs or the panel immediately terminates the remote `docker logs -f` channel (no leaked remote processes).
- **Interactive PTY exec (`SshManager::open_pty_command_on_session`):**
  - Reuses the existing authenticated SSH `Handle` to open a new PTY session (`request_pty` + `exec(true, docker_exec_cmd)`) — zero re-authentication or extra 2FA prompts!
  - Registers it as a regular Termivex terminal session (`session_id`) so it renders inside a full `WorkspaceTab` with `TerminalView` (resize, colors, Vim/htop, copy/paste, and auto-close on `exit`).

### 2.3 Side Panel UI & Confirmation Flow (`crates/termivex-app/src/docker_panel.rs`)
- **Toolbar integration (`main.rs`):**
  - Add a **`Docker`** button right beside **`Files`** in the Terminal Workspace Action Bar for connected SSH tabs (opening `Docker` collapses `Files` and vice versa so the terminal retains generous width).
- **Docker Panel (`DockerPanelView`):**
  - **Header:** Runtime badge (`Docker` / `Podman`), running/total count, Refresh button, Close button.
  - **Filter bar:** Search input (`theme::search_input`) + standard segmented control (`All` | `Running` | `Stopped`).
  - **Clear error states:** Friendly empty/error card for `NotInstalled`, `PermissionDenied` (with copyable `sudo usermod -aG docker $USER` hint), or `DaemonNotRunning`.
  - **Container list:** Status dot (`OK` running, `MUTED` exited, `WARN` paused/restarting), container name, image, status & ports, plus crisp actions:
    - **`Logs`** — opens the live streaming log drawer at the bottom of the panel (`Stop` / `Clear` / `Close`, rolling 1,000-line buffer).
    - **`Exec`** — opens a new terminal tab attached directly to `docker/podman exec -it <container> bash/sh`.
    - **`Start` / `Stop` / `Restart`** — displays a clear inline confirmation bar (`Confirm Restart "web-proxy"? [Cancel] [Confirm]`) before running the lifecycle command and refreshing the list.

---

## 3. Files to Create / Modify

### New files
- `crates/termivex-core/src/docker.rs` — `ContainerRuntime`, `ContainerInfo`, `DockerAction`, `DockerError`, strict ID validation, Docker & Podman JSON parsers, error classifier, and fixture-based unit tests.
- `crates/termivex-app/src/docker_panel.rs` — `DockerPanelView` (container list, filter, confirmation bar, live log streamer, Exec callback).

### Modified files
- `crates/termivex-core/src/lib.rs` — expose `pub mod docker;`.
- `crates/termivex-core/src/ssh_manager.rs` — add `spawn_streaming_exec` and `open_pty_command_on_session`.
- `crates/termivex-app/src/app_models.rs` — add `docker_open: bool`, `docker_panel: Entity<DockerPanelView>` to `WorkspaceTab`, and `TabKind::ContainerExec { host_id, container_name }`.
- `crates/termivex-app/src/main.rs` — wire **`Docker`** toggle button in workspace action bar, resizable side panel, and `open_container_exec_tab`.
- `README.md` & `CHANGELOG.md` — document Docker & Podman Panel.

---

## 4. Dependencies, Schema & Platform Coverage

- **New crates:** **Zero.**
- **On-disk schema / file formats:** **Zero changes.**
- **Cross-platform:** Client works identically on Linux, Windows, and macOS; supports remote SSH hosts running Docker or Podman.

---

## 5. Test Plan

- **Fixture-based unit tests (`termivex-core::docker`):**
  - Real `docker ps -a --format '{{json .}}'` NDJSON fixture (running + exited + ports).
  - Real `podman ps -a --format json` array fixture (`Id`, `Names` array, structured `Ports`, `Command` array) and Podman NDJSON.
  - Permission-denied (`permission denied while trying to connect to the Docker daemon socket`) & daemon-not-running error classification tests.
  - Container ID validation rejecting shell metacharacters (`;`, `&&`, `$()`, spaces, backticks).
- **Workspace gate:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build --bin termivex`.

---

## 6. Open Questions

1. **Panel layout:** Oke jika tombol **`Docker`** ditaruh tepat di samping tombol **`Files`** di action bar terminal SSH, dan saat salah satu dibuka yang lain otomatis tertutup supaya ruang terminal tetap lega?
2. **Konfirmasi Start/Stop/Restart:** Oke pakai inline confirmation strip rapi tepat di atas/dalam card container (`Confirm Stop "api"? [Cancel] [Stop]`), supaya cepat tanpa menutup panel Docker?
