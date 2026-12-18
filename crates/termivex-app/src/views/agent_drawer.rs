//! Orca-inspired AI Agent Chat UI — available both as a docked **Right Agent Sidebar**
//! (alongside your SSH/local terminals & Vault) and as a **Full-Screen Agents Mode** workspace.
//!
//! Features:
//! - Header Harness Dropdown with official HD brand icons (auto-loads saved Default Harness)
//! - Orca-style rich Composer: `+` attach any file, `Ctrl+V` screenshot paste, Shield Permission
//!   popover (`Ask for approval`, `Accept edits`, `Full access`), Model & Effort popover (live CLI
//!   model discovery + search + `Low/Med/High/Max`), live Context Token Meter popover, and Send/Stop
//! - Orca-style live turn timeline: `Working for Ns` live clock, grouped live tool activity line,
//!   visible vertical scrollbar, Jump-to-Latest button, and right-edge Message Rail ticks
//! - Multi-thread conversation list persisted in SQLite

use crate::TermivexApp;
use crate::app_models::{
    AgentChatMessage, AgentChatRole, AgentChatThread, AgentChatToolCall, AgentDrawerPopover,
    NavSection, TabKind,
};
use crate::theme::{
    self, ACCENT, ACCENT_SOFT, CANVAS, CHROME, DANGER, DANGER_SOFT, FG, HdButtonExt, LINE,
    LINE_STRONG, MUTED, OK, OK_SOFT, RAISED, SOFT, SURFACE, WARN, WARN_SOFT,
};
use gpui_kit::assets::IconName;
use gpui_kit::base::{Scrollbar, ScrollbarMode};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Textarea;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, Context, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, PathBuilder, PathPromptOptions, SharedString, StatefulInteractiveElement,
    StyleRefinement, Styled, Window, canvas, div, img, point, px,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
use termivex_core::agent::chat::{
    AgentChatEvent, AgentChatTurnRequest, AgentEffortLevel, AgentPermissionMode,
    HarnessModelOption, PermissionCategory, PermissionChoiceKind, PermissionDecision,
    default_model_entry, discover_harness_models, spawn_chat_turn,
};
use termivex_core::agent::commands::mcp::{
    McpServerStatus, discover_mcp_servers_streaming, toggle_mcp_server,
};
use termivex_core::agent::commands::probe::{
    CatalogCacheKey, DEFAULT_PROBE_TIMEOUT, ProbeRequest, discover_command_catalog,
};
use termivex_core::agent::commands::routing::{
    ActiveSlashQuery, RoutedCommand, parse_active_slash_query, route_picked_command,
    route_submitted_input,
};
use termivex_core::agent::commands::skills::{
    compute_roots_fingerprint, default_home_dir, resolve_skill_roots,
};
use termivex_core::agent::commands::{
    CommandCatalog, CommandOwner, HostAction, SlashCommand, merge_catalog,
};
use termivex_core::agent::{CommandProfile, ENV_AGENT_TOKEN, ENV_BROKER_ADDR};
use termivex_core::clipboard_manager::write_clipboard_text;
use termivex_core::db::AgentChatThreadRecord;
use uuid::Uuid;

pub const SETTING_DEFAULT_AGENT_HARNESS: &str = "default_agent_harness";
pub const SETTING_DEFAULT_AGENT_PERMISSION: &str = "default_agent_permission";
pub const SETTING_AGENT_DRAWER_WIDTH: &str = "agent_drawer_width";
pub const DEFAULT_AGENT_DRAWER_WIDTH: f32 = 460.0;
pub const MIN_AGENT_DRAWER_WIDTH: f32 = 340.0;
pub const MAX_AGENT_DRAWER_WIDTH: f32 = 960.0;

impl TermivexApp {
    /// Persist the user's Default Agent Harness and switch the active drawer to it.
    pub fn set_default_agent_harness(&mut self, harness_id: String, cx: &mut Context<Self>) {
        let _ = self
            .core
            .db
            .set_app_setting(SETTING_DEFAULT_AGENT_HARNESS, &harness_id);
        self.agent_drawer.default_harness_id = harness_id.clone();
        self.agent_drawer.active_harness_id = harness_id.clone();
        self.ensure_harness_models_loaded(&harness_id, cx);
        self.ensure_harness_commands_loaded(&harness_id, cx);
        self.banner_info = Some(format!(
            "Default agent harness set to {}.",
            self.harness_display_name(&harness_id)
        ));
        cx.notify();
    }

    /// Persist default permission mode (used by composer Shield menu & Agents Hub settings).
    pub fn set_agent_permission_mode(&mut self, mode: AgentPermissionMode, cx: &mut Context<Self>) {
        self.agent_drawer.permission_mode = mode;
        self.agent_drawer.open_popover = None;
        let _ = self
            .core
            .db
            .set_app_setting(SETTING_DEFAULT_AGENT_PERMISSION, mode.as_str());
        cx.notify();
    }

    /// Scroll chat timeline to the latest bottom message both immediately and right after
    /// GPUI finishes laying out Markdown tables/code blocks.
    pub fn schedule_chat_scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.agent_drawer.chat_scroll_handle.scroll_to_bottom();
        cx.spawn(async move |this, cx| {
            for delay_ms in [35_u64, 140_u64] {
                cx.background_executor()
                    .timer(Duration::from_millis(delay_ms))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.agent_drawer.chat_scroll_handle.scroll_to_bottom();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn toggle_agent_drawer(&mut self, cx: &mut Context<Self>) {
        if self.agent_drawer.full_screen {
            self.agent_drawer.full_screen = false;
            self.agent_drawer.open = true;
            self.schedule_chat_scroll_to_bottom(cx);
            cx.notify();
            return;
        }
        self.agent_drawer.open = !self.agent_drawer.open;
        self.agent_drawer.open_popover = None;
        if self.agent_drawer.open {
            // Auto-select saved default harness if no thread is active yet
            let default_id = self.resolve_default_harness_id();
            if self.agent_drawer.active_thread_id.is_none() {
                self.agent_drawer.active_harness_id = default_id.clone();
            }
            let hid = self.resolve_active_drawer_harness_id();
            self.ensure_harness_models_loaded(&hid, cx);
            self.ensure_harness_commands_loaded(&hid, cx);
            self.schedule_chat_scroll_to_bottom(cx);
        }
        cx.notify();
    }

    pub fn open_agents_fullscreen_mode(&mut self, cx: &mut Context<Self>) {
        let default_id = self.resolve_default_harness_id();
        if self.agent_drawer.active_thread_id.is_none() {
            self.agent_drawer.active_harness_id = default_id;
        }
        self.agent_drawer.full_screen = true;
        self.agent_drawer.open = true;
        self.agent_drawer.open_popover = None;
        let hid = self.resolve_active_drawer_harness_id();
        self.ensure_harness_models_loaded(&hid, cx);
        self.ensure_harness_commands_loaded(&hid, cx);
        self.schedule_chat_scroll_to_bottom(cx);
        cx.notify();
    }

    /// Open the right-side Agent Sidebar focused on a specific harness in Chat mode.
    pub fn open_agent_in_drawer(&mut self, harness_id: String, cx: &mut Context<Self>) {
        self.agent_drawer.open = true;
        self.agent_drawer.open_popover = None;
        self.agent_drawer.active_harness_id = harness_id.clone();
        // Focus existing thread for this harness or create/select cleanly
        if let Some(t) = self
            .agent_drawer
            .threads
            .iter()
            .rev()
            .find(|t| t.harness_id == harness_id)
        {
            self.agent_drawer.active_thread_id = Some(t.id.clone());
        } else {
            self.agent_drawer.active_thread_id = None;
        }
        self.ensure_harness_models_loaded(&harness_id, cx);
        self.ensure_harness_commands_loaded(&harness_id, cx);
        self.schedule_chat_scroll_to_bottom(cx);
        cx.notify();
    }

    pub fn select_agent_drawer_harness(&mut self, harness_id: String, cx: &mut Context<Self>) {
        self.agent_drawer.active_harness_id = harness_id.clone();
        self.agent_drawer.open_popover = None;
        self.agent_drawer.slash_picker_selected = 0;
        self.agent_drawer.slash_picker_dismissed_for = None;
        if let Some(t) = self
            .agent_drawer
            .threads
            .iter()
            .rev()
            .find(|t| t.harness_id == harness_id)
        {
            self.agent_drawer.active_thread_id = Some(t.id.clone());
        } else {
            self.agent_drawer.active_thread_id = None;
        }
        self.ensure_harness_models_loaded(&harness_id, cx);
        self.ensure_harness_commands_loaded(&harness_id, cx);
        self.schedule_chat_scroll_to_bottom(cx);
        cx.notify();
    }

    pub fn ensure_harness_models_loaded(&mut self, harness_id: &str, cx: &mut Context<Self>) {
        if self.agent_drawer.model_catalogs.contains_key(harness_id)
            || self.agent_drawer.model_loading.contains(harness_id)
        {
            return;
        }
        self.refresh_harness_models(harness_id, cx);
    }

    pub fn refresh_harness_models(&mut self, harness_id: &str, cx: &mut Context<Self>) {
        // Seed honest Default row while live CLI model probe runs in background
        self.agent_drawer
            .model_catalogs
            .entry(harness_id.to_string())
            .or_insert_with(|| vec![default_model_entry(harness_id)]);

        let bin_opt = self
            .available_agent_harnesses()
            .into_iter()
            .find(|(id, _, _)| id == harness_id)
            .map(|(_, _, b)| PathBuf::from(b));

        if let Some(bin) = bin_opt
            && matches!(
                harness_id,
                "claude-code" | "codex" | "opencode" | "pi" | "omp" | "antigravity-cli"
            )
        {
            let hid = harness_id.to_string();
            self.agent_drawer.model_loading.insert(hid.clone());
            let rt = self.rt.clone();
            cx.spawn(async move |this, cx| {
                let hid_bg = hid.clone();
                let res = rt
                    .spawn_blocking(move || discover_harness_models(&hid_bg, &bin))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.agent_drawer.model_loading.remove(&hid);
                    if let Ok(models) = res
                        && !models.is_empty()
                    {
                        this.agent_drawer.model_catalogs.insert(hid, models);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub fn prompt_attach_agent_files(&mut self, cx: &mut Context<Self>) {
        self.agent_drawer.open_popover = None;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach file(s) to agent message".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |this, cx| {
                    for p in paths {
                        if !this.agent_drawer.attachments.iter().any(|x| x == &p) {
                            this.agent_drawer.attachments.push(p);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn resolve_default_harness_id(&self) -> String {
        let available = self.available_agent_harnesses();
        if available
            .iter()
            .any(|(id, _, _)| id == &self.agent_drawer.default_harness_id)
        {
            self.agent_drawer.default_harness_id.clone()
        } else {
            available
                .first()
                .map(|(id, _, _)| id.clone())
                .unwrap_or_else(|| self.agent_drawer.default_harness_id.clone())
        }
    }

    pub fn resolve_active_drawer_harness_id(&self) -> String {
        let available = self.available_agent_harnesses();
        if available
            .iter()
            .any(|(id, _, _)| id == &self.agent_drawer.active_harness_id)
        {
            self.agent_drawer.active_harness_id.clone()
        } else {
            self.resolve_default_harness_id()
        }
    }

    pub fn harness_display_name(&self, harness_id: &str) -> String {
        self.available_agent_harnesses()
            .into_iter()
            .find(|(id, _, _)| id == harness_id)
            .map(|(_, name, _)| name)
            .unwrap_or_else(|| match harness_id {
                "claude-code" => "Claude Code".into(),
                "codex" => "OpenAI Codex CLI".into(),
                "opencode" => "OpenCode".into(),
                "pi" => "Pi Coding Agent".into(),
                "omp" => "omp (Oh My Pi)".into(),
                "antigravity-cli" => "Antigravity CLI".into(),
                other => other.to_string(),
            })
    }

    pub fn start_new_agent_thread(&mut self, cx: &mut Context<Self>) {
        self.cancel_active_agent_chat_turn(cx);
        self.agent_drawer.open_popover = None;
        self.agent_drawer.attachments.clear();
        let hid = self.resolve_active_drawer_harness_id();
        let new_id = Uuid::new_v4().to_string();
        self.agent_drawer
            .threads
            .push(AgentChatThread::new(new_id.clone(), hid));
        self.agent_drawer.active_thread_id = Some(new_id);
        cx.notify();
    }

    pub fn select_agent_thread(&mut self, thread_id: String, cx: &mut Context<Self>) {
        if let Some(t) = self.agent_drawer.threads.iter().find(|t| t.id == thread_id) {
            let hid = t.harness_id.clone();
            self.agent_drawer.active_thread_id = Some(thread_id);
            self.agent_drawer.active_harness_id = hid.clone();
            self.agent_drawer.open_popover = None;
            self.ensure_harness_models_loaded(&hid, cx);
            self.ensure_harness_commands_loaded(&hid, cx);
            self.schedule_chat_scroll_to_bottom(cx);
            cx.notify();
        }
    }

    pub fn delete_agent_thread(&mut self, thread_id: String, cx: &mut Context<Self>) {
        let was_active = self.agent_drawer.active_thread_id.as_deref() == Some(&thread_id);
        if was_active {
            self.cancel_active_agent_chat_turn(cx);
        }
        let _ = self.core.db.delete_agent_chat_thread(&thread_id);
        self.agent_drawer.threads.retain(|t| t.id != thread_id);
        if was_active {
            self.agent_drawer.active_thread_id =
                self.agent_drawer.threads.last().map(|t| t.id.clone());
        }
        cx.notify();
    }

    fn persist_agent_thread(&self, thread_id: &str) {
        let Some(t) = self.agent_drawer.threads.iter().find(|t| t.id == thread_id) else {
            return;
        };
        let Ok(messages_json) = serde_json::to_string(&t.messages) else {
            return;
        };
        let rec = AgentChatThreadRecord {
            id: t.id.clone(),
            harness_id: t.harness_id.clone(),
            title: t.title.clone(),
            resume_session_id: t.resume_session_id.clone(),
            model: t.model.clone(),
            input_tokens: t.input_tokens,
            output_tokens: t.output_tokens,
            context_window: t.context_window,
            messages_json,
            updated_at: chrono::Utc::now().to_rfc3339(),
        };
        let _ = self.core.db.save_agent_chat_thread(&rec);
    }

    pub fn copy_chat_message_with_feedback(
        &mut self,
        msg_id: String,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let _ = write_clipboard_text(text);
        self.agent_drawer.copied_message_id = Some(msg_id.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1800))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.agent_drawer.copied_message_id.as_deref() == Some(msg_id.as_str()) {
                    this.agent_drawer.copied_message_id = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Copy a Markdown code block and flip its button to a check mark for 1.8 s.
    pub fn copy_code_block_with_feedback(
        &mut self,
        key: String,
        code: String,
        cx: &mut Context<Self>,
    ) {
        let _ = write_clipboard_text(code);
        self.agent_drawer.copied_code_key = Some(key.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1800))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.agent_drawer.copied_code_key.as_deref() == Some(key.as_str()) {
                    this.agent_drawer.copied_code_key = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn submit_agent_drawer_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.agent_drawer.composer.read(cx).value().to_string();
        let prompt = raw.trim().to_string();
        if prompt.is_empty() && self.agent_drawer.attachments.is_empty() {
            return;
        }
        self.agent_drawer.slash_picker_dismissed_for = None;
        self.agent_drawer.slash_picker_selected = 0;
        self.agent_drawer.composer.update(cx, |ta, cx| {
            ta.set_value("", window, cx);
        });
        if prompt.is_empty() {
            self.send_agent_chat_prompt("Analyze the attached file(s).".to_string(), cx);
            return;
        }
        let catalog = self.active_command_catalog();
        match route_submitted_input(&prompt, &catalog) {
            RoutedCommand::Host(action) => {
                self.execute_host_slash_action(action, window, cx);
            }
            RoutedCommand::SendText(text) => {
                self.send_agent_chat_prompt(text, cx);
            }
        }
    }

    pub fn harness_command_profile(&self, harness_id: &str) -> CommandProfile {
        self.agent_hub_report
            .harnesses
            .iter()
            .find(|h| h.spec.id == harness_id)
            .map(|h| h.spec.commands.clone())
            .unwrap_or_default()
    }

    fn all_command_profiles(&self) -> HashMap<String, CommandProfile> {
        self.agent_hub_report
            .harnesses
            .iter()
            .map(|h| (h.spec.id.clone(), h.spec.commands.clone()))
            .collect()
    }

    fn active_command_catalog(&self) -> CommandCatalog {
        let hid = self.resolve_active_drawer_harness_id();
        if let Some(cat) = self.agent_drawer.command_catalogs.get(&hid) {
            cat.clone()
        } else {
            let profile = self.harness_command_profile(&hid);
            merge_catalog(&hid, &profile, Vec::new(), Vec::new(), String::new())
        }
    }

    pub fn ensure_harness_commands_loaded(&mut self, harness_id: &str, cx: &mut Context<Self>) {
        let profile = self.harness_command_profile(harness_id);
        let all_profiles = self.all_command_profiles();
        let cwd = self.active_local_cwd().map(PathBuf::from);
        let home_dir = default_home_dir();
        let skill_roots = resolve_skill_roots(
            harness_id,
            &profile,
            &all_profiles,
            home_dir.as_deref(),
            cwd.as_deref(),
        );
        let root_fingerprint = compute_roots_fingerprint(&skill_roots);

        let bin_path = self
            .available_agent_harnesses()
            .into_iter()
            .find(|(id, _, _)| id == harness_id)
            .map(|(_, _, b)| PathBuf::from(b));
        let version = self
            .agent_hub_report
            .harnesses
            .iter()
            .find(|h| h.spec.id == harness_id)
            .and_then(|h| h.version.clone())
            .unwrap_or_default();

        let cache_key = CatalogCacheKey {
            harness_id: harness_id.to_string(),
            binary_path: bin_path.clone().unwrap_or_default(),
            version: version.clone(),
            cwd: cwd.clone().unwrap_or_default(),
            root_fingerprint: root_fingerprint.clone(),
        };

        if let Some(cached) = self.agent_drawer.command_cache.get(&cache_key) {
            self.agent_drawer
                .command_catalogs
                .insert(harness_id.to_string(), cached);
            return;
        }
        if self.agent_drawer.command_loading.contains(harness_id) {
            return;
        }

        // Seed immediate host + text-driven commands while bounded background probe runs
        let mut seed = merge_catalog(
            harness_id,
            &profile,
            Vec::new(),
            Vec::new(),
            root_fingerprint,
        );
        seed.loading = true;
        self.agent_drawer
            .command_catalogs
            .entry(harness_id.to_string())
            .or_insert(seed);
        self.agent_drawer
            .command_loading
            .insert(harness_id.to_string());

        let hid = harness_id.to_string();
        let req = ProbeRequest {
            harness_id: hid.clone(),
            binary_path: bin_path,
            version,
            cwd,
            profile,
            all_profiles,
            timeout: DEFAULT_PROBE_TIMEOUT,
        };
        let cache = self.agent_drawer.command_cache.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn_blocking(move || discover_command_catalog(&req))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.agent_drawer.command_loading.remove(&hid);
                if let Ok(cat) = res {
                    cache.insert(cache_key, cat.clone());
                    this.agent_drawer.command_catalogs.insert(hid, cat);
                } else if let Some(existing) = this.agent_drawer.command_catalogs.get_mut(&hid) {
                    existing.loading = false;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn active_slash_query(&self, cx: &App) -> Option<ActiveSlashQuery> {
        let val = self.agent_drawer.composer.read(cx).value();
        if self.agent_drawer.slash_picker_dismissed_for.as_deref() == Some(val.as_str()) {
            return None;
        }
        let hid = self.resolve_active_drawer_harness_id();
        let profile = self.harness_command_profile(&hid);
        let allow_dollar = profile.skill_prefix == "$";
        parse_active_slash_query(val.as_str(), allow_dollar)
    }

    pub fn is_slash_picker_open(&self, cx: &App) -> bool {
        self.active_slash_query(cx).is_some()
    }

    fn filtered_slash_commands(&self, cx: &App) -> Vec<SlashCommand> {
        let Some(q) = self.active_slash_query(cx) else {
            return Vec::new();
        };
        let catalog = self.active_command_catalog();
        catalog
            .filter(q.trigger, &q.query)
            .into_iter()
            .cloned()
            .collect()
    }

    pub fn dismiss_slash_picker_if_open(&mut self, cx: &mut Context<Self>) -> bool {
        if self.active_slash_query(cx).is_some() {
            let val = self.agent_drawer.composer.read(cx).value().to_string();
            self.agent_drawer.slash_picker_dismissed_for = Some(val);
            cx.notify();
            true
        } else {
            false
        }
    }

    // -----------------------------------------------------------------------
    // `@` File & Allowed Vault Host Mention Picker
    // -----------------------------------------------------------------------

    fn active_at_mention(&self, cx: &App) -> Option<(usize, String)> {
        let val = self.agent_drawer.composer.read(cx).value();
        if self.agent_drawer.mention_picker_dismissed_for.as_deref() == Some(val.as_str()) {
            return None;
        }
        parse_active_at_mention(val.as_str())
    }

    pub fn is_mention_picker_open(&self, cx: &App) -> bool {
        self.active_at_mention(cx).is_some()
    }

    pub fn dismiss_mention_picker_if_open(&mut self, cx: &mut Context<Self>) -> bool {
        if self.active_at_mention(cx).is_some() {
            let val = self.agent_drawer.composer.read(cx).value().to_string();
            self.agent_drawer.mention_picker_dismissed_for = Some(val);
            cx.notify();
            true
        } else {
            false
        }
    }

    fn ensure_mention_files_cached(&mut self) {
        let cwd = self.active_local_cwd().map(PathBuf::from);
        if cwd.is_none() || self.agent_drawer.mention_files_cache_cwd == cwd {
            return;
        }
        if let Some(root) = cwd {
            self.agent_drawer.mention_files_cache = scan_workspace_mention_files(&root, 400);
            self.agent_drawer.mention_files_cache_cwd = Some(root);
        }
    }

    fn filtered_at_mentions(&self, cx: &App) -> Vec<AtMentionCandidate> {
        let Some((_, query)) = self.active_at_mention(cx) else {
            return Vec::new();
        };
        let q_lc = query.to_ascii_lowercase();
        let mut hits: Vec<(i64, AtMentionCandidate)> = Vec::new();

        // 1. Allowed SSH Vault hosts
        for h in &self.hosts {
            if h.agent_access.eq_ignore_ascii_case("none") {
                continue;
            }
            let score = if q_lc.is_empty() {
                Some(500)
            } else if h.label.to_ascii_lowercase().starts_with(&q_lc) {
                Some(1000)
            } else {
                termivex_core::fuzzy::fuzzy_score(&q_lc, &h.label)
                    .or_else(|| termivex_core::fuzzy::fuzzy_score(&q_lc, &h.address))
            };
            if let Some(s) = score {
                hits.push((
                    s + 50,
                    AtMentionCandidate::Host {
                        alias: h.label.clone(),
                        subtitle: format!("{} · {}", h.address, h.agent_access),
                    },
                ));
            }
        }

        // 2. Workspace files (from cached scan, or quick on-the-fly scan if uncached yet)
        let cwd = self
            .agent_drawer
            .mention_files_cache_cwd
            .clone()
            .or_else(|| self.active_local_cwd().map(PathBuf::from));
        let files_ref: Vec<PathBuf> = if !self.agent_drawer.mention_files_cache.is_empty() {
            self.agent_drawer.mention_files_cache.clone()
        } else if let Some(ref root) = cwd {
            scan_workspace_mention_files(root, 200)
        } else {
            Vec::new()
        };

        for full in files_ref {
            let rel = cwd
                .as_ref()
                .and_then(|r| full.strip_prefix(r).ok())
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| full.to_string_lossy().to_string());
            let score = if q_lc.is_empty() {
                Some(200)
            } else if rel.to_ascii_lowercase().starts_with(&q_lc) {
                Some(900)
            } else {
                termivex_core::fuzzy::fuzzy_score(&q_lc, &rel)
            };
            if let Some(s) = score {
                hits.push((
                    s,
                    AtMentionCandidate::File {
                        rel_path: rel,
                        full_path: full,
                    },
                ));
            }
        }

        hits.sort_by_key(|h| std::cmp::Reverse(h.0));
        hits.into_iter().take(24).map(|(_, c)| c).collect()
    }

    pub fn move_mention_picker_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.ensure_mention_files_cached();
        let items = self.filtered_at_mentions(cx);
        if items.is_empty() {
            self.agent_drawer.mention_picker_selected = 0;
            return;
        }
        let len = items.len() as isize;
        let cur = (self.agent_drawer.mention_picker_selected as isize).clamp(0, len - 1);
        let next = (cur + delta).rem_euclid(len) as usize;
        self.agent_drawer.mention_picker_selected = next;
        self.agent_drawer.mention_picker_scroll.scroll_to_item(next);
        cx.notify();
    }

    pub fn accept_mention_picker_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_mention_files_cached();
        let items = self.filtered_at_mentions(cx);
        if items.is_empty() {
            return;
        }
        let idx = self
            .agent_drawer
            .mention_picker_selected
            .min(items.len() - 1);
        let picked = items[idx].clone();
        self.pick_at_mention(picked, window, cx);
    }

    fn pick_at_mention(
        &mut self,
        picked: AtMentionCandidate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((at_idx, _)) = self.active_at_mention(cx) else {
            return;
        };
        let current = self.agent_drawer.composer.read(cx).value().to_string();
        let prefix = &current[..at_idx.min(current.len())];

        let replacement = match picked {
            AtMentionCandidate::Host { alias, .. } => format!("{alias} "),
            AtMentionCandidate::File {
                rel_path,
                full_path,
            } => {
                if !self
                    .agent_drawer
                    .attachments
                    .iter()
                    .any(|p| p == &full_path)
                {
                    self.agent_drawer.attachments.push(full_path);
                }
                format!("@{rel_path} ")
            }
        };

        let next_val = format!("{prefix}{replacement}");
        self.agent_drawer.mention_picker_dismissed_for = None;
        self.agent_drawer.mention_picker_selected = 0;
        self.agent_drawer.composer.update(cx, |ta, cx| {
            ta.set_value(next_val, window, cx);
        });
        cx.notify();
    }

    pub fn move_slash_picker_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let items = self.filtered_slash_commands(cx);
        if items.is_empty() {
            self.agent_drawer.slash_picker_selected = 0;
            return;
        }
        let len = items.len() as isize;
        let cur = (self.agent_drawer.slash_picker_selected as isize).clamp(0, len - 1);
        let next = (cur + delta).rem_euclid(len) as usize;
        self.agent_drawer.slash_picker_selected = next;
        self.agent_drawer.slash_picker_scroll.scroll_to_item(next);
        cx.notify();
    }

    pub fn complete_slash_picker_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.filtered_slash_commands(cx);
        if items.is_empty() {
            return;
        }
        let idx = self.agent_drawer.slash_picker_selected.min(items.len() - 1);
        let token = format!("{} ", items[idx].display_token());
        self.agent_drawer.slash_picker_dismissed_for = None;
        self.agent_drawer.composer.update(cx, |ta, cx| {
            ta.set_value(token, window, cx);
        });
        cx.notify();
    }

    pub fn accept_slash_picker_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.filtered_slash_commands(cx);
        if items.is_empty() {
            self.submit_agent_drawer_composer(window, cx);
            return;
        }
        let idx = self.agent_drawer.slash_picker_selected.min(items.len() - 1);
        let picked = items[idx].clone();
        self.pick_slash_command(picked, window, cx);
    }

    pub fn pick_slash_command(
        &mut self,
        cmd: SlashCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.agent_drawer.slash_picker_dismissed_for = None;
        self.agent_drawer.slash_picker_selected = 0;

        // Commands expecting arguments insert `<token> ` and wait for the user to type args
        if cmd.argument_hint.is_some() {
            let token = format!("{} ", cmd.display_token());
            self.agent_drawer.composer.update(cx, |ta, cx| {
                ta.set_value(token, window, cx);
            });
            cx.notify();
            return;
        }

        self.agent_drawer.composer.update(cx, |ta, cx| {
            ta.set_value("", window, cx);
        });
        match route_picked_command(&cmd, "") {
            RoutedCommand::Host(action) => {
                self.execute_host_slash_action(action, window, cx);
            }
            RoutedCommand::SendText(text) => {
                self.send_agent_chat_prompt(text, cx);
            }
        }
    }

    pub fn execute_host_slash_action(
        &mut self,
        action: HostAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            HostAction::NewChat | HostAction::ClearChat => {
                self.start_new_agent_thread(cx);
            }
            HostAction::OpenMcpPanel => {
                self.open_mcp_servers_panel(cx);
            }
            HostAction::StopTurn => {
                self.cancel_active_agent_chat_turn(cx);
            }
            HostAction::KillSwitch => {
                self.trigger_agent_kill_switch(cx);
            }
            HostAction::OpenAccess => {
                self.agent_drawer.full_screen = false;
                self.active_tab_id = None;
                self.active_section = crate::app_models::NavSection::Agents;
                self.agents_sub_tab = crate::app_models::AgentsSubTab::Permissions;
                cx.notify();
            }
            HostAction::OpenAudit => {
                self.agent_drawer.full_screen = false;
                self.active_tab_id = None;
                self.active_section = crate::app_models::NavSection::Agents;
                self.agents_sub_tab = crate::app_models::AgentsSubTab::Audit;
                cx.notify();
            }
            HostAction::ModelPicker(arg) => {
                let hid = self.resolve_active_drawer_harness_id();
                if let Some(m) = arg {
                    self.agent_drawer.selected_models.insert(hid, m.clone());
                    self.banner_info = Some(format!("Switched model to `{m}`."));
                } else {
                    self.ensure_harness_models_loaded(&hid, cx);
                    self.agent_drawer.open_popover =
                        Some(crate::app_models::AgentDrawerPopover::ModelEffort);
                }
                cx.notify();
            }
            HostAction::SetEffort(arg) => {
                if let Some(lvl) = arg {
                    let parsed = match lvl.to_ascii_lowercase().as_str() {
                        "low" => Some(AgentEffortLevel::Low),
                        "med" | "medium" => Some(AgentEffortLevel::Medium),
                        "high" => Some(AgentEffortLevel::High),
                        "max" => Some(AgentEffortLevel::Max),
                        _ => None,
                    };
                    if let Some(eff) = parsed {
                        self.agent_drawer.effort = eff;
                        self.banner_info = Some(format!("Effort set to {}.", eff.short_label()));
                    } else {
                        self.agent_drawer.open_popover =
                            Some(crate::app_models::AgentDrawerPopover::ModelEffort);
                    }
                } else {
                    self.agent_drawer.open_popover =
                        Some(crate::app_models::AgentDrawerPopover::ModelEffort);
                }
                cx.notify();
            }
            HostAction::SetPlanMode(arg) => {
                if let Some(m) = arg {
                    let parsed = match m.to_ascii_lowercase().as_str() {
                        "ask" | "plan" => Some(AgentPermissionMode::Ask),
                        "accept-edits" | "edits" | "accept" => {
                            Some(AgentPermissionMode::AcceptEdits)
                        }
                        "full" | "full-access" | "auto" => Some(AgentPermissionMode::FullAccess),
                        _ => None,
                    };
                    if let Some(mode) = parsed {
                        self.set_agent_permission_mode(mode, cx);
                    } else {
                        self.agent_drawer.open_popover =
                            Some(crate::app_models::AgentDrawerPopover::Permission);
                        cx.notify();
                    }
                } else {
                    self.agent_drawer.open_popover =
                        Some(crate::app_models::AgentDrawerPopover::Permission);
                    cx.notify();
                }
            }
            HostAction::ShowHosts => {
                // Local zero-cost Vault host summary right in the chat timeline
                let allowed: Vec<_> = self
                    .hosts
                    .iter()
                    .filter(|h| !h.agent_access.eq_ignore_ascii_case("none"))
                    .collect();
                let summary_md = if allowed.is_empty() {
                    "No SSH hosts currently have agent access enabled. Run `/access` to grant Read-Only, Ask, or Auto access in **Agents → Host Permissions**.".to_string()
                } else {
                    let mut rows = String::from(
                        "**Allowed SSH Hosts (Termivex Vault)**\n\n| Alias | Address | User | Access |\n|---|---|---|---|\n",
                    );
                    for h in &allowed {
                        rows.push_str(&format!(
                            "| {} | `{}` | `{}` | `{}` |\n",
                            h.label, h.address, h.username, h.agent_access
                        ));
                    }
                    rows
                };
                let hid = self.resolve_active_drawer_harness_id();
                let tid = match self.agent_drawer.active_thread_id.clone() {
                    Some(t)
                        if self
                            .agent_drawer
                            .threads
                            .iter()
                            .any(|x| x.id == t && x.harness_id == hid) =>
                    {
                        t
                    }
                    _ => {
                        let new_id = Uuid::new_v4().to_string();
                        self.agent_drawer
                            .threads
                            .push(AgentChatThread::new(new_id.clone(), hid.clone()));
                        self.agent_drawer.active_thread_id = Some(new_id.clone());
                        new_id
                    }
                };
                if let Some(thread) = self.agent_drawer.threads.iter_mut().find(|t| t.id == tid) {
                    let hhmm = chrono::Local::now().format("%H:%M").to_string();
                    thread.messages.push(AgentChatMessage {
                        id: Uuid::new_v4().to_string(),
                        role: AgentChatRole::Assistant,
                        harness_id: hid,
                        model: None,
                        text: summary_md,
                        thinking: String::new(),
                        tools: Vec::new(),
                        attachments: Vec::new(),
                        created_at: hhmm,
                        started_at_ms: 0,
                        worked_seconds: None,
                        streaming: false,
                    });
                }
                self.persist_agent_thread(&tid);
                self.agent_drawer.chat_scroll_handle.scroll_to_bottom();
                cx.notify();
            }
        }
    }

    pub fn open_mcp_servers_panel(&mut self, cx: &mut Context<Self>) {
        self.agent_drawer.open_popover = None;
        self.agent_drawer.mcp_panel_open = true;
        self.agent_drawer.mcp_loading = true;
        let hid = self.resolve_active_drawer_harness_id();
        let bin_path = self
            .available_agent_harnesses()
            .into_iter()
            .find(|(id, _, _)| id == &hid)
            .map(|(_, _, b)| PathBuf::from(b));
        let cwd = self.active_local_cwd().map(PathBuf::from);
        let rt = self.rt.clone();
        let (snap_tx, mut snap_rx) = tokio::sync::mpsc::unbounded_channel::<
            Vec<termivex_core::agent::commands::mcp::McpServerInfo>,
        >();
        cx.notify();

        rt.spawn_blocking(move || {
            discover_mcp_servers_streaming(
                &hid,
                bin_path.as_deref(),
                cwd.as_deref(),
                Duration::from_secs(12),
                |servers| {
                    let _ = snap_tx.send(servers);
                },
            );
        });

        cx.spawn(async move |this, cx| {
            while let Some(servers) = snap_rx.recv().await {
                let res = this.update(cx, |this, cx| {
                    this.agent_drawer.mcp_servers = servers;
                    cx.notify();
                });
                if res.is_err() {
                    break;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.agent_drawer.mcp_loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_mcp_server_entry(
        &mut self,
        server_name: String,
        new_enabled: bool,
        cx: &mut Context<Self>,
    ) {
        // Optimistic immediate UI update for crisp switch feedback
        if let Some(srv) = self
            .agent_drawer
            .mcp_servers
            .iter_mut()
            .find(|s| s.name == server_name)
        {
            srv.enabled = new_enabled;
            srv.status = if new_enabled {
                McpServerStatus::Pending
            } else {
                McpServerStatus::Disabled
            };
        }
        cx.notify();

        let hid = self.resolve_active_drawer_harness_id();
        let bin_path = self
            .available_agent_harnesses()
            .into_iter()
            .find(|(id, _, _)| id == &hid)
            .map(|(_, _, b)| PathBuf::from(b));
        let cwd = self.active_local_cwd().map(PathBuf::from);
        let rt = self.rt.clone();

        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn_blocking(move || {
                    toggle_mcp_server(
                        &hid,
                        bin_path.as_deref(),
                        cwd.as_deref(),
                        &server_name,
                        new_enabled,
                        DEFAULT_PROBE_TIMEOUT,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(Some(servers)) = res {
                    this.agent_drawer.mcp_servers = servers;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn cancel_active_agent_chat_turn(&mut self, cx: &mut Context<Self>) {
        if let Some(tx) = self.agent_drawer.active_cancel_tx.take() {
            let _ = tx.send(());
        }
        self.agent_drawer.pending_permissions.clear();
        self.agent_drawer.active_permission_tx = None;
        let now_ms = chrono::Utc::now().timestamp_millis();
        let mut modified_ids: Vec<String> = Vec::new();
        for thread in &mut self.agent_drawer.threads {
            if thread.streaming {
                thread.streaming = false;
                modified_ids.push(thread.id.clone());
                if let Some(last) = thread.messages.last_mut() {
                    last.streaming = false;
                    if last.worked_seconds.is_none() && last.started_at_ms > 0 {
                        last.worked_seconds =
                            Some(((now_ms - last.started_at_ms).max(0) / 1000) as u64);
                    }
                    for tc in &mut last.tools {
                        tc.running = false;
                    }
                }
            }
        }
        for tid in modified_ids {
            self.persist_agent_thread(&tid);
        }
        cx.notify();
    }

    /// Send the user's choice for a pending harness approval prompt back to the running turn.
    pub fn answer_agent_permission(
        &mut self,
        request_id: String,
        choice_id: String,
        cx: &mut Context<Self>,
    ) {
        self.agent_drawer
            .pending_permissions
            .retain(|(_, p)| p.request_id != request_id);
        if let Some(tx) = &self.agent_drawer.active_permission_tx {
            let _ = tx.send(PermissionDecision {
                request_id,
                choice_id,
            });
        }
        cx.notify();
    }

    fn active_local_cwd(&self) -> Option<String> {
        if let Some(tid) = &self.active_tab_id
            && let Some(tab) = self.tabs.iter().find(|t| &t.id == tid)
            && let Some(pane) = tab.focused_pane()
            && matches!(pane.kind, crate::app_models::TabKind::Local { .. })
            && let Some(cwd) = &pane.cwd
            && std::path::Path::new(cwd).is_dir()
        {
            return Some(cwd.clone());
        }
        std::env::current_dir()
            .ok()
            .map(|p| p.to_string_lossy().to_string())
    }

    fn ensure_drawer_broker_token(&mut self) -> (String, String) {
        if let (Some(sid), Some(tok)) = (
            self.agent_drawer.broker_session_id.clone(),
            self.agent_drawer.broker_token.clone(),
        ) && self.core.broker.list_sessions().iter().any(|s| s.id == sid)
        {
            return (sid, tok);
        }
        let (sid, tok) = self.core.broker.create_session("Agent Chat");
        self.agent_drawer.broker_session_id = Some(sid.clone());
        self.agent_drawer.broker_token = Some(tok.clone());
        (sid, tok)
    }

    pub fn send_agent_chat_prompt(&mut self, prompt: String, cx: &mut Context<Self>) {
        self.agent_drawer.open_popover = None;
        let available = self.available_agent_harnesses();
        let active_id = self.resolve_active_drawer_harness_id();
        let Some((hid, _hname, bin_path)) =
            available.into_iter().find(|(id, _, _)| id == &active_id)
        else {
            self.banner_error = Some("No installed AI agent harness found.".into());
            cx.notify();
            return;
        };

        if let Some(tx) = self.agent_drawer.active_cancel_tx.take() {
            let _ = tx.send(());
        }

        let (_sid, broker_token) = self.ensure_drawer_broker_token();
        let (_, system_context) = self.active_agent_context_summary();
        let cwd = self.active_local_cwd().map(PathBuf::from);
        let attachments = std::mem::take(&mut self.agent_drawer.attachments);
        let attachment_names: Vec<String> = attachments
            .iter()
            .map(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_string()
            })
            .collect();

        let effort = self.agent_drawer.effort;
        let selected_model = self
            .agent_drawer
            .selected_models
            .get(&hid)
            .cloned()
            .filter(|m| !m.trim().is_empty())
            .map(|m| {
                if hid == "antigravity-cli"
                    && let Some(cat) = self.agent_drawer.model_catalogs.get(&hid)
                {
                    termivex_core::agent::chat::resolve_antigravity_model_id(&m, effort, cat)
                } else {
                    m
                }
            });
        let permission_mode = self.agent_drawer.permission_mode;

        // Ensure an active thread matching this harness exists
        let thread_id = match self.agent_drawer.active_thread_id.clone() {
            Some(tid)
                if self
                    .agent_drawer
                    .threads
                    .iter()
                    .any(|t| t.id == tid && t.harness_id == hid) =>
            {
                tid
            }
            _ => {
                let tid = Uuid::new_v4().to_string();
                self.agent_drawer
                    .threads
                    .push(AgentChatThread::new(tid.clone(), hid.clone()));
                self.agent_drawer.active_thread_id = Some(tid.clone());
                tid
            }
        };

        let thread = self
            .agent_drawer
            .threads
            .iter_mut()
            .find(|t| t.id == thread_id)
            .expect("thread just ensured");

        if thread.messages.is_empty() {
            let short_title: String = prompt.chars().take(42).collect();
            thread.title = if prompt.chars().count() > 42 {
                format!("{short_title}…")
            } else {
                short_title
            };
        }

        let resume_session_id = thread.resume_session_id.clone();
        let model_snapshot = selected_model.clone().or_else(|| thread.model.clone());

        let now_hhmm = chrono::Local::now().format("%H:%M").to_string();
        let now_ms = chrono::Utc::now().timestamp_millis();
        thread.messages.push(AgentChatMessage {
            id: Uuid::new_v4().to_string(),
            role: AgentChatRole::User,
            harness_id: hid.clone(),
            model: None,
            text: prompt.clone(),
            thinking: String::new(),
            tools: Vec::new(),
            attachments: attachment_names,
            created_at: now_hhmm.clone(),
            started_at_ms: 0,
            worked_seconds: None,
            streaming: false,
        });

        let assistant_msg_id = Uuid::new_v4().to_string();
        thread.messages.push(AgentChatMessage {
            id: assistant_msg_id.clone(),
            role: AgentChatRole::Assistant,
            harness_id: hid.clone(),
            model: model_snapshot,
            text: String::new(),
            thinking: String::new(),
            tools: Vec::new(),
            attachments: Vec::new(),
            created_at: now_hhmm,
            started_at_ms: now_ms,
            worked_seconds: None,
            streaming: true,
        });
        thread.streaming = true;
        self.persist_agent_thread(&thread_id);
        self.agent_drawer.chat_scroll_handle.scroll_to_bottom();

        let mut extra_env = vec![(ENV_AGENT_TOKEN.to_string(), broker_token)];
        if let Some(ep) = &self.broker_endpoint {
            extra_env.push((
                ENV_BROKER_ADDR.to_string(),
                ep.to_string_lossy().to_string(),
            ));
        }

        let req = AgentChatTurnRequest {
            harness_id: hid.clone(),
            binary_path: PathBuf::from(bin_path),
            prompt,
            resume_session_id,
            model: selected_model,
            effort,
            permission_mode,
            attachments,
            cwd,
            extra_env,
            system_context: Some(system_context),
            live_context: self.build_live_workspace_context(cx),
        };

        let _guard = self.rt.enter();
        let running = spawn_chat_turn(req);
        let (mut ev_rx, cancel_tx, permission_tx) = running.into_parts();
        self.agent_drawer.active_cancel_tx = cancel_tx;
        self.agent_drawer.active_permission_tx = Some(permission_tx);
        self.agent_drawer.pending_permissions.clear();
        self.refresh_agent_broker_state(cx);

        // Live 1-second clock ticker for Orca-style "Working for Ns" elapsed indicator
        let tid_tick = thread_id.clone();
        let mid_tick = assistant_msg_id.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        let still_streaming = this
                            .agent_drawer
                            .threads
                            .iter()
                            .find(|t| t.id == tid_tick)
                            .is_some_and(|t| {
                                t.streaming
                                    && t.messages.iter().any(|m| m.id == mid_tick && m.streaming)
                            });
                        if still_streaming {
                            cx.notify();
                        }
                        still_streaming
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();

        let tid_async = thread_id.clone();
        let mid_async = assistant_msg_id.clone();
        cx.spawn(async move |this, cx| {
            while let Some(ev) = ev_rx.recv().await {
                let res = this.update(cx, |this, cx| {
                    this.apply_agent_chat_event(&tid_async, &mid_async, ev);
                    cx.notify();
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn apply_agent_chat_event(
        &mut self,
        thread_id: &str,
        assistant_msg_id: &str,
        event: AgentChatEvent,
    ) {
        let Some(thread) = self
            .agent_drawer
            .threads
            .iter_mut()
            .find(|t| t.id == thread_id)
        else {
            return;
        };

        let mut should_scroll = false;
        let mut should_persist = false;

        match event {
            AgentChatEvent::SessionId(sid) => {
                thread.resume_session_id = Some(sid);
                should_persist = true;
            }
            AgentChatEvent::Model(m) => {
                thread.model = Some(m.clone());
                if let Some(am) = thread
                    .messages
                    .iter_mut()
                    .rev()
                    .find(|m| m.id == assistant_msg_id)
                {
                    am.model = Some(m);
                }
            }
            AgentChatEvent::Usage {
                input_tokens,
                output_tokens,
                context_window,
            } => {
                thread.input_tokens = input_tokens;
                thread.output_tokens = output_tokens;
                if context_window > 0 {
                    thread.context_window = context_window;
                }
            }
            AgentChatEvent::CommandsUpdate(live_cmds) => {
                let hid = thread.harness_id.clone();
                let profile = self.harness_command_profile(&hid);
                let fp = self
                    .agent_drawer
                    .command_catalogs
                    .get(&hid)
                    .map(|c| c.fingerprint.clone())
                    .unwrap_or_default();
                let merged = merge_catalog(&hid, &profile, live_cmds, Vec::new(), fp);
                self.agent_drawer.command_catalogs.insert(hid, merged);
            }
            AgentChatEvent::TextDelta(delta) => {
                should_scroll = true;
                if let Some(am) = thread
                    .messages
                    .iter_mut()
                    .rev()
                    .find(|m| m.id == assistant_msg_id)
                {
                    am.text.push_str(&delta);
                }
            }
            AgentChatEvent::ReplaceText(full) => {
                should_scroll = true;
                if let Some(am) = thread
                    .messages
                    .iter_mut()
                    .rev()
                    .find(|m| m.id == assistant_msg_id)
                {
                    am.text = full;
                }
            }
            AgentChatEvent::ThinkingDelta(th) => {
                should_scroll = true;
                if let Some(am) = thread
                    .messages
                    .iter_mut()
                    .rev()
                    .find(|m| m.id == assistant_msg_id)
                {
                    am.thinking.push_str(&th);
                }
            }
            AgentChatEvent::ToolStart { id, name, summary } => {
                should_scroll = true;
                if let Some(am) = thread
                    .messages
                    .iter_mut()
                    .rev()
                    .find(|m| m.id == assistant_msg_id)
                {
                    if let Some(existing) = am.tools.iter_mut().find(|t| t.id == id) {
                        if !summary.is_empty() {
                            existing.summary = summary;
                        }
                        existing.running = true;
                    } else {
                        am.tools.push(AgentChatToolCall {
                            id,
                            name,
                            summary,
                            output_preview: String::new(),
                            running: true,
                            is_error: false,
                        });
                    }
                }
            }
            AgentChatEvent::ToolEnd {
                id,
                name,
                output_preview,
                is_error,
            } => {
                should_scroll = true;
                if let Some(am) = thread
                    .messages
                    .iter_mut()
                    .rev()
                    .find(|m| m.id == assistant_msg_id)
                {
                    if let Some(existing) = am.tools.iter_mut().find(|t| t.id == id) {
                        existing.running = false;
                        existing.is_error = is_error;
                        if !output_preview.is_empty() {
                            existing.output_preview = output_preview;
                        }
                    } else {
                        am.tools.push(AgentChatToolCall {
                            id,
                            name: if name.is_empty() { "Tool".into() } else { name },
                            summary: String::new(),
                            output_preview,
                            running: false,
                            is_error,
                        });
                    }
                }
            }
            AgentChatEvent::PermissionRequest(prompt) => {
                should_scroll = true;
                self.agent_drawer
                    .pending_permissions
                    .push((thread_id.to_string(), prompt));
            }
            AgentChatEvent::PermissionResolved { request_id } => {
                self.agent_drawer
                    .pending_permissions
                    .retain(|(_, p)| p.request_id != request_id);
            }
            AgentChatEvent::Error(err_text) => {
                should_scroll = true;
                should_persist = true;
                let hid = thread.harness_id.clone();
                thread.messages.push(AgentChatMessage {
                    id: Uuid::new_v4().to_string(),
                    role: AgentChatRole::Error,
                    harness_id: hid,
                    model: None,
                    text: err_text,
                    thinking: String::new(),
                    tools: Vec::new(),
                    attachments: Vec::new(),
                    created_at: chrono::Local::now().format("%H:%M").to_string(),
                    started_at_ms: 0,
                    worked_seconds: None,
                    streaming: false,
                });
            }
            AgentChatEvent::Done { .. } => {
                should_scroll = true;
                should_persist = true;
                thread.streaming = false;
                self.agent_drawer.active_cancel_tx = None;
                self.agent_drawer.active_permission_tx = None;
                self.agent_drawer
                    .pending_permissions
                    .retain(|(tid, _)| tid != thread_id);
                let has_err = thread
                    .messages
                    .last()
                    .is_some_and(|m| m.role == AgentChatRole::Error);
                let now_ms = chrono::Utc::now().timestamp_millis();
                let mut remove_blank = false;
                if let Some(am) = thread
                    .messages
                    .iter_mut()
                    .rev()
                    .find(|m| m.id == assistant_msg_id)
                {
                    am.streaming = false;
                    am.created_at = chrono::Local::now().format("%H:%M").to_string();
                    if am.worked_seconds.is_none() && am.started_at_ms > 0 {
                        am.worked_seconds =
                            Some(((now_ms - am.started_at_ms).max(0) / 1000) as u64);
                    }
                    for t in &mut am.tools {
                        t.running = false;
                    }
                    if am.text.trim().is_empty() && am.tools.is_empty() {
                        if has_err {
                            remove_blank = true;
                        } else {
                            am.text = "(No text output returned.)".into();
                        }
                    }
                }
                if remove_blank {
                    thread.messages.retain(|m| m.id != assistant_msg_id);
                }
            }
        }

        if should_persist {
            self.persist_agent_thread(thread_id);
        }
        if should_scroll {
            self.agent_drawer.chat_scroll_handle.scroll_to_bottom();
        }
    }

    /// Resolve `(id, display_name, binary_path)` for all installed harnesses + custom CLI agents.
    pub fn available_agent_harnesses(&self) -> Vec<(String, String, String)> {
        let mut out: Vec<(String, String, String)> = Vec::new();
        for h in &self.agent_hub_report.harnesses {
            if let Some(bin) = &h.binary_path {
                out.push((
                    h.spec.id.clone(),
                    h.spec.name.clone(),
                    bin.display().to_string(),
                ));
            }
        }
        for c in &self.custom_agents {
            out.push((
                format!("custom:{}", c.id),
                c.name.clone(),
                c.binary_path.clone(),
            ));
        }
        out
    }

    /// Build a compact, redacted live snapshot of what the user is currently viewing inside
    /// Termivex (active terminal tab & visible screen, open tabs, active Vault page, server
    /// metrics) so every agent turn has up-to-date awareness without needing OS screenshots.
    pub fn build_live_workspace_context(&self, cx: &App) -> Option<String> {
        use std::fmt::Write as _;

        let mut out = String::new();
        let tab_list: Vec<String> = self
            .tabs
            .iter()
            .map(|t| {
                let is_active = self.active_tab_id.as_deref() == Some(t.id.as_str());
                if is_active {
                    format!("{} [active]", t.title)
                } else {
                    t.title.clone()
                }
            })
            .collect();

        if let Some(tab_id) = &self.active_tab_id
            && let Some(tab) = self.tabs.iter().find(|t| &t.id == tab_id)
        {
            let _ = writeln!(out, "Current view: Terminal tab \"{}\"", tab.title);
            if let Some(pane) = tab.focused_pane() {
                let (kind, vault_host_id) = match &pane.kind {
                    TabKind::Ssh { host_id } => ("SSH", Some(host_id.as_str())),
                    TabKind::SshConfig { .. } => ("SSH (~/.ssh/config)", None),
                    TabKind::ContainerExec { .. } => ("Container shell", None),
                    TabKind::Replay { .. } => ("Recording replay", None),
                    TabKind::Local { .. } => ("Local shell", None),
                };
                let _ = writeln!(
                    out,
                    "Focused pane ({kind}): {} ({})",
                    pane.title, pane.subtitle
                );
                if let Some(cwd) = pane.cwd.as_deref().filter(|s| !s.is_empty()) {
                    let _ = writeln!(out, "Working directory: {cwd}");
                }
                if tab.panes.len() > 1 {
                    let _ = writeln!(out, "Split panes in tab: {}", tab.panes.len());
                }
                let mut open_panels = Vec::new();
                if tab.files_open {
                    open_panels.push("Files");
                }
                if tab.docker_open {
                    open_panels.push("Docker");
                }
                if !open_panels.is_empty() {
                    let _ = writeln!(out, "Open side panels: {}", open_panels.join(", "));
                }
                if let Some(snap) = &pane.server_status.snapshot {
                    let cpu = snap
                        .cpu_pct
                        .map(|c| format!("{c:.0}%"))
                        .unwrap_or_else(|| "n/a".into());
                    let _ = writeln!(
                        out,
                        "Live server metrics: CPU {cpu}, RAM {:.0}%, Disk {:.0}%, Load {:.2}/{:.2}/{:.2}",
                        snap.mem_pct, snap.disk_pct, snap.load_1m, snap.load_5m, snap.load_15m
                    );
                }

                // Respect Zero-Trust host policy and the user's Screen toggle.
                let host_locked = vault_host_id.is_some_and(|hid| {
                    self.hosts
                        .iter()
                        .find(|h| h.id == hid)
                        .is_some_and(|h| h.agent_access.eq_ignore_ascii_case("none"))
                });
                if host_locked {
                    let _ = writeln!(
                        out,
                        "Terminal screen: (hidden by Zero-Trust policy — host agent access is set to None)"
                    );
                } else if !self.agent_drawer.share_screen_context {
                    let _ = writeln!(out, "Terminal screen: (sharing paused by user)");
                } else if let Some(raw_screen) = pane.terminal.read(cx).visible_text() {
                    let lines: Vec<&str> = raw_screen
                        .lines()
                        .map(str::trim_end)
                        .filter(|l| !l.is_empty())
                        .collect();
                    if !lines.is_empty() {
                        let start = lines.len().saturating_sub(60);
                        let tail = lines[start..].join("\n");
                        let (redacted, _) = termivex_core::agent::redaction::redact_secrets(&tail);
                        let clipped = if redacted.len() > 6000 {
                            let mut idx = redacted.len() - 6000;
                            while !redacted.is_char_boundary(idx) {
                                idx += 1;
                            }
                            format!("…\n{}", &redacted[idx..])
                        } else {
                            redacted
                        };
                        let _ = writeln!(out, "Visible terminal screen:\n```\n{clipped}\n```");
                    }
                }
            }
        } else {
            let section_name = match self.active_section {
                NavSection::Hosts => "Hosts",
                NavSection::Projects => "Projects",
                NavSection::Sftp => "SFTP",
                NavSection::Keychain => "Keychain",
                NavSection::PortForward => "Tunnels",
                NavSection::Snippets => "Snippets",
                NavSection::Recordings => "Recordings",
                NavSection::Agents => "Agents Hub",
            };
            let _ = writeln!(out, "Current view: Vault -> {section_name}");
        }

        if !tab_list.is_empty() {
            let _ = writeln!(out, "Open terminal tabs: {}", tab_list.join(", "));
        }
        let trimmed = out.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }

    /// Short human-readable context label + system prompt preamble for the active SSH/Vault tab.
    pub fn active_agent_context_summary(&self) -> (String, String) {
        if let Some(tab_id) = &self.active_tab_id
            && let Some(tab) = self.tabs.iter().find(|t| &t.id == tab_id)
            && let Some(pane) = tab.focused_pane()
        {
            let label = format!("{} ({})", pane.title, pane.subtitle);
            let cwd_note = pane
                .cwd
                .as_deref()
                .map(|c| format!(" · cwd: {c}"))
                .unwrap_or_default();
            let system = format!(
                "You are running inside Termivex's AI Agent workspace.\n\
                 Active terminal context: {label}{cwd_note}.\n\
                 Termivex's local Agent Broker is active (`TERMIVEX_AGENT_TOKEN` & `TERMIVEX_BROKER_ADDR` are set in your environment).\n\
                 Use the `tvx` CLI to interact safely with allowed SSH hosts (never ask the user for SSH passwords or keys):\n\
                 - `tvx hosts` — list Vault hosts granted agent access\n\
                 - `tvx status <host>` — check CPU/RAM/disk/load metrics\n\
                 - `tvx run <host> <cmd>` — execute a remote command (Termivex Risk Guard & approval apply)\n\
                 - `tvx read <host> <path>` — read a remote file\n\
                 - `tvx docker <host>` — list Docker/Podman containers\n\
                 - `tvx propose-edit <host> <path> --content <text>` — propose a diff-reviewed file edit\n\
                 Direct `ssh`/`scp`/`sftp` to Vault hosts is blocked; always go through `tvx`. Each host's access level is enforced (read-only hosts refuse writes).\n\
                 Keep answers concise, practical, and clearly formatted."
            );
            return (label, system);
        }

        let allowed_count = self
            .hosts
            .iter()
            .filter(|h| !h.agent_access.eq_ignore_ascii_case("none"))
            .count();
        let hosts_word = if allowed_count == 1 { "host" } else { "hosts" };
        let label = format!("Vault · {allowed_count} {hosts_word}");
        let system = format!(
            "You are running inside Termivex's AI Agent workspace.\n\
             {allowed_count} Vault host(s) currently have agent access enabled.\n\
             Termivex's local Agent Broker is active (`TERMIVEX_AGENT_TOKEN` & `TERMIVEX_BROKER_ADDR` are set in your environment).\n\
             Use the `tvx` CLI (`tvx hosts`, `tvx status <host>`, `tvx run <host> <cmd>`, `tvx read <host> <path>`, `tvx docker <host>`, `tvx propose-edit <host> <path>`) to inspect and manage allowed hosts.\n\
             Direct `ssh`/`scp`/`sftp` to Vault hosts is blocked; always go through `tvx`. Each host's access level is enforced (read-only hosts refuse writes).\n\
             Keep answers concise and clear."
        );
        (label, system)
    }

    fn active_thread(&self, resolved_harness_id: &str) -> Option<&AgentChatThread> {
        if let Some(tid) = &self.agent_drawer.active_thread_id
            && let Some(t) = self.agent_drawer.threads.iter().find(|t| &t.id == tid)
        {
            return Some(t);
        }
        self.agent_drawer
            .threads
            .iter()
            .rev()
            .find(|t| t.harness_id == resolved_harness_id)
    }

    /// Docked Right-Side Agent Sidebar with draggable left-edge resize handle.
    pub fn render_agent_drawer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let width = self
            .agent_drawer
            .drawer_width
            .clamp(MIN_AGENT_DRAWER_WIDTH, MAX_AGENT_DRAWER_WIDTH);
        let resizing = self.agent_drawer.resizing_drawer;
        let radii = gpui_kit::component::window_corner_radii(window, cx);

        div()
            .relative()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .bg(theme::c(CHROME))
            .rounded_br(radii.bottom_right)
            .border_l_1()
            .border_color(if resizing {
                theme::hsla(ACCENT)
            } else {
                theme::hsla(LINE)
            })
            .overflow_hidden()
            // Draggable left-edge resize handle (dynamic sidebar width!)
            .child(
                div()
                    .id("agent-drawer-resize-handle")
                    .w(px(6.))
                    .h_full()
                    .flex_shrink_0()
                    .cursor_col_resize()
                    .bg(if resizing {
                        theme::hsla(ACCENT).opacity(0.35)
                    } else {
                        theme::hsla(CHROME)
                    })
                    .hover(|h| h.bg(theme::hsla(ACCENT).opacity(0.3)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.agent_drawer.resizing_drawer = true;
                            cx.notify();
                        }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(self.render_agent_chat_pane(false, window, cx)),
            )
    }

    /// Full-Screen **Agents Mode** (Orca-style left threads sidebar + centered spacious Chat canvas).
    pub fn render_agents_fullscreen_view(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let default_hid = self.resolve_default_harness_id();
        let default_name = self.harness_display_name(&default_hid);
        let active_tid = self.agent_drawer.active_thread_id.clone();
        let radii = gpui_kit::component::window_corner_radii(window, cx);

        let left_rail = div()
            .w(px(268.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(theme::c(CHROME))
            .rounded_bl(radii.bottom_left)
            .border_r_1()
            .border_color(theme::c(LINE))
            .overflow_hidden()
            // Top bar
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3p5()
                    .py_3()
                    .border_b_1()
                    .border_color(theme::c(LINE))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(theme::icon(IconName::Bot, 16.0, ACCENT_SOFT))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(FG))
                                    .child("Agents Mode"),
                            ),
                    )
                    .child(
                        Button::new("fs-new-thread")
                            .primary()
                            .hd_compact()
                            .icon(Icon::new(IconName::Plus))
                            .label("New")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_new_agent_thread(cx);
                            })),
                    ),
            )
            // Thread list
            .child(
                div()
                    .id("fs-threads-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2p5()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .when(self.agent_drawer.threads.is_empty(), |d| {
                        d.child(
                            div()
                                .px_2()
                                .py_4()
                                .text_xs()
                                .text_color(theme::c(MUTED))
                                .whitespace_normal()
                                .child("Start a conversation on the right — threads across all harnesses appear here."),
                        )
                    })
                    .children(self.agent_drawer.threads.iter().rev().map(|t| {
                        let is_active = active_tid.as_deref() == Some(&t.id);
                        let tid_sel = t.id.clone();
                        let tid_del = t.id.clone();
                        let msg_count = t.messages.len();
                        div()
                            .id(SharedString::from(format!("fs-thr-{}", t.id)))
                            .w_full()
                            .px_2p5()
                            .py_2()
                            .rounded_lg()
                            .border_1()
                            .border_color(if is_active {
                                theme::hsla(ACCENT).opacity(0.55)
                            } else {
                                theme::hsla(CHROME)
                            })
                            .bg(if is_active {
                                theme::hsla(SURFACE)
                            } else {
                                theme::hsla(CHROME)
                            })
                            .cursor_pointer()
                            .hover(|d| d.bg(theme::c(SURFACE)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_agent_thread(tid_sel.clone(), cx);
                            }))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(theme::harness_logo(&t.harness_id, 16.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::c(FG))
                                            .truncate()
                                            .child(t.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .truncate()
                                            .child(if t.streaming {
                                                "Working…".to_string()
                                            } else {
                                                format!("{msg_count} msg(s)")
                                            }),
                                    ),
                            )
                            .child(
                                Button::new(SharedString::from(format!("fs-thr-del-{}", t.id)))
                                    .ghost()
                                    .hd_icon()
                                    .icon(Icon::new(IconName::X))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_agent_thread(tid_del.clone(), cx);
                                        cx.stop_propagation();
                                    })),
                            )
                    })),
            )
            // Bottom footer: Default harness info + Dock to sidebar
            .child(
                div()
                    .p_3()
                    .border_t_1()
                    .border_color(theme::c(LINE))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(theme::harness_logo(&default_hid, 14.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .truncate()
                                    .child(format!("Default: {default_name}")),
                            ),
                    )
                    .child(
                        Button::new("fs-back-workspace")
                            .hd_outline()
                            .hd_compact()
                            .w_full()
                            .icon(Icon::new(IconName::Columns2))
                            .label("Dock as Right Sidebar")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.agent_drawer.full_screen = false;
                                this.agent_drawer.open = true;
                                this.schedule_chat_scroll_to_bottom(cx);
                                cx.notify();
                            })),
                    ),
            );

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_row()
            .bg(theme::c(CANVAS))
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .overflow_hidden()
            .child(left_rail)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(self.render_agent_chat_pane(true, window, cx)),
            )
    }

    fn render_agent_chat_pane(
        &self,
        is_fullscreen: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let available = self.available_agent_harnesses();
        let resolved_id = self.resolve_active_drawer_harness_id();
        let active_meta = available
            .iter()
            .find(|(id, _, _)| id == &resolved_id)
            .cloned()
            .or_else(|| available.first().cloned());

        let (resolved_id, resolved_name, _resolved_bin) =
            active_meta.clone().unwrap_or_else(|| {
                (
                    resolved_id.clone(),
                    "No Agent Installed".into(),
                    String::new(),
                )
            });

        let thread = self.active_thread(&resolved_id);
        let is_streaming = thread.is_some_and(|t| t.streaming);
        let input_tokens = thread.map(|t| t.input_tokens).unwrap_or(0);
        let output_tokens = thread.map(|t| t.output_tokens).unwrap_or(0);
        let context_window = thread.map(|t| t.context_window).unwrap_or(0);
        let messages: Vec<AgentChatMessage> =
            thread.map(|t| t.messages.clone()).unwrap_or_default();

        let (context_label, _) = self.active_agent_context_summary();
        let open_popover = self.agent_drawer.open_popover;

        // Compact single-line Header with sleek Harness Dropdown trigger
        let header =
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(theme::c(LINE))
                .bg(theme::c(CHROME))
                // Compact Harness Dropdown Trigger (fits content cleanly, no oversized box or `<synthetic>` subtitle)
                .child(
                    div()
                        .id("drawer-harness-dropdown-trigger")
                        .h(px(28.))
                        .px_2()
                        .rounded_md()
                        .bg(if open_popover == Some(AgentDrawerPopover::Harness) {
                            theme::c(RAISED)
                        } else {
                            theme::c(CHROME)
                        })
                        .cursor_pointer()
                        .hover(|d| d.bg(theme::c(RAISED)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.agent_drawer.open_popover = if this.agent_drawer.open_popover
                                == Some(AgentDrawerPopover::Harness)
                            {
                                None
                            } else {
                                Some(AgentDrawerPopover::Harness)
                            };
                            cx.notify();
                        }))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(theme::harness_logo(&resolved_id, 15.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::c(FG))
                                .child(resolved_name.clone()),
                        )
                        .child(div().w(px(6.)).h(px(6.)).flex_shrink_0().rounded_full().bg(
                            theme::c(if is_streaming {
                                WARN
                            } else if active_meta.is_some() {
                                OK
                            } else {
                                MUTED
                            }),
                        ))
                        .child(div().flex_shrink_0().child(theme::icon(
                            IconName::ChevronDown,
                            12.0,
                            MUTED,
                        ))),
                )
                // Right header controls: minimal New Chat button when docked (Chat UI is always default, no TUI toggle!)
                .when(!is_fullscreen, |d| {
                    d.child(
                        Button::new("drawer-new-chat")
                            .ghost()
                            .hd_icon()
                            .icon(Icon::new(IconName::Plus))
                            .tooltip("New conversation")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_new_agent_thread(cx);
                            })),
                    )
                });

        // Main Body: Native Orca-style Chat UI
        let body: AnyElement = self
            .render_agent_drawer_chat_body(
                is_fullscreen,
                &resolved_id,
                &resolved_name,
                active_meta.is_some(),
                is_streaming,
                &context_label,
                input_tokens,
                output_tokens,
                context_window,
                messages,
                cx,
            )
            .into_any_element();

        // Click-outside transparent backdrop + active floating popover (Harness / Permission / ModelEffort / Context)
        let selected_model_id = self
            .agent_drawer
            .selected_models
            .get(&resolved_id)
            .cloned()
            .unwrap_or_default();
        let catalog = self
            .agent_drawer
            .model_catalogs
            .get(&resolved_id)
            .cloned()
            .unwrap_or_else(|| vec![default_model_entry(&resolved_id)]);
        let ctx_pct = if context_window > 0 {
            ((input_tokens as f64 / context_window as f64) * 100.0).min(100.0) as u64
        } else {
            0
        };

        let popover_layer: Option<AnyElement> = open_popover.map(|pop| {
            let content_max_w = if is_fullscreen {
                840.0
            } else {
                (self.agent_drawer.drawer_width - 44.0).max(300.0)
            };
            let panel: AnyElement = match pop {
                AgentDrawerPopover::Harness => {
                    self.render_harness_dropdown_popover(&resolved_id, &available, cx)
                }
                AgentDrawerPopover::Permission
                | AgentDrawerPopover::ModelEffort
                | AgentDrawerPopover::ContextInfo => {
                    let inner = match pop {
                        AgentDrawerPopover::Permission => {
                            self.render_permission_popover(self.agent_drawer.permission_mode, cx)
                        }
                        AgentDrawerPopover::ModelEffort => self.render_model_effort_popover(
                            &resolved_id,
                            &selected_model_id,
                            &catalog,
                            self.agent_drawer.effort,
                            cx,
                        ),
                        AgentDrawerPopover::ContextInfo => self.render_context_info_popover(
                            &context_label,
                            input_tokens,
                            output_tokens,
                            context_window,
                            ctx_pct,
                            cx,
                        ),
                        AgentDrawerPopover::Harness => unreachable!(),
                    };
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .px_3p5()
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .max_w(px(content_max_w))
                                .mx_auto()
                                .h(px(1.))
                                .child(inner),
                        )
                        .into_any_element()
                }
            };
            div()
                .id("agent-popover-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.agent_drawer.open_popover = None;
                        cx.notify();
                    }),
                )
                .child(panel)
                .into_any_element()
        });

        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .child(body)
            .children(popover_layer)
    }

    fn render_harness_dropdown_popover(
        &self,
        resolved_id: &str,
        available: &[(String, String, String)],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let default_id = self.resolve_default_harness_id();
        div()
            .id("popover-harness-menu")
            .absolute()
            .top(px(42.))
            .left(px(12.))
            .w(px(300.))
            .rounded_xl()
            .bg(theme::c(SURFACE))
            .border_1()
            .border_color(theme::c(LINE_STRONG))
            .shadow_lg()
            .p_1p5()
            .flex()
            .flex_col()
            .gap_1()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                div()
                    .px_2p5()
                    .py_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::c(MUTED))
                    .child("Select Agent Harness"),
            )
            .when(available.is_empty(), |d| {
                d.child(
                    div()
                        .px_2p5()
                        .py_2()
                        .text_xs()
                        .text_color(theme::c(MUTED))
                        .child("No installed harnesses detected. Install one in Agents Hub."),
                )
            })
            .children(available.iter().map(|(hid, hname, _)| {
                let is_sel = hid == resolved_id;
                let is_def = hid == &default_id;
                let id_click = hid.clone();
                let ver = self
                    .agent_hub_report
                    .harnesses
                    .iter()
                    .find(|h| &h.spec.id == hid)
                    .and_then(|h| h.version.as_deref())
                    .map(|v| format!("v{v}"))
                    .unwrap_or_default();

                div()
                    .id(SharedString::from(format!("dd-h-{hid}")))
                    .w_full()
                    .px_2p5()
                    .py_2()
                    .rounded_lg()
                    .bg(if is_sel {
                        theme::c(RAISED)
                    } else {
                        theme::c(SURFACE)
                    })
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::c(RAISED)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_agent_drawer_harness(id_click.clone(), cx);
                    }))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2p5()
                    .child(theme::harness_logo(hid, 18.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::c(FG))
                                            .truncate()
                                            .child(hname.clone()),
                                    )
                                    .when(is_def, |d| {
                                        d.child(
                                            div()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(theme::hsla(ACCENT).opacity(0.18))
                                                .text_xs()
                                                .text_color(theme::c(ACCENT_SOFT))
                                                .child("Default"),
                                        )
                                    }),
                            )
                            .when(!ver.is_empty(), |d| {
                                d.child(
                                    div()
                                        .font_family(theme::mono_font())
                                        .text_xs()
                                        .text_color(theme::c(MUTED))
                                        .child(ver),
                                )
                            }),
                    )
                    .when(is_sel, |d| {
                        d.child(theme::icon(IconName::Check, 14.0, ACCENT_SOFT))
                    })
            }))
            .child(
                div()
                    .mt_1()
                    .pt_1p5()
                    .border_t_1()
                    .border_color(theme::c(LINE))
                    .child(
                        Button::new("dd-open-agents-settings")
                            .ghost()
                            .hd_compact()
                            .w_full()
                            .label("Manage Default & Harnesses in Agents Hub")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.agent_drawer.open_popover = None;
                                this.agent_drawer.full_screen = false;
                                this.active_tab_id = None;
                                this.active_section = crate::app_models::NavSection::Agents;
                                this.agents_sub_tab = crate::app_models::AgentsSubTab::Hub;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_agent_drawer_chat_body(
        &self,
        is_fullscreen: bool,
        harness_id: &str,
        harness_name: &str,
        has_binary: bool,
        is_streaming: bool,
        context_label: &str,
        input_tokens: u64,
        output_tokens: u64,
        context_window: u64,
        messages: Vec<AgentChatMessage>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let content_max_w = if is_fullscreen {
            840.0
        } else {
            (self.agent_drawer.drawer_width - 44.0).max(300.0)
        };

        // Each message is a direct child of `#agent-drawer-chat-scroll` so GPUI's
        // `ScrollHandle::scroll_to_top_of_item(idx)` & `bounds_for_item(idx)` map 1:1
        // to the Orca right-edge Message Rail ticks.
        let mut message_rows: Vec<AnyElement> = Vec::with_capacity(messages.len());
        for msg in &messages {
            message_rows.push(
                div()
                    .w_full()
                    .max_w(px(content_max_w))
                    .mx_auto()
                    .flex_shrink_0()
                    .child(self.render_chat_message_card(msg, cx))
                    .into_any_element(),
            );
        }

        let scroll_view = div()
            .id("agent-drawer-chat-scroll")
            .track_scroll(&self.agent_drawer.chat_scroll_handle)
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3p5()
            .px_4()
            .py_4()
            .when(messages.is_empty(), |d| {
                let quick_prompts = [
                    (
                        "List my allowed SSH hosts",
                        "Run `tvx hosts` and summarize which SSH servers I granted you access to.",
                    ),
                    (
                        "Check server CPU, RAM & disk health",
                        "Check CPU, RAM, disk, and load on my allowed hosts using `tvx hosts` and `tvx status`.",
                    ),
                    (
                        "Inspect running Docker containers",
                        "List running Docker/Podman containers on my active or allowed host using `tvx docker`.",
                    ),
                ];
                d.child(
                    div()
                        .w_full()
                        .max_w(px(content_max_w))
                        .mx_auto()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_3()
                        .py_8()
                        .px_3()
                        .child(theme::harness_logo_badge(harness_id, 48.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::c(FG))
                                        .child(format!("Chat with {harness_name}")),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_xs()
                                        .text_color(theme::c(MUTED))
                                        .child("Connected to your local CLI & Termivex Agent Broker (`tvx`). Pick model, effort, permission mode, or attach files below."),
                                ),
                        )
                        .when(has_binary, |box_d| {
                            box_d.child(
                                div()
                                    .w_full()
                                    .max_w(px(460.))
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .pt_2()
                                    .children(quick_prompts.into_iter().enumerate().map(
                                        |(idx, (label, prompt))| {
                                            let p_owned = prompt.to_string();
                                            div()
                                                .id(SharedString::from(format!("drawer-qp-{idx}")))
                                                .w_full()
                                                .min_w_0()
                                                .px_3()
                                                .py_2()
                                                .rounded_lg()
                                                .bg(theme::c(SURFACE))
                                                .border_1()
                                                .border_color(theme::c(LINE))
                                                .cursor_pointer()
                                                .hover(|h| {
                                                    h.bg(theme::c(RAISED))
                                                        .border_color(theme::c(LINE_STRONG))
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.send_agent_chat_prompt(
                                                        p_owned.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .whitespace_normal()
                                                        .text_xs()
                                                        .text_color(theme::c(SOFT))
                                                        .child(label),
                                                )
                                                .child(div().flex_shrink_0().child(theme::icon(
                                                    IconName::ArrowUp,
                                                    12.0,
                                                    MUTED,
                                                )))
                                        },
                                    )),
                            )
                        }),
                )
            })
            .children(message_rows);

        // Orca-style Jump-to-Latest floating glass button when scrolled up
        let max_scroll_y = self.agent_drawer.chat_scroll_handle.max_offset().y;
        let cur_scroll_y = self.agent_drawer.chat_scroll_handle.offset().y;
        let show_jump_to_latest = max_scroll_y > px(40.) && (cur_scroll_y + max_scroll_y) > px(64.);

        let timeline = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(scroll_view)
            .child(
                Scrollbar::vertical(&self.agent_drawer.chat_scroll_handle)
                    .mode(ScrollbarMode::Always),
            )
            .when(show_jump_to_latest, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(12.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .id("chat-jump-to-latest")
                                .w(px(32.))
                                .h(px(32.))
                                .rounded_full()
                                .bg(theme::c(SURFACE))
                                .border_1()
                                .border_color(theme::c(LINE_STRONG))
                                .shadow_md()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|h| h.bg(theme::c(RAISED)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.agent_drawer.chat_scroll_handle.scroll_to_bottom();
                                    cx.notify();
                                }))
                                .child(theme::icon(IconName::ArrowDown, 14.0, FG)),
                        ),
                )
            });

        // Compute display labels for composer controls
        let selected_model_id = self
            .agent_drawer
            .selected_models
            .get(harness_id)
            .cloned()
            .unwrap_or_default();
        let catalog = self
            .agent_drawer
            .model_catalogs
            .get(harness_id)
            .cloned()
            .unwrap_or_else(|| vec![default_model_entry(harness_id)]);
        let model_display = if selected_model_id.is_empty() {
            catalog
                .iter()
                .find(|m| !m.id.is_empty() && m.is_default)
                .map(|m| m.label.clone())
                .unwrap_or_else(|| "Default".to_string())
        } else {
            catalog
                .iter()
                .find(|m| m.id == selected_model_id)
                .map(|m| m.label.clone())
                .unwrap_or_else(|| selected_model_id.clone())
        };
        let effort = self.agent_drawer.effort;
        let supported_efforts =
            supported_efforts_for_selection(harness_id, &selected_model_id, &catalog);
        let effective_effort_label = if supported_efforts.is_empty() {
            None
        } else if supported_efforts.contains(&effort) {
            Some(effort.short_label())
        } else {
            supported_efforts
                .iter()
                .find(|&&l| l == AgentEffortLevel::High)
                .or_else(|| supported_efforts.first())
                .map(|l| l.short_label())
        };
        let perm = self.agent_drawer.permission_mode;
        let ctx_pct = if context_window > 0 {
            ((input_tokens as f64 / context_window as f64) * 100.0).min(100.0) as u64
        } else {
            0
        };

        let open_popover = self.agent_drawer.open_popover;
        let _ = output_tokens;

        // Orca-Style Rich Composer Card
        let composer_card = div()
            .w_full()
            .max_w(px(content_max_w))
            .mx_auto()
            .rounded_xl()
            .bg(theme::c(SURFACE))
            .border_1()
            .border_color(theme::c(LINE_STRONG))
            .shadow_md()
            .flex()
            .flex_col()
            // Attachment pills strip (when files attached)
            .when(!self.agent_drawer.attachments.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap_1p5()
                        .px_3()
                        .pt_2p5()
                        .children(self.agent_drawer.attachments.iter().enumerate().map(
                            |(idx, path)| {
                                let fname = path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("file")
                                    .to_string();
                                let is_img = path
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .map(str::to_ascii_lowercase)
                                    .is_some_and(|ext| {
                                        matches!(
                                            ext.as_str(),
                                            "png" | "jpg" | "jpeg" | "webp" | "gif"
                                        )
                                    });
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(theme::c(CHROME))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .text_xs()
                                    .text_color(theme::c(SOFT))
                                    .child(if is_img {
                                        img(path.clone())
                                            .w(px(28.))
                                            .h(px(28.))
                                            .rounded_sm()
                                            .flex_shrink_0()
                                            .into_any_element()
                                    } else {
                                        theme::icon(IconName::File, 12.0, ACCENT_SOFT)
                                            .into_any_element()
                                    })
                                    .child(fname)
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("att-rm-{idx}")))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if idx < this.agent_drawer.attachments.len() {
                                                    this.agent_drawer.attachments.remove(idx);
                                                    cx.notify();
                                                }
                                            }))
                                            .child(theme::icon(IconName::X, 11.0, MUTED)),
                                    )
                            },
                        )),
                )
            })
            // Textarea input
            .child(
                div().w_full().px_3().pt_2p5().pb_1().child(
                    Textarea::new(&self.agent_drawer.composer)
                        .appearance(false)
                        .w_full()
                        .h(px(if is_fullscreen { 76. } else { 60. })),
                ),
            )
            // Orca-Style Bottom Toolbar inside the Composer Card
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_1p5()
                    .px_2p5()
                    .pb_2p5()
                    .pt_1()
                    // Left group: `+` attach file + Shield Permission menu
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new("composer-attach-file")
                                    .ghost()
                                    .hd_icon()
                                    .icon(Icon::new(IconName::Plus))
                                    .tooltip("Attach any file")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.prompt_attach_agent_files(cx);
                                    })),
                            )
                            .child({
                                let (shield_icon, shield_color) = match perm {
                                    AgentPermissionMode::Ask => (IconName::Shield, MUTED),
                                    AgentPermissionMode::AcceptEdits => {
                                        (IconName::ShieldCheck, OK_SOFT)
                                    }
                                    AgentPermissionMode::FullAccess => {
                                        (IconName::ShieldAlert, WARN_SOFT)
                                    }
                                };
                                div()
                                    .id("composer-permission-btn")
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .h(px(28.))
                                    .px_2()
                                    .rounded_md()
                                    .bg(if open_popover == Some(AgentDrawerPopover::Permission) {
                                        theme::hsla(RAISED)
                                    } else if perm == AgentPermissionMode::FullAccess {
                                        theme::hsla(WARN).opacity(0.14)
                                    } else {
                                        theme::hsla(SURFACE)
                                    })
                                    .cursor_pointer()
                                    .hover(|d| d.bg(theme::c(RAISED)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.agent_drawer.open_popover =
                                            if this.agent_drawer.open_popover
                                                == Some(AgentDrawerPopover::Permission)
                                            {
                                                None
                                            } else {
                                                Some(AgentDrawerPopover::Permission)
                                            };
                                        cx.notify();
                                    }))
                                    .child(theme::icon(shield_icon, 14.0, shield_color))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(shield_color))
                                            .child(perm.short_label()),
                                    )
                            }),
                    )
                    // Right group: sleek borderless Model + Effort, generous spacing, Orca circular Context ring, and round Send/Stop button
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .id("composer-model-effort-btn")
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .h(px(28.))
                                    .px_2()
                                    .rounded_md()
                                    .bg(if open_popover == Some(AgentDrawerPopover::ModelEffort) {
                                        theme::c(RAISED)
                                    } else {
                                        theme::c(SURFACE)
                                    })
                                    .cursor_pointer()
                                    .hover(|d| d.bg(theme::c(RAISED)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let hid = this.resolve_active_drawer_harness_id();
                                        this.ensure_harness_models_loaded(&hid, cx);
                                        this.agent_drawer.open_popover =
                                            if this.agent_drawer.open_popover
                                                == Some(AgentDrawerPopover::ModelEffort)
                                            {
                                                None
                                            } else {
                                                Some(AgentDrawerPopover::ModelEffort)
                                            };
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .max_w(px(136.))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::c(FG))
                                            .truncate()
                                            .child(model_display),
                                    )
                                    .when_some(effective_effort_label, |d, label| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::c(MUTED))
                                                .child(label),
                                        )
                                    })
                                    .child(theme::icon(IconName::ChevronDown, 12.0, MUTED)),
                            )
                            // Orca-style Circular Progress Ring Context Indicator (no text percentage!)
                            .child(
                                div()
                                    .id("composer-context-btn")
                                    .w(px(28.))
                                    .h(px(28.))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(if open_popover == Some(AgentDrawerPopover::ContextInfo) {
                                        theme::c(RAISED)
                                    } else {
                                        theme::c(SURFACE)
                                    })
                                    .cursor_pointer()
                                    .hover(|d| d.bg(theme::c(RAISED)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.agent_drawer.open_popover =
                                            if this.agent_drawer.open_popover
                                                == Some(AgentDrawerPopover::ContextInfo)
                                            {
                                                None
                                            } else {
                                                Some(AgentDrawerPopover::ContextInfo)
                                            };
                                        cx.notify();
                                    }))
                                    .child(render_context_ring(
                                        ctx_pct,
                                        context_window > 0 && input_tokens > 0,
                                    )),
                            )
                            // Orca-style Round Circular Send / Stop Button (adapted to Termivex accent palette)
                            .child(if is_streaming {
                                div()
                                    .id("drawer-stop-turn")
                                    .w(px(30.))
                                    .h(px(30.))
                                    .rounded_full()
                                    .bg(theme::c(DANGER))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|d| d.bg(theme::c(DANGER_SOFT)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cancel_active_agent_chat_turn(cx);
                                    }))
                                    .child(theme::icon(IconName::Square, 11.0, FG))
                            } else {
                                div()
                                    .id("drawer-send-turn")
                                    .w(px(30.))
                                    .h(px(30.))
                                    .rounded_full()
                                    .bg(if has_binary {
                                        theme::c(ACCENT)
                                    } else {
                                        theme::c(RAISED)
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(has_binary, |d| {
                                        d.cursor_pointer()
                                            .hover(|h| h.bg(theme::c(ACCENT_SOFT)))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.submit_agent_drawer_composer(window, cx);
                                            }))
                                    })
                                    .child(theme::icon(
                                        IconName::ArrowUp,
                                        15.0,
                                        if has_binary { FG } else { MUTED },
                                    ))
                            }),
                    ),
            );

        // Clean Orca-style workspace context strip underneath composer (no noisy "tvx broker")
        let allowed_count = self
            .hosts
            .iter()
            .filter(|h| !h.agent_access.eq_ignore_ascii_case("none"))
            .count();
        let hosts_label = if allowed_count == 1 {
            "1 host".to_string()
        } else {
            format!("{allowed_count} hosts")
        };
        let active_pane = self
            .active_tab_id
            .as_ref()
            .and_then(|tid| self.tabs.iter().find(|t| &t.id == tid))
            .and_then(|tab| tab.focused_pane());
        let active_target_label: Option<String> = active_pane.map(|pane| pane.title.clone());
        let screen_locked = active_pane.is_some_and(|pane| {
            matches!(&pane.kind, TabKind::Ssh { host_id } if self.hosts.iter().find(|h| h.id == *host_id).is_some_and(|h| h.agent_access.eq_ignore_ascii_case("none")))
        });
        let screen_on = self.agent_drawer.share_screen_context;

        let footer_strip = div()
            .w_full()
            .max_w(px(content_max_w))
            .mx_auto()
            .px_2()
            .pt_2()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .child(
                div()
                    .id("composer-footer-vault")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .text_color(theme::c(MUTED))
                    .cursor_pointer()
                    .hover(|h| h.text_color(theme::c(SOFT)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.agent_drawer.full_screen = false;
                        this.active_tab_id = None;
                        this.active_section = crate::app_models::NavSection::Agents;
                        this.agents_sub_tab = crate::app_models::AgentsSubTab::Permissions;
                        cx.notify();
                    }))
                    .child(theme::icon(IconName::Server, 12.0, MUTED))
                    .child(active_target_label.unwrap_or_else(|| "Vault".to_string())),
            )
            .child(
                div()
                    .id("composer-footer-hosts")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .text_color(theme::c(MUTED))
                    .cursor_pointer()
                    .hover(|h| h.text_color(theme::c(SOFT)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.agent_drawer.full_screen = false;
                        this.active_tab_id = None;
                        this.active_section = crate::app_models::NavSection::Agents;
                        this.agents_sub_tab = crate::app_models::AgentsSubTab::Permissions;
                        cx.notify();
                    }))
                    .child(theme::icon(IconName::Folder, 12.0, MUTED))
                    .child(hosts_label),
            )
            .child(
                div()
                    .id("composer-footer-screen")
                    .ml_auto()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .px_1p5()
                    .py_0p5()
                    .rounded_md()
                    .text_xs()
                    .text_color(theme::c(if screen_locked {
                        WARN_SOFT
                    } else if screen_on {
                        OK_SOFT
                    } else {
                        MUTED
                    }))
                    .when(!screen_locked, |d| {
                        d.cursor_pointer()
                            .hover(|h| h.bg(theme::c(RAISED)).text_color(theme::c(FG)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.agent_drawer.share_screen_context =
                                    !this.agent_drawer.share_screen_context;
                                cx.notify();
                            }))
                    })
                    .child(theme::icon(
                        if screen_locked {
                            IconName::ShieldAlert
                        } else {
                            IconName::SquareTerminal
                        },
                        12.0,
                        if screen_locked {
                            WARN_SOFT
                        } else if screen_on {
                            OK_SOFT
                        } else {
                            MUTED
                        },
                    ))
                    .child(if screen_locked {
                        "Screen Locked"
                    } else if screen_on {
                        "Screen On"
                    } else {
                        "Screen Off"
                    }),
            );
        let _ = context_label;

        let slash_picker = self.render_slash_command_picker(harness_name, content_max_w, cx);
        let mention_picker = if slash_picker.is_none() {
            self.render_at_mention_picker(content_max_w, cx)
        } else {
            None
        };
        let mcp_panel = self.render_mcp_servers_panel(content_max_w, cx);
        let permission_card = self.render_permission_request_card(harness_name, content_max_w, cx);

        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(timeline)
            .child(
                div()
                    .relative()
                    .w_full()
                    .px_3p5()
                    .pb_3()
                    .pt_1()
                    .children(permission_card)
                    .children(mcp_panel)
                    .children(slash_picker)
                    .children(mention_picker)
                    .child(composer_card)
                    .child(footer_strip),
            )
    }

    /// Inline approval card shown above the composer while a harness waits for a decision.
    fn render_permission_request_card(
        &self,
        harness_name: &str,
        content_max_w: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pending = &self.agent_drawer.pending_permissions;
        let (thread_id, prompt) = pending
            .iter()
            .find(|(tid, _)| self.agent_drawer.active_thread_id.as_deref() == Some(tid.as_str()))
            .or_else(|| pending.first())?;
        let other_thread_title = (self.agent_drawer.active_thread_id.as_deref()
            != Some(thread_id.as_str()))
        .then(|| {
            self.agent_drawer
                .threads
                .iter()
                .find(|t| &t.id == thread_id)
                .map(|t| t.title.clone())
        })
        .flatten();
        let more = pending.len().saturating_sub(1);

        let (icon, accent) = match prompt.category {
            PermissionCategory::Command => (IconName::SquareTerminal, WARN),
            PermissionCategory::Edit => (IconName::FilePen, ACCENT),
            PermissionCategory::Network => (IconName::Globe, WARN),
            PermissionCategory::Other => (IconName::ShieldAlert, WARN),
        };

        let mut buttons: Vec<AnyElement> = Vec::new();
        for (idx, choice) in prompt.choices.iter().enumerate() {
            let rid = prompt.request_id.clone();
            let cid = choice.id.clone();
            let btn = Button::new(SharedString::from(format!("perm-choice-{idx}")))
                .hd_compact()
                .label(choice.label.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.answer_agent_permission(rid.clone(), cid.clone(), cx);
                }));
            let btn = match choice.kind {
                PermissionChoiceKind::AllowOnce => btn.primary(),
                PermissionChoiceKind::AllowAlways => btn.hd_outline(),
                PermissionChoiceKind::RejectOnce | PermissionChoiceKind::RejectAlways => {
                    btn.ghost()
                }
            };
            buttons.push(btn.into_any_element());
        }

        Some(
            div()
                .id("agent-permission-card")
                .w_full()
                .max_w(px(content_max_w))
                .mx_auto()
                .mb_2()
                .rounded_xl()
                .bg(theme::c(SURFACE))
                .border_1()
                .border_color(theme::c(accent))
                .shadow_lg()
                .flex()
                .flex_col()
                .gap_2p5()
                .p_3p5()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(theme::icon(icon, 15.0, accent))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::c(FG))
                                .truncate()
                                .child(format!("{harness_name} · {}", prompt.title)),
                        )
                        .when(more > 0, |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child(format!("+{more} waiting")),
                            )
                        }),
                )
                .when_some(other_thread_title, |d, title| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(theme::c(MUTED))
                            .truncate()
                            .child(format!("In conversation: {title}")),
                    )
                })
                .when(!prompt.detail.trim().is_empty(), |d| {
                    d.child(
                        div()
                            .id("agent-permission-detail")
                            .max_h(px(150.))
                            .overflow_y_scroll()
                            .px_2p5()
                            .py_2()
                            .rounded_md()
                            .bg(theme::c(CANVAS))
                            .border_1()
                            .border_color(theme::c(LINE))
                            .font_family(theme::mono_font())
                            .text_xs()
                            .text_color(theme::c(FG))
                            .child(prompt.detail.clone()),
                    )
                })
                .when_some(prompt.reason.clone(), |d, reason| {
                    d.child(div().text_xs().text_color(theme::c(SOFT)).child(reason))
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .justify_end()
                        .gap_2()
                        .children(buttons),
                )
                .into_any_element(),
        )
    }

    /// Orca-style `@` Mention Picker for Vault SSH hosts & workspace files.
    fn render_at_mention_picker(
        &self,
        content_max_w: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (_, _q) = self.active_at_mention(cx)?;
        let items = self.filtered_at_mentions(cx);
        let selected_idx = if items.is_empty() {
            0
        } else {
            self.agent_drawer
                .mention_picker_selected
                .min(items.len() - 1)
        };

        let rows: Vec<AnyElement> = items
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                let is_sel = idx == selected_idx;
                let item_click = item.clone();
                let (ico, ico_col, title, sub) = match item {
                    AtMentionCandidate::Host { alias, subtitle } => (
                        IconName::Server,
                        ACCENT_SOFT,
                        alias.clone(),
                        subtitle.clone(),
                    ),
                    AtMentionCandidate::File { rel_path, .. } => (
                        IconName::File,
                        MUTED,
                        rel_path.clone(),
                        "Attach file".into(),
                    ),
                };
                div()
                    .id(SharedString::from(format!("mention-item-{idx}")))
                    .w_full()
                    .px_2p5()
                    .py_1p5()
                    .rounded_lg()
                    .bg(if is_sel {
                        theme::c(RAISED)
                    } else {
                        theme::c(SURFACE)
                    })
                    .cursor_pointer()
                    .hover(|h| h.bg(theme::c(RAISED)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_at_mention(item_click.clone(), window, cx);
                    }))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(div().flex_shrink_0().child(theme::icon(ico, 13.0, ico_col)))
                            .child(
                                div()
                                    .font_family(theme::mono_font())
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if is_sel { theme::c(FG) } else { theme::c(SOFT) })
                                    .truncate()
                                    .child(title),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(theme::c(MUTED))
                            .child(sub),
                    )
                    .into_any_element()
            })
            .collect();

        Some(
            div()
                .id("at-mention-picker")
                .w_full()
                .max_w(px(content_max_w))
                .mx_auto()
                .mb_1p5()
                .rounded_xl()
                .bg(theme::c(SURFACE))
                .border_1()
                .border_color(theme::c(LINE_STRONG))
                .shadow_lg()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .px_3()
                        .py_2()
                        .border_b_1()
                        .border_color(theme::c(LINE))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::c(MUTED))
                                .child("MENTION FILE OR HOST"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::c(MUTED))
                                .child(format!("{} · ↑↓ Tab Enter Esc", items.len())),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .w_full()
                        .max_h(px(240.))
                        .overflow_hidden()
                        .child(
                            div()
                                .id("mention-picker-scroll")
                                .track_scroll(&self.agent_drawer.mention_picker_scroll)
                                .w_full()
                                .max_h(px(240.))
                                .overflow_y_scroll()
                                .p_1p5()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .when(items.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .px_2p5()
                                            .py_3()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .child("No matching files or allowed Vault hosts."),
                                    )
                                })
                                .children(rows),
                        )
                        .child(
                            Scrollbar::vertical(&self.agent_drawer.mention_picker_scroll)
                                .mode(ScrollbarMode::Scrolling),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Orca-style `/mcp` Live MCP Servers Panel anchored right above the composer card.
    fn render_mcp_servers_panel(
        &self,
        content_max_w: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.agent_drawer.mcp_panel_open {
            return None;
        }
        let servers = &self.agent_drawer.mcp_servers;
        let loading = self.agent_drawer.mcp_loading;

        let connected_n = servers
            .iter()
            .filter(|s| s.status == McpServerStatus::Connected)
            .count();
        let needs_auth_n = servers
            .iter()
            .filter(|s| s.status == McpServerStatus::NeedsAuth)
            .count();
        let failed_n = servers
            .iter()
            .filter(|s| s.status == McpServerStatus::Failed)
            .count();
        let configured_n = servers
            .iter()
            .filter(|s| s.status == McpServerStatus::Configured)
            .count();

        let mut rows: Vec<AnyElement> = Vec::new();
        let mut last_scope: Option<String> = None;

        for (idx, srv) in servers.iter().enumerate() {
            let scope_upper = srv.scope.to_ascii_uppercase();
            if last_scope.as_deref() != Some(scope_upper.as_str()) {
                last_scope = Some(scope_upper.clone());
                rows.push(
                    div()
                        .px_3p5()
                        .pt_2()
                        .pb_1()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::c(MUTED))
                        .child(scope_upper)
                        .into_any_element(),
                );
            }

            let dot_color = match srv.status {
                McpServerStatus::Connected => OK,
                McpServerStatus::NeedsAuth | McpServerStatus::Pending => WARN,
                McpServerStatus::Failed => DANGER,
                McpServerStatus::Disabled | McpServerStatus::Configured => MUTED,
            };

            let detail_text = match srv.status {
                McpServerStatus::Connected => match srv.tool_count {
                    Some(1) => "1 tool".to_string(),
                    Some(n) => format!("{n} tools"),
                    None => "connected".to_string(),
                },
                McpServerStatus::NeedsAuth => "needs sign-in".to_string(),
                McpServerStatus::Failed => {
                    srv.error.clone().unwrap_or_else(|| "failed".to_string())
                }
                McpServerStatus::Disabled => "disabled".to_string(),
                McpServerStatus::Pending => "connecting…".to_string(),
                McpServerStatus::Configured => "configured".to_string(),
            };
            let detail_color = match srv.status {
                McpServerStatus::NeedsAuth => WARN_SOFT,
                McpServerStatus::Failed => DANGER_SOFT,
                _ => MUTED,
            };

            let srv_name = srv.name.clone();
            let is_on = srv.enabled;

            rows.push(
                div()
                    .id(SharedString::from(format!("mcp-srv-{idx}")))
                    .w_full()
                    .px_3p5()
                    .py_2()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .hover(|h| h.bg(theme::hsla(RAISED).opacity(0.6)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .w(px(7.5))
                                    .h(px(7.5))
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(theme::c(dot_color)),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if is_on { theme::c(FG) } else { theme::c(MUTED) })
                                    .truncate()
                                    .child(srv.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(detail_color))
                                    .truncate()
                                    .child(detail_text),
                            ),
                    )
                    // Orca-style Pill Toggle Switch
                    .child(
                        div()
                            .id(SharedString::from(format!("mcp-toggle-{idx}")))
                            .w(px(34.))
                            .h(px(19.))
                            .p(px(2.))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(if is_on {
                                theme::c(FG)
                            } else {
                                theme::c(RAISED)
                            })
                            .border_1()
                            .border_color(if is_on {
                                theme::c(FG)
                            } else {
                                theme::c(LINE_STRONG)
                            })
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_end()
                            .when(!is_on, |d| d.justify_start())
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_mcp_server_entry(srv_name.clone(), !is_on, cx);
                            }))
                            .child(div().w(px(13.)).h(px(13.)).rounded_full().bg(if is_on {
                                theme::c(CHROME)
                            } else {
                                theme::c(MUTED)
                            })),
                    )
                    .into_any_element(),
            );
        }

        Some(
            div()
                .id("mcp-servers-panel")
                .w_full()
                .max_w(px(content_max_w))
                .mx_auto()
                .mb_2()
                .rounded_xl()
                .bg(theme::c(SURFACE))
                .border_1()
                .border_color(theme::c(LINE_STRONG))
                .shadow_lg()
                .flex()
                .flex_col()
                .overflow_hidden()
                // Header: "MCP servers · 24 connected · 1 needs sign-in · 2 failed" + Close X
                .child(
                    div()
                        .px_3p5()
                        .py_2p5()
                        .border_b_1()
                        .border_color(theme::c(LINE))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::c(FG))
                                        .child("MCP servers"),
                                )
                                .when(loading, |d| {
                                    d.child(Spinner::new().xsmall().color(theme::hsla(MUTED)))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::c(MUTED))
                                                .child("Loading…"),
                                        )
                                })
                                .when(!loading && connected_n > 0, |d| {
                                    d.child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .child(format!("· {connected_n} connected")),
                                    )
                                })
                                .when(!loading && configured_n > 0 && connected_n == 0, |d| {
                                    d.child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .child(format!("· {configured_n} configured")),
                                    )
                                })
                                .when(!loading && needs_auth_n > 0, |d| {
                                    d.child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(WARN_SOFT))
                                            .child(format!("· {needs_auth_n} needs sign-in")),
                                    )
                                })
                                .when(!loading && failed_n > 0, |d| {
                                    d.child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .child(format!("· {failed_n} failed")),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .id("mcp-panel-refresh")
                                        .w(px(24.))
                                        .h(px(24.))
                                        .rounded_md()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|h| h.bg(theme::c(RAISED)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_mcp_servers_panel(cx);
                                        }))
                                        .child(theme::icon(IconName::RefreshCw, 12.0, MUTED)),
                                )
                                .child(
                                    div()
                                        .id("mcp-panel-close")
                                        .w(px(24.))
                                        .h(px(24.))
                                        .rounded_md()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|h| h.bg(theme::c(RAISED)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.agent_drawer.mcp_panel_open = false;
                                            cx.notify();
                                        }))
                                        .child(theme::icon(IconName::X, 13.0, MUTED)),
                                ),
                        ),
                )
                // Scrollable Server List
                .child(
                    div()
                        .relative()
                        .w_full()
                        .max_h(px(280.))
                        .overflow_hidden()
                        .child(
                            div()
                                .id("mcp-panel-list-scroll")
                                .track_scroll(&self.agent_drawer.mcp_scroll)
                                .w_full()
                                .max_h(px(280.))
                                .overflow_y_scroll()
                                .py_1()
                                .pr_3()
                                .flex()
                                .flex_col()
                                .when(!loading && servers.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .px_3p5()
                                            .py_4()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .child("No MCP servers found for this harness."),
                                    )
                                })
                                .children(rows),
                        )
                        .child(
                            Scrollbar::vertical(&self.agent_drawer.mcp_scroll)
                                .mode(ScrollbarMode::Always),
                        ),
                )
                // Footer: "Manage MCP servers ↗"
                .child(
                    div()
                        .id("mcp-panel-manage-link")
                        .px_3p5()
                        .py_2()
                        .border_t_1()
                        .border_color(theme::c(LINE))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .text_color(theme::c(MUTED))
                        .cursor_pointer()
                        .hover(|h| {
                            h.text_color(theme::c(FG))
                                .bg(theme::hsla(RAISED).opacity(0.4))
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.agent_drawer.mcp_panel_open = false;
                            this.agent_drawer.full_screen = false;
                            this.active_tab_id = None;
                            this.active_section = crate::app_models::NavSection::Agents;
                            this.agents_sub_tab = crate::app_models::AgentsSubTab::Hub;
                            cx.notify();
                        }))
                        .child("Manage MCP servers ↗"),
                )
                .into_any_element(),
        )
    }

    /// Orca-style shared Slash Command Picker anchored directly above the composer card.
    /// Reads ONLY from `CommandCatalog` (harness-agnostic UI).
    fn render_slash_command_picker(
        &self,
        harness_name: &str,
        content_max_w: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let query = self.active_slash_query(cx)?;
        let catalog = self.active_command_catalog();
        let is_loading = catalog.loading
            || self
                .agent_drawer
                .command_loading
                .contains(&catalog.harness_id);
        let filtered: Vec<SlashCommand> = catalog
            .filter(query.trigger, &query.query)
            .into_iter()
            .cloned()
            .collect();
        let selected_idx = if filtered.is_empty() {
            0
        } else {
            self.agent_drawer
                .slash_picker_selected
                .min(filtered.len() - 1)
        };

        // Group rows with subtle section headers (`Termivex` / `Agent` / `Skills`)
        let mut rows: Vec<AnyElement> = Vec::with_capacity(filtered.len() + 3);
        let mut last_owner: Option<CommandOwner> = None;

        for (idx, cmd) in filtered.iter().enumerate() {
            if last_owner != Some(cmd.owner) {
                last_owner = Some(cmd.owner);
                let sec_label = match cmd.owner {
                    CommandOwner::Host => "TERMIVEX",
                    CommandOwner::Agent => "AGENT",
                    CommandOwner::Skill => "SKILLS",
                };
                rows.push(
                    div()
                        .px_2p5()
                        .pt_1p5()
                        .pb_0p5()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::c(MUTED))
                        .child(sec_label)
                        .into_any_element(),
                );
            }

            let is_sel = idx == selected_idx;
            let cmd_click = cmd.clone();
            let token_text = cmd.display_token();
            let hint_opt = cmd.argument_hint.clone();
            let desc_opt = cmd.description.clone();

            rows.push(
                div()
                    .id(SharedString::from(format!("slash-cmd-{idx}")))
                    .w_full()
                    .px_2p5()
                    .py_1p5()
                    .rounded_lg()
                    .bg(if is_sel {
                        theme::c(RAISED)
                    } else {
                        theme::c(SURFACE)
                    })
                    .cursor_pointer()
                    .hover(|h| h.bg(theme::c(RAISED)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_slash_command(cmd_click.clone(), window, cx);
                    }))
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .font_family(theme::mono_font())
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if is_sel { theme::c(FG) } else { theme::c(SOFT) })
                                    .child(token_text),
                            )
                            .when_some(hint_opt, |row, hint| {
                                row.child(
                                    div()
                                        .font_family(theme::mono_font())
                                        .text_xs()
                                        .text_color(theme::c(MUTED))
                                        .truncate()
                                        .child(hint),
                                )
                            }),
                    )
                    .when_some(desc_opt, |col, desc| {
                        col.child(
                            div()
                                .text_xs()
                                .text_color(theme::c(MUTED))
                                .truncate()
                                .child(desc),
                        )
                    })
                    .into_any_element(),
            );
        }

        let picker_card = div()
            .id("slash-command-picker")
            .w_full()
            .max_w(px(content_max_w))
            .mx_auto()
            .mb_1p5()
            .rounded_xl()
            .bg(theme::c(SURFACE))
            .border_1()
            .border_color(theme::c(LINE_STRONG))
            .shadow_lg()
            .flex()
            .flex_col()
            .overflow_hidden()
            // Top bar: COMMANDS header + harness badge + loading/count indicator
            .child(
                div()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme::c(LINE))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(MUTED))
                                    .child("COMMANDS"),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(theme::c(CHROME))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .text_size(px(10.5))
                                    .text_color(theme::c(SOFT))
                                    .child(harness_name.to_string()),
                            ),
                    )
                    .child(if is_loading {
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .child(Spinner::new().xsmall().color(theme::hsla(MUTED)))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child("Discovering…"),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .text_xs()
                            .text_color(theme::c(MUTED))
                            .child(format!("{} · ↑↓ Tab Enter Esc", filtered.len()))
                            .into_any_element()
                    }),
            )
            // Scrollable command list
            .child(
                div()
                    .relative()
                    .w_full()
                    .max_h(px(270.))
                    .overflow_hidden()
                    .child(
                        div()
                            .id("slash-picker-list-scroll")
                            .track_scroll(&self.agent_drawer.slash_picker_scroll)
                            .w_full()
                            .max_h(px(270.))
                            .overflow_y_scroll()
                            .p_1p5()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .when(filtered.is_empty(), |d| {
                                d.child(
                                    div()
                                        .px_2p5()
                                        .py_3()
                                        .text_xs()
                                        .text_color(theme::c(MUTED))
                                        .child(if is_loading {
                                            "Discovering harness commands & skills…"
                                        } else {
                                            "No matching commands. Press Enter to send as plain text."
                                        }),
                                )
                            })
                            .children(rows),
                    )
                    .child(
                        Scrollbar::vertical(&self.agent_drawer.slash_picker_scroll)
                            .mode(ScrollbarMode::Scrolling),
                    ),
            );

        Some(picker_card.into_any_element())
    }

    /// Orca-style Permission Mode Popover (Image #2: Ask for approval / Accept edits / Full access).
    fn render_permission_popover(
        &self,
        current: AgentPermissionMode,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items = [
            (
                AgentPermissionMode::Ask,
                IconName::Shield,
                "Ask for approval",
                "Safe default (`tvx` broker commands allowed & gated by Termivex)",
                FG,
            ),
            (
                AgentPermissionMode::AcceptEdits,
                IconName::FileCode,
                "Accept edits",
                "Auto-approve workspace edits while keeping shell checks",
                OK_SOFT,
            ),
            (
                AgentPermissionMode::FullAccess,
                IconName::ShieldAlert,
                "Full access",
                "Bypass harness permission prompts (Termivex SSH Risk Guard still applies)",
                WARN_SOFT,
            ),
        ];

        div()
            .id("popover-permission")
            .absolute()
            .bottom(px(72.))
            .left_0()
            .w(px(290.))
            .rounded_xl()
            .bg(theme::c(SURFACE))
            .border_1()
            .border_color(theme::c(LINE_STRONG))
            .shadow_lg()
            .p_1p5()
            .flex()
            .flex_col()
            .gap_1()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .children(items.into_iter().map(|(mode, ico, label, desc, tint)| {
                let selected = mode == current;
                div()
                    .id(SharedString::from(format!("perm-opt-{}", mode.as_str())))
                    .w_full()
                    .px_2p5()
                    .py_2()
                    .rounded_lg()
                    .bg(if selected {
                        theme::c(RAISED)
                    } else {
                        theme::c(SURFACE)
                    })
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::c(RAISED)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_agent_permission_mode(mode, cx);
                    }))
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .w(px(12.))
                            .pt_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(selected, |d| {
                                d.child(div().w(px(6.)).h(px(6.)).rounded_full().bg(theme::c(FG)))
                            }),
                    )
                    .child(div().pt_0p5().child(theme::icon(ico, 14.0, tint)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(tint))
                                    .child(label),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child(desc),
                            ),
                    )
            }))
            .into_any_element()
    }

    /// Orca-style Model & Effort Popover (Image #1: Search models + scrollable list + Effort bar).
    fn render_model_effort_popover(
        &self,
        harness_id: &str,
        selected_model_id: &str,
        catalog: &[HarnessModelOption],
        current_effort: AgentEffortLevel,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = self
            .agent_drawer
            .model_search
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let filtered: Vec<HarnessModelOption> = catalog
            .iter()
            .filter(|m| {
                query.is_empty()
                    || m.label.to_ascii_lowercase().contains(&query)
                    || m.id.to_ascii_lowercase().contains(&query)
                    || m.description.to_ascii_lowercase().contains(&query)
            })
            .cloned()
            .collect();

        let hid_owned = harness_id.to_string();
        let hid_refresh = harness_id.to_string();
        let is_loading = self.agent_drawer.model_loading.contains(harness_id);
        let supported_efforts =
            supported_efforts_for_selection(harness_id, selected_model_id, catalog);
        let effective_effort = if supported_efforts.contains(&current_effort) {
            current_effort
        } else {
            supported_efforts
                .iter()
                .copied()
                .find(|&l| l == AgentEffortLevel::High)
                .or_else(|| supported_efforts.first().copied())
                .unwrap_or(current_effort)
        };

        div()
            .id("popover-model-effort")
            .absolute()
            .bottom(px(72.))
            .right_0()
            .w(px(340.))
            .rounded_xl()
            .bg(theme::c(SURFACE))
            .border_1()
            .border_color(theme::c(LINE_STRONG))
            .shadow_lg()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            // Search input + live refresh button
            .child(
                div()
                    .p_2()
                    .border_b_1()
                    .border_color(theme::c(LINE))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(theme::search_input(&self.agent_drawer.model_search)),
                    )
                    .child(
                        Button::new("popover-models-refresh")
                            .ghost()
                            .hd_icon()
                            .icon(Icon::new(IconName::RefreshCw))
                            .tooltip("Refresh models from CLI")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.refresh_harness_models(&hid_refresh, cx);
                            })),
                    ),
            )
            // Loading indicator while live CLI probe runs
            .when(is_loading, |d| {
                d.child(
                    div()
                        .px_3()
                        .py_1p5()
                        .bg(theme::c(CHROME))
                        .border_b_1()
                        .border_color(theme::c(LINE))
                        .text_xs()
                        .text_color(theme::c(WARN_SOFT))
                        .child("Querying live models from installed CLI…"),
                )
            })
            // Scrollable model list
            .child(
                div()
                    .id("popover-models-scroll")
                    .max_h(px(240.))
                    .overflow_y_scroll()
                    .p_1p5()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .children(filtered.into_iter().enumerate().map(|(idx, opt)| {
                        let is_sel = opt.id == selected_model_id;
                        let mid = opt.id.clone();
                        let hid_click = hid_owned.clone();
                        div()
                            .id(SharedString::from(format!("model-opt-{idx}")))
                            .w_full()
                            .px_2p5()
                            .py_2()
                            .rounded_lg()
                            .bg(if is_sel {
                                theme::c(RAISED)
                            } else {
                                theme::c(SURFACE)
                            })
                            .cursor_pointer()
                            .hover(|d| d.bg(theme::c(RAISED)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.agent_drawer
                                    .selected_models
                                    .insert(hid_click.clone(), mid.clone());
                                this.agent_drawer.open_popover = None;
                                cx.notify();
                            }))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::c(FG))
                                            .truncate()
                                            .child(opt.label),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .truncate()
                                            .child(opt.description),
                                    ),
                            )
                            .when(is_sel, |d| {
                                d.child(theme::icon(IconName::Check, 14.0, ACCENT_SOFT))
                            })
                    })),
            )
            // Effort row (shown only when the active harness/model supports thinking tiers)
            .when(!supported_efforts.is_empty(), |d| {
                d.child(
                    div()
                        .px_3()
                        .py_2p5()
                        .border_t_1()
                        .border_color(theme::c(LINE))
                        .bg(theme::c(CHROME))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::c(MUTED))
                                .child("Effort"),
                        )
                        .child(div().flex().flex_row().items_center().gap_1().children(
                            supported_efforts.into_iter().map(|lvl| {
                                let active = lvl == effective_effort;
                                div()
                                    .id(SharedString::from(format!("effort-opt-{}", lvl.as_str())))
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(if active {
                                        theme::c(RAISED)
                                    } else {
                                        theme::c(CHROME)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        theme::c(LINE_STRONG)
                                    } else {
                                        theme::c(CHROME)
                                    })
                                    .text_xs()
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if active {
                                        theme::c(FG)
                                    } else {
                                        theme::c(MUTED)
                                    })
                                    .cursor_pointer()
                                    .hover(|d| d.bg(theme::c(RAISED)).text_color(theme::c(FG)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.agent_drawer.effort = lvl;
                                        cx.notify();
                                    }))
                                    .child(lvl.short_label())
                            }),
                        )),
                )
            })
            .into_any_element()
    }

    /// Context Window & Token Usage Popover.
    fn render_context_info_popover(
        &self,
        _context_label: &str,
        input_tokens: u64,
        output_tokens: u64,
        context_window: u64,
        ctx_pct: u64,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        let bar_fill_w = if context_window > 0 {
            ((ctx_pct as f32 / 100.0) * 244.0).clamp(2.0, 244.0)
        } else {
            0.0
        };
        let ratio_label = if context_window > 0 {
            format!(
                "{}/{}",
                format_compact_tokens(input_tokens),
                format_compact_tokens(context_window)
            )
        } else if input_tokens > 0 {
            format!("{} tokens", format_compact_tokens(input_tokens))
        } else {
            "No usage yet".to_string()
        };
        let _ = output_tokens;
        div()
            .id("popover-context-info")
            .absolute()
            .bottom(px(72.))
            .right_0()
            .w(px(280.))
            .rounded_xl()
            .bg(theme::c(SURFACE))
            .border_1()
            .border_color(theme::c(LINE_STRONG))
            .shadow_lg()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::c(FG))
                            .child("Context"),
                    )
                    .child(
                        div()
                            .font_family(theme::mono_font())
                            .text_xs()
                            .text_color(theme::c(SOFT))
                            .child(ratio_label),
                    ),
            )
            // Usage bar (matches Orca Image #5)
            .child(
                div()
                    .w(px(244.))
                    .h(px(6.))
                    .rounded_full()
                    .bg(theme::c(CHROME))
                    .overflow_hidden()
                    .when(bar_fill_w > 0.0, |d| {
                        d.child(div().w(px(bar_fill_w)).h_full().rounded_full().bg(theme::c(
                            if ctx_pct >= 80 {
                                DANGER
                            } else if ctx_pct >= 50 {
                                WARN
                            } else {
                                FG
                            },
                        )))
                    }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::c(MUTED))
                    .child("Estimated from the last response."),
            )
            .into_any_element()
    }

    fn render_chat_message_card(
        &self,
        msg: &AgentChatMessage,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_copied = self.agent_drawer.copied_message_id.as_deref() == Some(msg.id.as_str());
        let hover_grp = SharedString::from(format!("msg-grp-{}", msg.id));

        match msg.role {
            AgentChatRole::User => {
                let copy_text = msg.text.clone();
                let mid = msg.id.clone();
                let ts = msg.created_at.clone();
                div()
                    .group(hover_grp.clone())
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap_1()
                    .child(
                        div()
                            .max_w(px(520.))
                            .min_w_0()
                            .px_3p5()
                            .py_2p5()
                            .rounded_xl()
                            .bg(theme::hsla(ACCENT).opacity(0.16))
                            .border_1()
                            .border_color(theme::hsla(ACCENT).opacity(0.36))
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .when(!msg.attachments.is_empty(), |d| {
                                d.child(div().flex().flex_row().flex_wrap().gap_1().children(
                                    msg.attachments.iter().map(|a| {
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(theme::c(CHROME))
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_1()
                                            .text_xs()
                                            .text_color(theme::c(SOFT))
                                            .child(theme::icon(IconName::File, 11.0, MUTED))
                                            .child(a.clone())
                                    }),
                                ))
                            })
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .line_height(px(21.))
                                    .text_color(theme::c(FG))
                                    .whitespace_normal()
                                    .child(msg.text.clone()),
                            ),
                    )
                    // Hover-only footer: Copy (with green checkmark feedback) + timestamp
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .pr_1()
                            .opacity(if is_copied { 1.0 } else { 0.0 })
                            .group_hover(hover_grp, |s| s.opacity(1.0))
                            .when(!ts.is_empty(), |d| {
                                d.child(div().text_xs().text_color(theme::c(MUTED)).child(ts))
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!("copy-msg-{mid}")))
                                    .w(px(24.))
                                    .h(px(24.))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|d| d.bg(theme::c(RAISED)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.copy_chat_message_with_feedback(
                                            mid.clone(),
                                            copy_text.clone(),
                                            cx,
                                        );
                                    }))
                                    .child(theme::icon(
                                        if is_copied {
                                            IconName::Check
                                        } else {
                                            IconName::Copy
                                        },
                                        13.0,
                                        if is_copied { OK_SOFT } else { MUTED },
                                    )),
                            ),
                    )
            }
            AgentChatRole::Error => div()
                .w_full()
                .min_w_0()
                .p_3()
                .rounded_xl()
                .bg(theme::hsla(DANGER).opacity(0.12))
                .border_1()
                .border_color(theme::hsla(DANGER).opacity(0.42))
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(div().flex_shrink_0().child(theme::icon(
                            IconName::TriangleAlert,
                            13.0,
                            DANGER_SOFT,
                        )))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::c(DANGER_SOFT))
                                .child("Harness Error"),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .font_family(theme::mono_font())
                        .text_xs()
                        .text_color(theme::c(DANGER_SOFT))
                        .child(msg.text.clone()),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .text_xs()
                        .text_color(theme::c(MUTED))
                        .child("Tip: Check your CLI authentication or run its login command in a local terminal tab."),
                ),
            AgentChatRole::Assistant => {
                let copy_text = msg.text.clone();
                let mid = msg.id.clone();
                let ts = msg.created_at.clone();
                let is_expanded = self.agent_drawer.expanded_activity_msgs.contains(&msg.id);
                let has_tool_error = msg.tools.iter().any(|t| t.is_error);
                let show_tool_details = is_expanded || has_tool_error;

                // Orca-style live elapsed timer ("Working for 23s" / "Worked for 23s")
                let live_elapsed_secs = if msg.streaming {
                    if msg.started_at_ms > 0 {
                        let now_ms = chrono::Utc::now().timestamp_millis();
                        ((now_ms - msg.started_at_ms).max(0) / 1000) as u64
                    } else {
                        0
                    }
                } else {
                    msg.worked_seconds.unwrap_or(0)
                };
                let show_status_header =
                    msg.streaming || !msg.tools.is_empty() || msg.worked_seconds.is_some();

                let activity_summary = if !msg.tools.is_empty() {
                    let any_running = msg.streaming || msg.tools.iter().any(|t| t.running);
                    Some(summarize_tool_activity(&msg.tools, any_running))
                } else {
                    None
                };

                let mid_toggle_header = msg.id.clone();
                let mid_toggle_act = msg.id.clone();

                div()
                    .group(hover_grp.clone())
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    // 1. Orca-style Turn Status Header ("Working for 23s" / clickable "Worked for 23s ›")
                    .when(show_status_header, |d| {
                        let dur_label = format_worked_duration(live_elapsed_secs);
                        let status_text = if msg.streaming {
                            if live_elapsed_secs == 0 {
                                "Working".to_string()
                            } else {
                                format!("Working for {dur_label}")
                            }
                        } else if live_elapsed_secs == 0 {
                            "Worked for <1s".to_string()
                        } else {
                            format!("Worked for {dur_label}")
                        };
                        let clickable = !msg.tools.is_empty() || !msg.thinking.trim().is_empty();
                        d.child(
                            div()
                                .id(SharedString::from(format!("turn-status-{}", msg.id)))
                                .w_full()
                                .min_h(px(28.))
                                .pb_1p5()
                                .border_b_1()
                                .border_color(theme::c(LINE))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .text_size(px(13.))
                                .text_color(theme::c(MUTED))
                                .when(clickable, |el| {
                                    el.cursor_pointer()
                                        .hover(|h| h.text_color(theme::c(SOFT)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !this
                                                .agent_drawer
                                                .expanded_activity_msgs
                                                .remove(&mid_toggle_header)
                                            {
                                                this.agent_drawer
                                                    .expanded_activity_msgs
                                                    .insert(mid_toggle_header.clone());
                                            }
                                            cx.notify();
                                        }))
                                })
                                .child(status_text)
                                .when(clickable && !msg.streaming, |el| {
                                    el.child(theme::icon(
                                        if is_expanded {
                                            IconName::ChevronDown
                                        } else {
                                            IconName::ChevronRight
                                        },
                                        13.0,
                                        MUTED,
                                    ))
                                }),
                        )
                    })
                    // 2. Orca-style Live Grouped Activity Line ("🔧 Using 2 tools and running 2 commands  rg -n ...")
                    .when_some(activity_summary, |d, (act_icon, act_sentence, act_detail)| {
                        let all_done = !msg.streaming && !msg.tools.iter().any(|t| t.running);
                        d.child(
                            div()
                                .id(SharedString::from(format!("turn-act-{}", msg.id)))
                                .w_full()
                                .min_w_0()
                                .py_1()
                                .px_0p5()
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|h| h.bg(theme::hsla(SURFACE).opacity(0.6)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this
                                        .agent_drawer
                                        .expanded_activity_msgs
                                        .remove(&mid_toggle_act)
                                    {
                                        this.agent_drawer
                                            .expanded_activity_msgs
                                            .insert(mid_toggle_act.clone());
                                    }
                                    cx.notify();
                                }))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(div().flex_shrink_0().child(theme::icon(
                                    act_icon,
                                    14.0,
                                    MUTED,
                                )))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if msg.streaming {
                                            theme::c(FG)
                                        } else {
                                            theme::c(SOFT)
                                        })
                                        .child(act_sentence),
                                )
                                .when_some(act_detail, |row, detail| {
                                    row.child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .font_family(theme::mono_font())
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .truncate()
                                            .child(detail),
                                    )
                                })
                                .when(all_done, |row| {
                                    row.child(
                                        div()
                                            .flex_shrink_0()
                                            .text_xs()
                                            .text_color(if has_tool_error {
                                                theme::c(DANGER_SOFT)
                                            } else {
                                                theme::c(OK_SOFT)
                                            })
                                            .child(if has_tool_error { "!" } else { "✓" }),
                                    )
                                }),
                        )
                    })
                    // 3. Expanded individual tool execution rows (click activity line or "Worked for Ns ›" to expand)
                    .when(show_tool_details && !msg.tools.is_empty(), |d| {
                        d.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .pl_5()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .children(msg.tools.iter().map(|tc| {
                                    let (status_lbl, status_col) = if tc.running {
                                        ("Running…", WARN_SOFT)
                                    } else if tc.is_error {
                                        ("Failed", DANGER_SOFT)
                                    } else {
                                        ("✓", OK_SOFT)
                                    };
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded_lg()
                                        .bg(theme::c(SURFACE))
                                        .border_1()
                                        .border_color(theme::c(LINE))
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .child(div().flex_shrink_0().child(
                                                            theme::icon(
                                                                IconName::Terminal,
                                                                12.0,
                                                                MUTED,
                                                            ),
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(theme::c(SOFT))
                                                                .truncate()
                                                                .child(if tc.summary.is_empty() {
                                                                    tc.name.clone()
                                                                } else {
                                                                    format!(
                                                                        "{} · {}",
                                                                        tc.name, tc.summary
                                                                    )
                                                                }),
                                                        ),
                                                )
                                                .child(if tc.running {
                                                    div()
                                                        .flex_shrink_0()
                                                        .flex()
                                                        .items_center()
                                                        .child(
                                                            Spinner::new()
                                                                .xsmall()
                                                                .color(theme::hsla(WARN_SOFT)),
                                                        )
                                                        .into_any_element()
                                                } else {
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(theme::c(status_col))
                                                        .child(status_lbl)
                                                        .into_any_element()
                                                }),
                                        )
                                        .when(tc.is_error && !tc.output_preview.is_empty(), |td| {
                                            td.child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .font_family(theme::mono_font())
                                                    .text_xs()
                                                    .text_color(theme::c(DANGER_SOFT))
                                                    .child(tc.output_preview.clone()),
                                            )
                                        })
                                })),
                        )
                    })
                    // Compact Thinking block (shown when streaming thinking or expanded)
                    .when(
                        !msg.thinking.trim().is_empty() && (msg.streaming || is_expanded),
                        |d| {
                            let preview: String = msg.thinking.trim().chars().take(240).collect();
                            d.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(theme::c(SURFACE))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .whitespace_normal()
                                    .child(format!("Reasoning: {preview}")),
                            )
                        },
                    )
                    // 4. Native GPUI Markdown Renderer with elevated Code Cards, Copy Code action, GFM tables & inline code pills
                    .when(!msg.text.is_empty(), |d| {
                        let inline_code = StyleRefinement::default()
                            .bg(theme::c(RAISED))
                            .border_1()
                            .border_color(theme::c(LINE_STRONG))
                            .rounded_sm()
                            .px_1()
                            .font_family(theme::mono_font());
                        let code_card = StyleRefinement::default()
                            .bg(theme::c(SURFACE))
                            .border_1()
                            .border_color(theme::c(LINE_STRONG))
                            .rounded_lg()
                            .p_3()
                            .font_family(theme::mono_font())
                            .text_size(px(13.));
                        let md_style = TextViewStyle::default().code_block(code_card);
                        let app_handle = cx.entity().downgrade();
                        let copied_code_key = self.agent_drawer.copied_code_key.clone();
                        let code_msg_id = msg.id.clone();
                        d.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .px_0p5()
                                .text_size(px(14.5))
                                .line_height(px(22.5))
                                .text_color(theme::c(FG))
                                .child(
                                    TextView::markdown(
                                        SharedString::from(format!("md-msg-{}", msg.id)),
                                        msg.text.clone(),
                                    )
                                    .selectable(true)
                                    .style(md_style)
                                    .inline_code_style(inline_code)
                                    .code_block_actions(
                                        move |block, _window, _cx| {
                                            let code = block.code().to_string();
                                            let key = code_block_copy_key(&code_msg_id, &code);
                                            let is_copied =
                                                copied_code_key.as_deref() == Some(key.as_str());
                                            let app_handle = app_handle.clone();
                                            let lang = block
                                                .lang()
                                                .map(|l| l.to_string())
                                                .unwrap_or_else(|| "code".into());
                                            let btn_id = SharedString::from(format!(
                                                "copy-code-{}-{}",
                                                lang,
                                                code.len()
                                            ));
                                            div()
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .gap_1p5()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_md()
                                                .bg(theme::c(CHROME))
                                                .border_1()
                                                .border_color(theme::c(LINE))
                                                .child(
                                                    div()
                                                        .font_family(theme::mono_font())
                                                        .text_xs()
                                                        .text_color(theme::c(MUTED))
                                                        .child(lang),
                                                )
                                                .child(
                                                    div()
                                                        .id(btn_id)
                                                        .w(px(22.))
                                                        .h(px(22.))
                                                        .rounded_sm()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .cursor_pointer()
                                                        .hover(|h| h.bg(theme::c(RAISED)))
                                                        .on_click(move |_, _, cx| {
                                                            let _ = app_handle.update(
                                                                cx,
                                                                |this, cx| {
                                                                    this.copy_code_block_with_feedback(
                                                                        key.clone(),
                                                                        code.clone(),
                                                                        cx,
                                                                    );
                                                                },
                                                            );
                                                        })
                                                        .child(theme::icon(
                                                            if is_copied {
                                                                IconName::Check
                                                            } else {
                                                                IconName::Copy
                                                            },
                                                            12.0,
                                                            if is_copied { OK_SOFT } else { SOFT },
                                                        )),
                                                )
                                        },
                                    ),
                                ),
                        )
                    })
                    // 5. Orca-style Live Bottom Spinner row ("◐ Working…" / "◐ Thinking…") while streaming
                    .when(msg.streaming, |d| {
                        let live_word = if !msg.thinking.trim().is_empty()
                            && msg.text.is_empty()
                            && !msg.tools.iter().any(|t| t.running)
                        {
                            "Thinking…"
                        } else {
                            "Working…"
                        };
                        d.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .pt_1()
                                .child(Spinner::new().xsmall().color(theme::hsla(SOFT)))
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .text_color(theme::c(MUTED))
                                        .child(live_word),
                                ),
                        )
                    })
                    // 6. Hover-only Orca-style footer: Copy (turns into green ✓ for 1.8s) + timestamp
                    .when(!msg.streaming && !msg.text.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1p5()
                                .opacity(if is_copied { 1.0 } else { 0.0 })
                                .group_hover(hover_grp, |s| s.opacity(1.0))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("copy-msg-{mid}")))
                                        .w(px(24.))
                                        .h(px(24.))
                                        .rounded_md()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|d| d.bg(theme::c(RAISED)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.copy_chat_message_with_feedback(
                                                mid.clone(),
                                                copy_text.clone(),
                                                cx,
                                            );
                                        }))
                                        .child(theme::icon(
                                            if is_copied {
                                                IconName::Check
                                            } else {
                                                IconName::Copy
                                            },
                                            13.0,
                                            if is_copied { OK_SOFT } else { MUTED },
                                        )),
                                )
                                .when(!ts.is_empty(), |d| {
                                    d.child(div().text_xs().text_color(theme::c(MUTED)).child(ts))
                                }),
                        )
                    })
            }
        }
    }
}

fn format_worked_duration(secs: u64) -> String {
    if secs >= 60 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

/// Summarize a turn's tool calls into an Orca-style natural activity phrase
/// (e.g. `"Using 2 tools and running 2 commands"`, `"Ran 3 commands"`) plus the
/// representative icon and latest command/tool detail snippet.
fn summarize_tool_activity(
    tools: &[AgentChatToolCall],
    live: bool,
) -> (IconName, String, Option<String>) {
    let mut commands = 0usize;
    let mut reads = 0usize;
    let mut searches = 0usize;
    let mut edits = 0usize;
    let mut web = 0usize;
    let mut other = 0usize;

    for tc in tools {
        let lower = tc.name.to_ascii_lowercase();
        if lower.contains("bash")
            || lower.contains("shell")
            || lower.contains("command")
            || lower.contains("exec")
            || lower.contains("terminal")
            || lower == "tvx"
        {
            commands += 1;
        } else if lower.contains("grep")
            || lower.contains("glob")
            || lower.contains("search")
            || lower.contains("find")
            || lower.contains("ripgrep")
        {
            if lower.contains("web") {
                web += 1;
            } else {
                searches += 1;
            }
        } else if lower.contains("read") || lower.contains("view") || lower.contains("cat") {
            reads += 1;
        } else if lower.contains("edit")
            || lower.contains("write")
            || lower.contains("patch")
            || lower.contains("replace")
        {
            edits += 1;
        } else if lower.contains("web") || lower.contains("fetch") || lower.contains("browser") {
            web += 1;
        } else {
            other += 1;
        }
    }

    let mut clauses: Vec<(IconName, String)> = Vec::new();
    let plural = |n: usize, sing: &str, plur: &str| {
        if n == 1 {
            format!("1 {sing}")
        } else {
            format!("{n} {plur}")
        }
    };

    if other > 0 {
        clauses.push((
            IconName::Wrench,
            format!(
                "{} {}",
                if live { "Using" } else { "Used" },
                plural(other, "tool", "tools")
            ),
        ));
    }
    if reads > 0 {
        clauses.push((
            IconName::FileText,
            format!(
                "{} {}",
                if live { "Reading" } else { "Read" },
                plural(reads, "file", "files")
            ),
        ));
    }
    if searches > 0 {
        clauses.push((
            IconName::Search,
            format!(
                "{} {}",
                if live { "Searching" } else { "Searched" },
                plural(searches, "time", "times")
            ),
        ));
    }
    if edits > 0 {
        clauses.push((
            IconName::Pencil,
            format!(
                "{} {}",
                if live { "Editing" } else { "Edited" },
                plural(edits, "file", "files")
            ),
        ));
    }
    if web > 0 {
        clauses.push((
            IconName::Globe,
            format!("{} the web", if live { "Searching" } else { "Searched" }),
        ));
    }
    if commands > 0 {
        clauses.push((
            IconName::Terminal,
            format!(
                "{} {}",
                if live { "Running" } else { "Ran" },
                plural(commands, "command", "commands")
            ),
        ));
    }

    let icon = if clauses.len() == 1 {
        clauses[0].0
    } else {
        IconName::Wrench
    };

    let lower_first = |s: &str| -> String {
        let mut chs = s.chars();
        match chs.next() {
            Some(c) => format!("{}{}", c.to_ascii_lowercase(), chs.as_str()),
            None => String::new(),
        }
    };

    let sentence = match clauses.len() {
        0 => if live { "Working" } else { "Completed" }.to_string(),
        1 => clauses[0].1.clone(),
        2 => format!("{} and {}", clauses[0].1, lower_first(&clauses[1].1)),
        _ => {
            let mut parts: Vec<String> = Vec::with_capacity(clauses.len());
            parts.push(clauses[0].1.clone());
            for c in &clauses[1..clauses.len() - 1] {
                parts.push(lower_first(&c.1));
            }
            let last = lower_first(&clauses[clauses.len() - 1].1);
            format!("{}, and {last}", parts.join(", "))
        }
    };

    // Latest running tool's detail (or latest tool's detail once settled)
    let detail = tools
        .iter()
        .rev()
        .find(|t| t.running && !t.summary.is_empty())
        .or_else(|| tools.iter().rev().find(|t| !t.summary.is_empty()))
        .map(|t| t.summary.clone());

    (icon, sentence, detail)
}

/// GPU-rendered Orca-style circular progress ring for the composer Context Window button.
/// Stable per-message key for a code block's copy feedback.
fn code_block_copy_key(msg_id: &str, code: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    code.hash(&mut h);
    format!("{msg_id}:{:x}", h.finish())
}

fn render_context_ring(ctx_pct: u64, has_usage: bool) -> AnyElement {
    let track_color = theme::hsla(MUTED).opacity(0.34);
    let fill_color = if ctx_pct >= 80 {
        theme::hsla(DANGER_SOFT)
    } else if ctx_pct >= 50 {
        theme::hsla(WARN_SOFT)
    } else {
        theme::hsla(FG).opacity(0.88)
    };
    let ratio = if has_usage {
        (ctx_pct as f32 / 100.0).clamp(0.06, 1.0)
    } else {
        0.0
    };

    canvas(
        move |_, _, _| {},
        move |bounds, _, window, _| {
            let center = bounds.center();
            let cx: f32 = center.x.into();
            let cy: f32 = center.y.into();
            let r = 6.8_f32;
            let stroke_w = px(2.1);

            // 1. Background circular track (full 360°)
            let mut track = PathBuilder::stroke(stroke_w);
            let steps = 40usize;
            for i in 0..=steps {
                let theta = -std::f32::consts::FRAC_PI_2
                    + (i as f32 / steps as f32) * std::f32::consts::TAU;
                let p = point(px(cx + r * theta.cos()), px(cy + r * theta.sin()));
                if i == 0 {
                    track.move_to(p);
                } else {
                    track.line_to(p);
                }
            }
            if let Ok(path) = track.build() {
                window.paint_path(path, track_color);
            }

            // 2. Foreground clockwise progress arc from 12 o'clock
            if ratio > 0.0 {
                let mut arc = PathBuilder::stroke(stroke_w);
                let arc_steps = ((steps as f32 * ratio).ceil() as usize).max(4);
                let sweep = ratio * std::f32::consts::TAU;
                for i in 0..=arc_steps {
                    let theta =
                        -std::f32::consts::FRAC_PI_2 + (i as f32 / arc_steps as f32) * sweep;
                    let p = point(px(cx + r * theta.cos()), px(cy + r * theta.sin()));
                    if i == 0 {
                        arc.move_to(p);
                    } else {
                        arc.line_to(p);
                    }
                }
                if let Ok(path) = arc.build() {
                    window.paint_path(path, fill_color);
                }
            }
        },
    )
    .w(px(18.))
    .h(px(18.))
    .into_any_element()
}

#[derive(Debug, Clone)]
enum AtMentionCandidate {
    Host {
        alias: String,
        subtitle: String,
    },
    File {
        rel_path: String,
        full_path: PathBuf,
    },
}

/// Detect an active trailing `@query` token at the end of the composer input.
fn parse_active_at_mention(input: &str) -> Option<(usize, String)> {
    if input.is_empty() || input.ends_with(char::is_whitespace) {
        return None;
    }
    let token_start = input
        .rfind(char::is_whitespace)
        .map(|i| i + input[i..].chars().next().map_or(1, char::len_utf8))
        .unwrap_or(0);
    let token = &input[token_start..];
    let rest = token.strip_prefix('@')?;
    Some((token_start, rest.to_string()))
}

fn scan_workspace_mention_files(root: &std::path::Path, max_files: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > 6 || out.len() >= max_files {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> =
            entries.filter_map(|e| e.ok().map(|de| de.path())).collect();
        children.sort();
        for p in children {
            if out.len() >= max_files {
                break;
            }
            let Ok(meta) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if meta.is_dir() {
                if matches!(
                    fname,
                    ".git" | "target" | "node_modules" | ".venv" | "dist" | "build" | ".next"
                ) {
                    continue;
                }
                stack.push((p, depth + 1));
            } else if meta.is_file() {
                out.push(p);
            }
        }
    }
    out
}

fn format_compact_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn supported_efforts_for_selection(
    harness_id: &str,
    selected_model_id: &str,
    catalog: &[HarnessModelOption],
) -> Vec<AgentEffortLevel> {
    let selected = if selected_model_id.is_empty() {
        catalog.iter().find(|m| !m.id.is_empty() && m.is_default)
    } else {
        catalog.iter().find(|m| m.id == selected_model_id)
    };
    if let Some(opt) = selected
        && !opt.effort_levels.is_empty()
    {
        return opt
            .effort_levels
            .iter()
            .filter_map(|s| match s.to_ascii_lowercase().as_str() {
                "low" => Some(AgentEffortLevel::Low),
                "medium" | "med" => Some(AgentEffortLevel::Medium),
                "high" => Some(AgentEffortLevel::High),
                "max" | "xhigh" => Some(AgentEffortLevel::Max),
                _ => None,
            })
            .collect();
    }
    if harness_id == "antigravity-cli" {
        return Vec::new();
    }
    vec![
        AgentEffortLevel::Low,
        AgentEffortLevel::Medium,
        AgentEffortLevel::High,
        AgentEffortLevel::Max,
    ]
}
