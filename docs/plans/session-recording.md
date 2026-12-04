# Feature Plan: Session Recording (asciinema v2 `.cast`)

- **Roadmap item:** Phase 3, Feature 8 — Session recording
- **Working branch:** `feat/ssh-client-import`
- **Status:** Approved — implementing as part of Phase 3

---

## 1. Goal

Allow opt-in recording of any Local or SSH terminal pane directly to standard **asciinema v2 `.cast`** files (`asciinema play <file.cast>`), with an explicit security warning before starting, owner-only file permissions (`0600` / Windows ACL), and a clear visible `REC` indicator while recording.

---

## 2. Design

- **Core (`crates/termivex-core/src/recording.rs`):**
  - Implements asciinema v2 header (`{"version":2,"width":...,"height":...,"timestamp":...,"title":...,"env":{"TERM":"xterm-256color"}}`) + NDJSON output events (`[elapsed_secs, "o", "..."]`) and resize events (`[elapsed_secs, "r", "colsxrows"]`).
  - Locks every created `.cast` file to the current user via `key_export::restrict_to_current_user` immediately on creation.
  - Feeds raw PTY/SSH output through `Utf8Stream` so multi-byte UTF-8 characters split across reads are never corrupted in `.cast` files.
  - Unit tests verifying v2 header schema, monotonic timestamps, ANSI/quote JSON escaping, and owner-only permissions.
- **UI (`crates/termivex-app`):**
  - Action bar **`Record`** button on terminal workspaces.
  - Clicking **`Record`** opens `ActiveModal::ConfirmRecording` explicitly warning that recordings capture everything printed on screen (including echoed secrets/tokens) and letting the user confirm or customize the output path (default `<appDataDir>/recordings/<title>-<timestamp>.cast`).
  - Active recording shows a crisp red **`REC · MM:SS`** badge in the action bar + pane header + 1-click **Stop** button; automatically stops and flushes on pane/tab close.
- **Dependencies / Schema:** Zero new crates, zero DB schema changes.
