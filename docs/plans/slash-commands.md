# Termivex — Slash Command Menu Plan (All Agent Harnesses)

> Plan prepared from `/home/abe/Downloads/termivex-slash-commands.md` after **Step 0 inventory** and **live verification against all 6 real harness binaries** installed on this machine (2026-12-04).
>
> **Status:** Awaiting user OK before creating branch `feat/slash-commands` (branched off `feat/agent-broker`) and starting implementation.

---

## Step 0 — Current Codebase Inventory

### 1. Harnesses runnable in Chat Mode & current transports
All chat turn execution and message parsing currently live in `crates/termivex-core/src/agent/chat.rs`:

| Harness ID | Installed Binary (Verified) | Current Chat Turn Transport (`chat.rs`) | Current Model Discovery (`chat.rs`) | Parsing Function |
|---|---|---|---|---|
| `claude-code` | `claude` v2.1.336 | `claude -p --output-format stream-json --verbose` (NDJSON stdout) | `claude -p --input-format stream-json --output-format stream-json --verbose` + `control_request: list_models` | `parse_claude_line` |
| `codex` | `codex` v0.174.0 | `codex exec --json` (NDJSON stdout) | `codex app-server` JSON-RPC (`initialize` → `initialized` → `model/list`) | `parse_codex_line` |
| `opencode` | `opencode` v2.4.4 | `opencode run --format json` (NDJSON stdout) | `opencode models` | `parse_opencode_line` |
| `pi` | `pi` v1.8.0 | `pi --mode json -p` (NDJSON stdout) | `pi --list-models` | `parse_pi_line` |
| `omp` | `omp` v19.4.3 | `omp --mode json -p` (NDJSON stdout) | `omp --mode acp` JSON-RPC (`initialize` → `session/new` `configOptions[id="model"]`) | `parse_pi_line` |
| `antigravity-cli` | `agy` v1.5.23 | `agy -p --output-format stream-json` (NDJSON stdout) | `agy models` | `parse_claude_line` |
| `custom:<id>` | user binary | plain-text one-shot fallback | Default CLI config only | plain stdout |

### 2. Chat Input Widget & Agent Hub Manifest
- **Chat composer widget:** `TextareaState` (`gpui_kit::component::input::Textarea`) stored in `AgentDrawerState.composer` (`crates/termivex-app/src/app_models.rs`), rendered in `render_agent_drawer_chat_body` (`crates/termivex-app/src/views/agent_drawer.rs`), with global keystroke interception (`Enter`, `Shift+Enter`, `Ctrl+V`) in `crates/termivex-app/src/main.rs` (`observe_keystrokes`).
- **Agent Hub manifest:** Already exists at `agents/harnesses.toml` and is parsed by `crates/termivex-core/src/agent/manifest.rs` (`HarnessSpec`). We can add `[harness.<id>.commands]` directly to `agents/harnesses.toml` (keeping all existing fields backward-compatible with `#[serde(default)]`).
- **Broker commands:** The Termivex Agent Broker (`crates/termivex-core/src/agent/broker.rs`), Host Permissions, Audit Log, and Kill Switch are already implemented, so `/hosts`, `/access`, `/audit`, and `/kill` can be wired to real actions immediately (no TODO stubs needed).
- **Terminal-mode tabs:** Local/SSH PTY tabs use `TerminalView` (`crates/termivex-app/src/terminal_view.rs`), completely separate from `AgentDrawerState.composer` — `/` is never intercepted there.

---

## Live Binary Verification Results & Differences vs. Spec Draft

Every installed binary was probed locally with zero API spend. Notable findings and differences from the draft spec:

| Harness | Live Probe Method | Real Wire Format Observed | Key Difference / Quirk to Handle |
|---|---|---|---|
| **Claude Code** (`v2.1.336`) | `claude -p --input-format stream-json --output-format stream-json --verbose` + `{"type":"control_request","request_id":"tvx-command-discovery","request":{"subtype":"initialize"}}` | Emits `system/hook_started` + `system/hook_response`, then `control_response.response.response.commands[]` with `{name, description, argumentHint, descriptionEnding}` | User skills omit `builtin` and include `descriptionEnding: " (user)"`; strip trailing `descriptionEnding` for cleaner picker display. |
| **Pi** (`v1.8.0`) | `pi --mode rpc` + `{"id":"1","type":"get_commands"}` | `{"id":"1","type":"response","command":"get_commands","success":true,"data":{"commands":[{"name","description","source","sourceInfo"}]}}` | **Diff 1:** Commands live under `data.commands[]` (not top-level `commands[]`).<br>**Diff 2:** Pi **already prefixes** skill names as `"skill:<name>"` (`source: "skill"`). Do **not** double-prefix into `/skill:skill:<name>`! |
| **omp** (`v19.4.3`) | `omp --mode acp` + `initialize` + `session/new` | `session/update` notification with `params.update.sessionUpdate == "available_commands_update"` and `params.update.availableCommands[{name, description, input?: {hint}}]` | `sessionUpdate` is nested under `params.update` (standard ACP envelope). Works at rest with zero API cost. |
| **OpenCode** (`v2.4.4`) | `opencode acp` + `initialize` + `session/new` | Same ACP `params.update.sessionUpdate == "available_commands_update"` (`init`, `review`, `goal`, …) | **Diff 3:** `opencode acp` exits immediately after `initialize` if stdin is closed before `session/new` resolves — probe MUST keep stdin open until `available_commands_update` arrives (or timeout). Still needs `keep_scanned_skills = true` because OpenCode 2.4.4 does not report disk skills in `availableCommands`. |
| **Antigravity CLI** (`v1.5.23`) | `agy acp` + `initialize` + `session/new` | Same ACP `params.update.sessionUpdate == "available_commands_update"` (`goal`, `compact`, `schedule`, …) + `usage_update` (`size: 1048576`) | **Diff 4:** Replaces Gemini CLI in Termivex and speaks full ACP out of the box via `agy acp`! Supports zero-cost at-rest ACP command discovery and skill roots `~/.agents/skills` + `~/.gemini/skills`. |
| **Codex** (`v0.174.0`) | `codex app-server` + `initialize` + `initialized` + `skills/list` | `{"id":2,"result":{"data":[{"cwd":"...","skills":[{"name","description",...}]}]}}` | **Diff 5:** Current Codex `app-server` **does** expose live skills via JSON-RPC `skills/list`! We can support `CodexAppServerSource` (`skills/list` → invoked as `$name`) with folder scan fallback (`~/.codex/skills` + `.agents/skills`) plus text-driven `/goal`. |

---

## Architecture

### Core (`crates/termivex-core/src/agent/commands/`)
Create a clean, pure-Rust module tree:

```
crates/termivex-core/src/agent/commands/
├── mod.rs          # SlashCommand, CommandOwner, Invocation, HostAction, CommandCatalog, merge + defensive limits
├── profile.rs      # CommandProfile schema parsed from agents/harnesses.toml ([harness.<id>.commands])
├── skills.rs       # SkillFolderScanner (SKILL.md frontmatter + .claude/commands/**/*.md fallback, no symlinks, depth<=24, <=1000 files, <=256KB)
├── probe.rs        # Bounded concurrency (max 2 probes), 10s timeout, process-group cleanup (no orphans), cache keyed by (harness_id, bin+ver, cwd, root mtimes)
├── sources/
│   ├── mod.rs      # CommandCatalogSource trait (probe_at_rest + observe)
│   ├── claude.rs   # ClaudeStreamJsonSource (control initialize + system/init + commands_changed + anthropic-skills:<name> dedup)
│   ├── acp.rs      # Generic AcpSource + AcpDialect hook (works for omp, opencode, agy, goose, kimi, cursor, copilot, kiro, droid, hermes)
│   ├── pi.rs       # PiRpcSource (get_commands -> data.commands[], preserves existing skill: prefix)
│   └── codex.rs    # CodexAppServerSource (skills/list -> $name + text-driven /goal)
└── routing.rs      # Route submitted input (HostAction vs Invocation::Text vs skill prefix vs plain text)
```

### Manifest Data (`agents/harnesses.toml`)
Add an optional `[harnesses.commands]` sub-table per harness entry in `agents/harnesses.toml` (backward-compatible via `#[serde(default)]`):
- `source`: `"claude-initialize"` | `"acp"` | `"pi-rpc"` | `"codex-app-server"` | `"none"`
- `acp_args`: e.g. `["--mode", "acp"]` for `omp`, `["acp"]` for `opencode` and `antigravity-cli`
- `at_rest`: `"probe"` | `"session-warmup"` | `"scan"` | `"none"`
- `skill_prefix`: `"/"` or `"$"`
- `skill_name_prefix`: `""` or `"skill:"`
- `skill_roots_home`, `skill_roots_project`, `reads_skill_roots_of`, `skips_shared_skill_roots`, `keep_scanned_skills`, `expands_slash_from_text`, `text_driven_commands`, `host_commands`

Adding a new ACP harness requires **only a TOML profile entry**, zero Rust changes.

### Host-Owned Commands (Termivex Handles Directly)
- Universal Termivex broker commands (every harness):
  - `/hosts` — insert/display allowed Vault hosts & access levels (or jump to Host Permissions)
  - `/access` — open `Agents → Host Permissions`
  - `/audit` — open `Agents → Sessions & Audit`
  - `/kill` — trigger Emergency Kill Switch (`trigger_agent_kill_switch`)
- Session controls (enabled per harness profile):
  - `/new`, `/clear` — start a fresh thread (`start_new_agent_thread`)
  - `/model` — open Model & Effort popover (or switch model directly if arg supplied)
  - `/effort` — set effort (`low` / `med` / `high` / `max`)
  - `/plan` / `/mode` — switch permission mode (`ask` / `accept-edits` / `full-access`)
  - `/stop` — cancel active streaming turn (`cancel_active_agent_chat_turn`)

### Merge Rules & Defensive Limits
1. Host-owned commands first (fixed order).
2. Agent-reported commands second (reported order, dropping any name already claimed by Host).
3. Scanned skills third (only when `keep_scanned_skills == true` or agent reported no catalog; drop collisions; apply `skill_prefix` / `skill_name_prefix` without double-prefixing).
4. Strict limits enforced on every entry:
   - Max `1,024` entries total
   - Name `<= 200` chars, no whitespace
   - Description `<= 200` chars
   - Hint `<= 100` chars
   - Folder scanner: ignore symlinks, max depth `24`, max `1,000` files, max `256 KB` per file.

### Shared GPUI Picker UI (`crates/termivex-app/src/views/agent_drawer.rs`)
- Opens anchored directly above the composer card whenever the composer value starts with `/` (or `$` when the active harness profile uses `skill_prefix = "$"`), and the caret is within the first token (no whitespace before caret).
- Header: `COMMANDS` + subtle harness badge (e.g. `Claude Code`, `OpenCode`, `Pi`, `Codex`, `Antigravity`).
- Optional section labels (`Termivex` · `Agent` · `Skills`), monospace command name + muted single-line description + optional argument hint pill.
- Prefix match first, then fuzzy match on name + description (using existing `termivex_core::fuzzy`), max height with vertical scroll, loading & empty states.
- Keyboard handling inside `observe_keystrokes` when picker is open:
  - `Up` / `Down`: move highlighted index
  - `Enter`: execute Host command with no args immediately; if command has `argument_hint`, insert `<invoke> ` and keep focus; otherwise submit/insert per routing table
  - `Tab`: complete token into composer
  - `Escape`: close picker without clearing text
- Mouse hover & click fully supported.
- Switching harnesses rebuilds/loads the cached catalog immediately; window focus triggers lightweight mtime check.

---

## Implementation Order

1. **Foundation & Fixtures** (`termivex-core`):
   - Capture sanitized real-binary JSON fixtures under `crates/termivex-core/tests/fixtures/commands/` (`claude_init.jsonl`, `omp_acp.jsonl`, `opencode_acp.jsonl`, `agy_acp.jsonl`, `pi_rpc.json`, `codex_skills.json`).
   - Implement `CommandProfile` in `agents/harnesses.toml` + `manifest.rs`, `CommandCatalog`, merge rules, defensive limits, `SkillFolderScanner`, `routing.rs`, and bounded/cancellable process-group `probe.rs`.
2. **Source 1 — Claude Code (`ClaudeStreamJsonSource`)**:
   - At-rest `initialize` probe + live `system/init` & `commands_changed` observation + `anthropic-skills:<name>` dedup + `.claude/commands/**/*.md` fallback.
3. **Source 2 — Generic ACP (`AcpSource` + `AcpDialect`)**:
   - Generic ACP probe & live observer (`available_commands_update`), verified on **three** ACP harnesses (`omp`, `opencode`, `antigravity-cli`) — demonstrating that adding a second/third ACP harness needs only TOML profile data.
4. **Source 3 — Pi (`PiRpcSource`)**:
   - Sessionless `pi --mode rpc` `get_commands` probe (`data.commands[]`, handling pre-prefixed `skill:` cleanly).
5. **Source 4 — Codex (`CodexAppServerSource`)**:
   - `codex app-server` `skills/list` probe + `~/.codex/skills` & `.agents/skills` fallback + `$name` skill invocation + text-driven `/goal`.
6. **Shared GPUI Slash Picker & Routing** (`termivex-app`):
   - Wire catalog cache & probes into `AgentDrawerState`, render Orca-style picker above composer, hook `Up`/`Down`/`Enter`/`Tab`/`Esc` and mouse click, route host commands vs text commands.
7. **Tests, Docs & Final Verification**:
   - Unit tests for all fixtures, malformed/over-limit inputs, profile-driven merges (Codex `$skills`+`/goal`, Hermes no scanned skills, OpenCode keeps scanned skills, Claude skips `.agents/skills`), routing table, folder scanner edge cases, and probe lifecycle/orphan cleanup (`#[ignore]` integration tests for live binaries).
   - Update `README.md` ("AI agents" section) and `CHANGELOG.md`.
   - Pass `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.

---

## Resizable Right Agent Sidebar (Added per User Request)

- Replace the fixed width (`440px` / `580px`) on the docked Right Agent Sidebar with a smooth draggable resize handle on its left edge (`cursor_col_resize()`).
- Dynamic width range: `340px` – `960px` (default `460px`), persisted in SQLite `app_settings` (`agent_drawer_width`).
- Chat timeline & composer inside the docked sidebar adapt smoothly to the dragged width (removing the artificial `560px` clamp when widened so Markdown tables and Code Cards breathe cleanly).

---

## Branching

Created branch `feat/slash-commands` off `feat/agent-broker` so it builds directly on the existing Agent Hub (`agents/harnesses.toml`), Agent Broker, and Native Chat UI (`agent_drawer.rs`).

