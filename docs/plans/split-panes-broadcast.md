# Feature Plan: Split Panes + Broadcast Input

- **Roadmap item:** Phase 1, Feature 3 — Split panes + broadcast input
- **Working branch:** `feat/ssh-client-import` (completing Phase 1 on this branch before merging to `main`)
- **Status:** Draft plan — awaiting approval before implementation

---

## 1. Goal

Let sysadmins open multiple terminals side-by-side (horizontally and vertically) inside a single workspace tab — each running either a local shell or an SSH connection — resize and navigate between them with the keyboard, and optionally broadcast keystrokes and smart-pastes to a selected group of panes with strong visual & `production`-tag safety guards.

---

## 2. Architecture & Approach

### 2.1 Pure Split-Tree Data Structure (`crates/termivex-core/src/pane_tree.rs`)

Build a UI-agnostic, fully unit-tested binary split tree in `termivex-core` so every layout mutation and broadcast-target rule is verified by unit tests:

```rust
pub enum SplitAxis {
    Horizontal, // side-by-side (left | right) -> gpui_kit h_resizable
    Vertical,   // stacked (top / bottom)      -> gpui_kit v_resizable
}

pub enum PaneNode {
    Leaf(String), // pane_id
    Split {
        id: String,
        axis: SplitAxis,
        first: Box<PaneNode>,
        second: Box<PaneNode>,
    },
}
```

Core pure operations:
- `PaneNode::split_leaf(target_pane_id, axis, new_pane_id) -> bool`
- `PaneNode::remove_leaf(target_pane_id) -> RemoveOutcome` (collapses parent split automatically when a sibling closes, or signals last pane closed)
- `PaneNode::leaf_ids(&self) -> Vec<String>` (stable left-to-right / top-to-bottom order for `Next/Prev Pane` keyboard cycling)
- `PaneNode::neighbor(&self, current_pane_id, direction) -> Option<String>` (directional keyboard focus navigation)
- `BroadcastState` helper:
  - `enabled: bool`
  - `selected_panes: HashSet<String>` (exact group of panes receiving broadcast input)
  - `resolve_targets(focused_pane_id) -> Vec<String>` (returns the exact selected panes when broadcast is active and `focused_pane_id` is in the group, or just `[focused_pane_id]` otherwise — guarantees typing never leaks to unselected panes!)
  - `production_panes(...) -> Vec<String>` (detects any target pane whose host has tag `production` case-insensitively)

### 2.2 Per-Pane Workspace Model (`crates/termivex-app/src/app_models.rs`)

Refactor `WorkspaceTab` cleanly so a 1-pane tab behaves identically to today while seamlessly scaling to arbitrary splits:

```rust
pub struct TerminalPane {
    pub id: String,
    pub session_id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub kind: TabKind,
    pub status: TabStatus,
    pub cwd: Option<String>,
    pub is_production: bool, // true if host has `production` tag
    pub mux_notice_shown: bool,
    pub reconnect_tx: Option<tokio::sync::watch::Sender<Option<ReconnectSignal>>>,
    pub terminal: Entity<TerminalView>,
}

pub struct WorkspaceTab {
    pub id: String,
    pub title: String,
    pub layout: PaneNode,
    pub panes: Vec<TerminalPane>,
    pub focused_pane_id: String,
    pub broadcast: BroadcastState,
    pub files_open: bool,
    pub files_panel: Entity<FilesPanelView>,
}
```

- All existing single-pane features (auto-reconnect overlay, `tmux`/`zellij` notice, `FilesPanel`, `Find`, `Paste`, `Clear`, `CoreEvent::TerminalOutput`/`TerminalExit`) automatically route to the matching `TerminalPane` by `session_id` or `focused_pane_id`!
- Closing a pane (`Ctrl+Shift+D` or pane `×` button) closes only that pane's session and collapses the split cleanly; closing the **last** pane closes the tab (still guarding unsaved files in `FilesPanel`).

### 2.3 Creating Splits (Local Shell or SSH Host)

In the Terminal Workspace Action Bar (and via keyboard shortcuts):
- **Split Right** (`Ctrl+Shift+E` / `Cmd+D`) — splits focused pane horizontally (left | right).
- **Split Down** (`Ctrl+Shift+O` / `Cmd+Shift+D`) — splits focused pane vertically (top / bottom).
- Default split action opens the **same kind** as the focused pane (or lets user pick from a compact **Split With Host…** dropdown/modal: Local Shell, any saved Vault SSH Host, or any `~/.ssh/config` host — super useful when sysadmins want 3 different servers in 1 tab!).
- Keyboard focus navigation:
  - `Ctrl+Shift+]` / `Ctrl+Shift+[` (or `Alt+Arrow` keys): cycle / move focus between panes in the active tab.
  - Visible focus ring: focused pane gets a clean `ACCENT` (or amber/terracotta when broadcasting) border and highlighted mini header bar showing status dot, pane title, broadcast membership checkbox (when 2+ panes exist), and close `×` button.
- Resizing: each `PaneNode::Split` renders via `gpui_kit::component::resizable::{h_resizable, v_resizable, resizable_panel}` so every divider is smoothly draggable.

### 2.4 Broadcast Mode & Safety Guards

1. **Toggle Broadcast**:
   - Action bar button **`Broadcast`** (visible when a tab has 2+ panes) + 1-shortcut toggle **`Ctrl+Shift+I` / `Cmd+Shift+I`**.
   - Turning broadcast **off** is always 1 instant keypress (`Ctrl+Shift+I`) or clicking **"Stop Broadcasting"** on the banner, and the visual change (banner disappears + borders revert) is immediate.
2. **Selecting Target Panes**:
   - Enabling broadcast defaults to selecting all panes in the active tab (or preserving the user's current selection if already customized).
   - Each pane header shows a compact toggleable pill (`BCAST` / checkbox) so the user can include/exclude individual panes at any time — typing reaches **only** the selected panes.
3. **Production Tag Confirmation Guard**:
   - Before enabling broadcast (or before adding a `production`-tagged pane into an active broadcast group), check `is_production` (host tag matches `"production"` case-insensitively).
   - If any target pane is tagged `production`, open a clear confirmation modal (`ActiveModal::ConfirmBroadcast`) listing the production host name(s) and requiring explicit confirmation before activating broadcast!
4. **Clear Visual Indicators**:
   - Active broadcast banner directly under the terminal action bar: high-visibility warm amber/terracotta strip **`"Broadcasting to N panes"`** + quick **Stop (`Ctrl+Shift+I`)** button.
   - Every pane currently receiving broadcast input gets a clearly coloured **`WARN` / `ACCENT` border (`2px`)** and a bright `BROADCAST` badge in its pane header; non-participating panes stay muted/unbordered so it is impossible to mistake which panes will receive keystrokes.
5. **Input & Smart-Paste Routing (`TerminalView`)**:
   - `TerminalView` holds an optional `Arc<Mutex<Vec<BroadcastSink>>>` (each sink holds `{ session_id, bracketed_paste }` for the selected broadcast panes).
   - `send_bytes`: if broadcast sinks are active for this pane, writes the encoded keystroke bytes to every selected sink session; otherwise writes only to `self.session_id`.
   - `smart_paste`: reads the clipboard **once** through `read_clipboard_with_timeout`, wraps with each sink's own `bracketed_paste` guard (`\x1b[200~ ... \x1b[201~`), and delivers to every selected sink session!

---

## 3. Files to Create / Modify

### New files
- `crates/termivex-core/src/pane_tree.rs` — `SplitAxis`, `PaneNode`, `BroadcastState`, pure tree & broadcast unit tests.

### Modified files
- `crates/termivex-core/src/lib.rs` — expose `pub mod pane_tree;`.
- `crates/termivex-app/src/app_models.rs` — `TerminalPane`, `WorkspaceTab` split-tree fields, `SplitHostPickerModal`, `ConfirmBroadcastModal`, `ActiveModal` variants.
- `crates/termivex-app/src/terminal_view.rs` — `BroadcastSink` support in `send_bytes` & `smart_paste`, focus/click callback hook so clicking any pane updates `tab.focused_pane_id`.
- `crates/termivex-app/src/main.rs` — recursive split renderer (`h_resizable` / `v_resizable`), pane headers, visible focus & broadcast borders, `"Broadcasting to N panes"` banner, split/close/focus/broadcast shortcuts in keystroke interceptor, per-pane reconnect & event routing.
- `crates/termivex-app/src/views/modals.rs` — `ActiveModal::ConfirmBroadcast` (production safety guard) and `ActiveModal::SplitHostPicker` (pick Local Shell or any Vault / `~/.ssh/config` host to open in a new split pane).
- `README.md` & `CHANGELOG.md` — document Split Panes, Broadcast Mode + production safety guard, and add all new default keyboard shortcuts to the shortcuts table.

---

## 4. Dependencies & Schema Impact

- **Dependencies:** **Zero new crates required** (`gpui_kit::component::resizable::{h_resizable, v_resizable, resizable_panel}` is already in the workspace).
- **On-disk schema / file formats:** **Zero changes** — split layout and broadcast mode are purely runtime session state; `vault.db`, `.tvex`, and `.tvault` are untouched.

---

## 5. Cross-Platform Coverage

- **Linux, Windows, macOS:** Full identical support for horizontal/vertical splits, resizable dividers, keyboard focus switching (`Ctrl+Shift+...` on Linux/Windows, `Cmd+...` on macOS), broadcast input, smart-paste broadcast, and production confirmation guard.

---

## 6. Test Plan

- **Unit tests (`termivex-core::pane_tree`):**
  - Horizontal & vertical nested splits, leaf ordering, and collapsing parent split on pane close.
  - Closing the last leaf signals tab close cleanly.
  - Directional / next-prev focus cycling across nested splits.
  - `BroadcastState::resolve_targets`: verifies typing reaches **exact** selected panes when enabled, excludes unselected panes, and collapses to single pane immediately when disabled.
  - Production tag detection (`"production"`, `"Production"`, mixed tags).
- **Workspace gate:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build --bin termivex`.

---

## 7. Open Questions (Please Confirm Before Coding)

1. **Production tag matching:** Roadmap specifies hosts tagged `production`. Should the confirmation guard match **only `production`** (case-insensitive), or also shorthand **`prod`**?
2. **Default split action on shortcut (`Ctrl+Shift+E` / `Ctrl+Shift+O`):** OK if the shortcut immediately opens a split matching the current pane (same SSH host or local shell for instant speed), while the toolbar **`Split ▾`** button lets you pick **any** host (Local Shell / Vault Host / `~/.ssh/config`) to open side-by-side?
