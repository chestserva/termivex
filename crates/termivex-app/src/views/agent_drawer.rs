//! Orca-inspired AI Agent Chat UI — available both as a docked **Right Agent Sidebar**
//! (alongside your SSH/local terminals & Vault) and as a **Full-Screen Agents Mode** workspace.
//!
//! Features:
//! - Header Harness Dropdown with official HD brand icons (auto-loads saved Default Harness)
//! - Orca-style rich Composer: `+` attach any file, Shield Permission popover (`Ask for approval`,
//!   `Accept edits`, `Full access`), Model & Effort popover (live CLI model discovery + search +
//!   `Low/Med/High/Max`), live Context Token Meter popover, and Send/Stop control
//! - Seamless `Chat` (Native streaming UI) and `TUI` (embedded interactive terminal) modes
//! - Multi-thread conversation list in Full-Screen Agents Mode

use crate::TermivexApp;
use crate::app_models::{
    AgentChatMessage, AgentChatRole, AgentChatThread, AgentChatToolCall, AgentDrawerMode,
    AgentDrawerPopover, AgentDrawerTui,
};
use crate::terminal_view::TerminalView;
use crate::theme::{
    self, ACCENT, ACCENT_SOFT, CANVAS, CHROME, DANGER, DANGER_SOFT, FG, HdButtonExt, LINE,
    LINE_STRONG, MUTED, OK, OK_SOFT, RAISED, SOFT, SURFACE, WARN, WARN_SOFT,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::Textarea;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::component::{Disableable as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, AppContext as _, Context, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, PathPromptOptions, SharedString, StatefulInteractiveElement, StyleRefinement,
    Styled, Window, div, img, px,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
use termivex_core::agent::chat::{
    AgentChatEvent, AgentChatTurnRequest, AgentEffortLevel, AgentPermissionMode,
    HarnessModelOption, default_model_entry, discover_harness_models, spawn_chat_turn,
};
use termivex_core::agent::{ENV_AGENT_TOKEN, ENV_BROKER_ADDR};
use termivex_core::clipboard_manager::write_clipboard_text;
use termivex_core::db::AgentChatThreadRecord;
use uuid::Uuid;

pub const SETTING_DEFAULT_AGENT_HARNESS: &str = "default_agent_harness";
pub const SETTING_DEFAULT_AGENT_PERMISSION: &str = "default_agent_permission";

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

    pub fn toggle_agent_drawer(&mut self, cx: &mut Context<Self>) {
        if self.agent_drawer.full_screen {
            self.agent_drawer.full_screen = false;
            self.agent_drawer.open = true;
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
        cx.notify();
    }

    /// Open the right-side Agent Sidebar focused on a specific harness in Chat or TUI mode.
    pub fn open_agent_in_drawer(
        &mut self,
        harness_id: String,
        mode: AgentDrawerMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.agent_drawer.open = true;
        self.agent_drawer.open_popover = None;
        self.agent_drawer.active_harness_id = harness_id.clone();
        self.agent_drawer.mode = mode;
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
        if mode == AgentDrawerMode::Tui {
            self.switch_agent_drawer_to_tui(window, cx);
        } else {
            cx.notify();
        }
    }

    pub fn select_agent_drawer_harness(
        &mut self,
        harness_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.agent_drawer.active_harness_id = harness_id.clone();
        self.agent_drawer.open_popover = None;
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
        if self.agent_drawer.mode == AgentDrawerMode::Tui {
            self.switch_agent_drawer_to_tui(window, cx);
        } else {
            cx.notify();
        }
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

    pub fn switch_agent_drawer_to_tui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.agent_drawer.mode = AgentDrawerMode::Tui;
        self.agent_drawer.open_popover = None;
        let active_id = self.resolve_active_drawer_harness_id();
        let needs_spawn = self
            .agent_drawer
            .tui
            .as_ref()
            .is_none_or(|t| t.harness_id != active_id);
        if needs_spawn {
            self.restart_agent_drawer_tui(window, cx);
        } else {
            if let Some(tui) = &self.agent_drawer.tui {
                tui.terminal.update(cx, |t, cx| t.focus(window, cx));
            }
            cx.notify();
        }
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

    fn resolve_active_drawer_harness_id(&self) -> String {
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

    pub fn restart_agent_drawer_tui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(old) = self.agent_drawer.tui.take() {
            let _ = self.core.pty.close(&old.pty_session_id);
            self.core.broker.revoke_session(&old.broker_session_id);
        }

        let available = self.available_agent_harnesses();
        let active_id = self.resolve_active_drawer_harness_id();
        let Some((hid, hname, bin_path)) =
            available.into_iter().find(|(id, _, _)| id == &active_id)
        else {
            cx.notify();
            return;
        };

        let (broker_sid, token) = self
            .core
            .broker
            .create_session(format!("Sidebar TUI: {hname}"));
        let mut extra_env = HashMap::new();
        extra_env.insert(ENV_AGENT_TOKEN.to_string(), token);
        if let Some(ep) = &self.broker_endpoint {
            extra_env.insert(
                ENV_BROKER_ADDR.to_string(),
                ep.to_string_lossy().to_string(),
            );
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            let sep = if cfg!(windows) { ";" } else { ":" };
            let existing = std::env::var("PATH").unwrap_or_default();
            let new_path = if existing.is_empty() {
                dir.display().to_string()
            } else {
                format!("{}{sep}{existing}", dir.display())
            };
            extra_env.insert("PATH".to_string(), new_path);
        }

        let terminal =
            cx.new(|cx| TerminalView::new(self.core.clone(), self.rt.clone(), window, cx));
        let cwd = self.active_local_cwd();
        match self.core.pty.spawn_local_shell_with_env(
            self.core.events.clone(),
            cwd,
            None,
            80,
            28,
            extra_env,
        ) {
            Ok(pty_sid) => {
                terminal.update(cx, |t, cx| {
                    t.set_session_id(pty_sid.clone(), cx);
                    t.feed_status_line(
                        &format!(
                            "\x1b[38;5;209m● {hname} Interactive TUI (tvx broker active)\x1b[0m\r\n"
                        ),
                        cx,
                    );
                    t.focus(window, cx);
                });

                let launch_cmd = format!("\"{bin_path}\"\r");
                let term_clone = terminal.clone();
                cx.spawn(async move |_this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(280))
                        .await;
                    term_clone.update(cx, |t, _| {
                        t.send_bytes(launch_cmd.into_bytes());
                    });
                })
                .detach();

                self.agent_drawer.tui = Some(AgentDrawerTui {
                    harness_id: hid,
                    harness_name: hname,
                    binary_path: bin_path,
                    pty_session_id: pty_sid,
                    broker_session_id: broker_sid,
                    terminal,
                });
                self.refresh_agent_broker_state(cx);
            }
            Err(e) => {
                self.core.broker.revoke_session(&broker_sid);
                self.banner_error = Some(format!("Failed to start agent TUI: {e}"));
                cx.notify();
            }
        }
    }

    pub fn start_new_agent_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_active_agent_chat_turn(cx);
        self.agent_drawer.open_popover = None;
        self.agent_drawer.attachments.clear();
        let hid = self.resolve_active_drawer_harness_id();
        let new_id = Uuid::new_v4().to_string();
        self.agent_drawer
            .threads
            .push(AgentChatThread::new(new_id.clone(), hid));
        self.agent_drawer.active_thread_id = Some(new_id);
        if self.agent_drawer.mode == AgentDrawerMode::Tui {
            self.restart_agent_drawer_tui(window, cx);
        } else {
            cx.notify();
        }
    }

    pub fn select_agent_thread(&mut self, thread_id: String, cx: &mut Context<Self>) {
        if let Some(t) = self.agent_drawer.threads.iter().find(|t| t.id == thread_id) {
            let hid = t.harness_id.clone();
            self.agent_drawer.active_thread_id = Some(thread_id);
            self.agent_drawer.active_harness_id = hid.clone();
            self.agent_drawer.mode = AgentDrawerMode::Chat;
            self.agent_drawer.open_popover = None;
            self.ensure_harness_models_loaded(&hid, cx);
            self.agent_drawer.chat_scroll_handle.scroll_to_bottom();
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

    pub fn submit_agent_drawer_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.agent_drawer.composer.read(cx).value().to_string();
        let prompt = raw.trim().to_string();
        if prompt.is_empty() && self.agent_drawer.attachments.is_empty() {
            return;
        }
        self.agent_drawer.composer.update(cx, |ta, cx| {
            ta.set_value("", window, cx);
        });
        let final_prompt = if prompt.is_empty() {
            "Analyze the attached file(s).".to_string()
        } else {
            prompt
        };
        self.send_agent_chat_prompt(final_prompt, cx);
    }

    pub fn cancel_active_agent_chat_turn(&mut self, cx: &mut Context<Self>) {
        if let Some(tx) = self.agent_drawer.active_cancel_tx.take() {
            let _ = tx.send(());
        }
        for thread in &mut self.agent_drawer.threads {
            if thread.streaming {
                thread.streaming = false;
                if let Some(last) = thread.messages.last_mut() {
                    last.streaming = false;
                }
            }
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

        let selected_model = self
            .agent_drawer
            .selected_models
            .get(&hid)
            .cloned()
            .filter(|m| !m.trim().is_empty());
        let effort = self.agent_drawer.effort;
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
        };

        let _guard = self.rt.enter();
        let running = spawn_chat_turn(req);
        let (mut ev_rx, cancel_tx) = running.into_parts();
        self.agent_drawer.active_cancel_tx = cancel_tx;
        self.refresh_agent_broker_state(cx);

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
                    streaming: false,
                });
            }
            AgentChatEvent::Done { .. } => {
                should_scroll = true;
                should_persist = true;
                thread.streaming = false;
                self.agent_drawer.active_cancel_tx = None;
                let has_err = thread
                    .messages
                    .last()
                    .is_some_and(|m| m.role == AgentChatRole::Error);
                let mut remove_blank = false;
                if let Some(am) = thread
                    .messages
                    .iter_mut()
                    .rev()
                    .find(|m| m.id == assistant_msg_id)
                {
                    am.streaming = false;
                    am.created_at = chrono::Local::now().format("%H:%M").to_string();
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
                 Keep answers concise, practical, and clearly formatted."
            );
            return (label, system);
        }

        let allowed_count = self
            .hosts
            .iter()
            .filter(|h| !h.agent_access.eq_ignore_ascii_case("none"))
            .count();
        let label = format!("Termivex Vault · {allowed_count} host(s) allowed");
        let system = format!(
            "You are running inside Termivex's AI Agent workspace.\n\
             {allowed_count} Vault host(s) currently have agent access enabled.\n\
             Termivex's local Agent Broker is active (`TERMIVEX_AGENT_TOKEN` & `TERMIVEX_BROKER_ADDR` are set in your environment).\n\
             Use the `tvx` CLI (`tvx hosts`, `tvx status <host>`, `tvx run <host> <cmd>`, `tvx read <host> <path>`, `tvx docker <host>`, `tvx propose-edit <host> <path>`) to inspect and manage allowed hosts.\n\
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

    /// Docked Right-Side Agent Sidebar.
    pub fn render_agent_drawer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let width = if self.agent_drawer.wide { 580.0 } else { 440.0 };
        div()
            .relative()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(theme::c(CHROME))
            .border_l_1()
            .border_color(theme::c(LINE))
            .overflow_hidden()
            .child(self.render_agent_chat_pane(false, window, cx))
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

        let left_rail = div()
            .w(px(268.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(theme::c(CHROME))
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
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.start_new_agent_thread(window, cx);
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

        let (resolved_id, resolved_name, resolved_bin) = active_meta.clone().unwrap_or_else(|| {
            (
                resolved_id.clone(),
                "No Agent Installed".into(),
                String::new(),
            )
        });

        let thread = self.active_thread(&resolved_id);
        let is_streaming = thread.is_some_and(|t| t.streaming);
        let thread_model = thread.and_then(|t| t.model.clone());
        let input_tokens = thread.map(|t| t.input_tokens).unwrap_or(0);
        let output_tokens = thread.map(|t| t.output_tokens).unwrap_or(0);
        let context_window = thread.map(|t| t.context_window).unwrap_or(200_000);
        let messages: Vec<AgentChatMessage> =
            thread.map(|t| t.messages.clone()).unwrap_or_default();

        let mode = self.agent_drawer.mode;
        let (context_label, _) = self.active_agent_context_summary();
        let open_popover = self.agent_drawer.open_popover;

        // Header with sleek Harness Dropdown (replaces old badge row!)
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .px_3p5()
            .py_2p5()
            .border_b_1()
            .border_color(theme::c(LINE))
            .bg(theme::c(CHROME))
            // Harness Dropdown Trigger
            .child(
                div()
                    .id("drawer-harness-dropdown-trigger")
                    .flex_1()
                    .min_w_0()
                    .max_w(px(280.))
                    .px_2()
                    .py_1()
                    .rounded_lg()
                    .bg(if open_popover == Some(AgentDrawerPopover::Harness) {
                        theme::c(RAISED)
                    } else {
                        theme::c(SURFACE)
                    })
                    .border_1()
                    .border_color(if open_popover == Some(AgentDrawerPopover::Harness) {
                        theme::hsla(ACCENT).opacity(0.65)
                    } else {
                        theme::hsla(LINE)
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
                    .gap_2()
                    .child(theme::harness_logo(&resolved_id, 18.0))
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
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::c(FG))
                                            .truncate()
                                            .child(resolved_name.clone()),
                                    )
                                    .child(
                                        div()
                                            .w(px(6.))
                                            .h(px(6.))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(theme::c(if is_streaming {
                                                WARN
                                            } else if active_meta.is_some() {
                                                OK
                                            } else {
                                                MUTED
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .truncate()
                                    .child(if is_streaming {
                                        "Working…".to_string()
                                    } else if let Some(ref m) = thread_model {
                                        m.clone()
                                    } else if resolved_id == self.agent_drawer.default_harness_id {
                                        "Default harness".to_string()
                                    } else {
                                        "Switch harness".to_string()
                                    }),
                            ),
                    )
                    .child(div().flex_shrink_0().child(theme::icon(
                        IconName::ChevronDown,
                        13.0,
                        MUTED,
                    ))),
            )
            // Right header controls: clean Chat/TUI switcher + New chat (no redundant Full or X!)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .flex_shrink_0()
                    .child(
                        div()
                            .p_0p5()
                            .rounded_lg()
                            .bg(theme::c(SURFACE))
                            .border_1()
                            .border_color(theme::c(LINE))
                            .flex()
                            .flex_row()
                            .gap_0p5()
                            .child(
                                Button::new("drawer-mode-chat")
                                    .with_variant(if mode == AgentDrawerMode::Chat {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Ghost
                                    })
                                    .hd_compact()
                                    .label("Chat")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.agent_drawer.mode = AgentDrawerMode::Chat;
                                        this.agent_drawer.open_popover = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("drawer-mode-tui")
                                    .with_variant(if mode == AgentDrawerMode::Tui {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Ghost
                                    })
                                    .hd_compact()
                                    .label("TUI")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.switch_agent_drawer_to_tui(window, cx);
                                    })),
                            ),
                    )
                    .when(!is_fullscreen, |d| {
                        d.child(
                            Button::new("drawer-new-chat")
                                .ghost()
                                .hd_icon()
                                .icon(Icon::new(IconName::Plus))
                                .tooltip("New conversation")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_new_agent_thread(window, cx);
                                })),
                        )
                    }),
            );

        // Main Body: Chat UI or Embedded TUI
        let body: AnyElement = match mode {
            AgentDrawerMode::Tui => self
                .render_agent_drawer_tui_body(&resolved_id, &resolved_name, &resolved_bin, cx)
                .into_any_element(),
            AgentDrawerMode::Chat => self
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
                .into_any_element(),
        };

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
            let content_max_w = if is_fullscreen { 840.0 } else { 560.0 };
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
            .top(px(52.))
            .left(px(14.))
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
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_agent_drawer_harness(id_click.clone(), window, cx);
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
        let mut message_cards: Vec<AnyElement> = Vec::with_capacity(messages.len());
        for msg in &messages {
            message_cards.push(self.render_chat_message_card(msg, cx).into_any_element());
        }

        let content_max_w = if is_fullscreen { 840.0 } else { 560.0 };

        let timeline_inner = div()
            .w_full()
            .max_w(px(content_max_w))
            .mx_auto()
            .flex()
            .flex_col()
            .gap_3p5()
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
            .children(message_cards)
            .when(is_streaming, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_1()
                        .py_1()
                        .child(Spinner::new().xsmall().color(theme::hsla(SOFT)))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::c(MUTED))
                                .child("Working…"),
                        ),
                )
            });

        let timeline = div()
            .id("agent-drawer-chat-scroll")
            .track_scroll(&self.agent_drawer.chat_scroll_handle)
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .px_4()
            .py_4()
            .child(timeline_inner);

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
                    // Right group: Model + Effort pill, Context % pill, Send/Stop round button
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("composer-model-effort-btn")
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .h(px(28.))
                                    .px_2p5()
                                    .rounded_md()
                                    .bg(if open_popover == Some(AgentDrawerPopover::ModelEffort) {
                                        theme::c(RAISED)
                                    } else {
                                        theme::c(CHROME)
                                    })
                                    .border_1()
                                    .border_color(theme::c(LINE))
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
                                            .max_w(px(120.))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::c(FG))
                                            .truncate()
                                            .child(model_display),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .child(effort.short_label()),
                                    )
                                    .child(theme::icon(IconName::ChevronDown, 12.0, MUTED)),
                            )
                            // Context Meter Pill
                            .child(
                                div()
                                    .id("composer-context-btn")
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .h(px(28.))
                                    .px_2()
                                    .rounded_md()
                                    .bg(if open_popover == Some(AgentDrawerPopover::ContextInfo) {
                                        theme::c(RAISED)
                                    } else {
                                        theme::c(CHROME)
                                    })
                                    .border_1()
                                    .border_color(theme::c(LINE))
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
                                    .child(div().w(px(7.)).h(px(7.)).rounded_full().bg(theme::c(
                                        if context_window == 0 {
                                            MUTED
                                        } else if ctx_pct >= 80 {
                                            DANGER
                                        } else if ctx_pct >= 50 {
                                            WARN
                                        } else {
                                            OK
                                        },
                                    )))
                                    .child(
                                        div()
                                            .font_family(theme::mono_font())
                                            .text_xs()
                                            .text_color(theme::c(SOFT))
                                            .child(if context_window > 0 {
                                                format!("{ctx_pct}%")
                                            } else if input_tokens > 0 {
                                                format_compact_tokens(input_tokens)
                                            } else {
                                                "--".to_string()
                                            }),
                                    ),
                            )
                            // Primary Send / Stop Button
                            .child(if is_streaming {
                                Button::new("drawer-stop-turn")
                                    .danger()
                                    .hd_icon()
                                    .icon(Icon::new(IconName::Square))
                                    .tooltip("Stop generation")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cancel_active_agent_chat_turn(cx);
                                    }))
                            } else {
                                Button::new("drawer-send-turn")
                                    .primary()
                                    .hd_icon()
                                    .disabled(!has_binary)
                                    .icon(Icon::new(IconName::ArrowUp))
                                    .tooltip("Send message")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_agent_drawer_composer(window, cx);
                                    }))
                            }),
                    ),
            );

        // Context footer strip underneath composer (exactly like Orca's bottom workspace line)
        let footer_strip = div()
            .w_full()
            .max_w(px(content_max_w))
            .mx_auto()
            .pt_1p5()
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
                    .child(theme::icon(IconName::Server, 11.0, MUTED))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::c(MUTED))
                            .truncate()
                            .child(context_label.to_string()),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(theme::mono_font())
                    .text_xs()
                    .text_color(theme::c(OK_SOFT))
                    .child("tvx broker"),
            );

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
                    .w_full()
                    .px_3p5()
                    .pb_3()
                    .pt_1()
                    .child(composer_card)
                    .child(footer_strip),
            )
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
            // Effort row (Low | Med | High | Max)
            .child(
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
                    .child(
                        div().flex().flex_row().items_center().gap_1().children(
                            [
                                AgentEffortLevel::Low,
                                AgentEffortLevel::Medium,
                                AgentEffortLevel::High,
                                AgentEffortLevel::Max,
                            ]
                            .into_iter()
                            .map(|lvl| {
                                let active = lvl == current_effort;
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
                        ),
                    ),
            )
            .into_any_element()
    }

    /// Context Window & Token Usage Popover.
    fn render_context_info_popover(
        &self,
        context_label: &str,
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
            .child(
                div()
                    .pt_1p5()
                    .border_t_1()
                    .border_color(theme::c(LINE))
                    .text_xs()
                    .text_color(theme::c(MUTED))
                    .whitespace_normal()
                    .child(format!("Target: {context_label}")),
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
                                            .text_xs()
                                            .text_color(theme::c(SOFT))
                                            .child(format!("📎 {a}"))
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
                        .child(
                            "Tip: Switch to TUI mode in the header if you need to run `/login`.",
                        ),
                ),
            AgentChatRole::Assistant => {
                let copy_text = msg.text.clone();
                let mid = msg.id.clone();
                let ts = msg.created_at.clone();
                div()
                    .group(hover_grp.clone())
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    // Compact Thinking block
                    .when(!msg.thinking.trim().is_empty(), |d| {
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
                    })
                    // Orca-style sleek tool execution rows
                    .when(!msg.tools.is_empty(), |d| {
                        d.child(div().w_full().min_w_0().flex().flex_col().gap_1().children(
                            msg.tools.iter().map(|tc| {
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
                            }),
                        ))
                    })
                    // Native GPUI Markdown Renderer with elevated Code Cards, Copy Code action, GFM tables & inline code pills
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
                                        |block, _window, _cx| {
                                            let code = block.code().to_string();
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
                                                        .on_click(move |_, _, _| {
                                                            let _ =
                                                                write_clipboard_text(code.clone());
                                                        })
                                                        .child(theme::icon(
                                                            IconName::Copy,
                                                            12.0,
                                                            SOFT,
                                                        )),
                                                )
                                        },
                                    ),
                                ),
                        )
                    })
                    // Hover-only Orca-style footer: Copy (turns into green ✓ for 1.8s) + timestamp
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

    fn render_agent_drawer_tui_body(
        &self,
        harness_id: &str,
        harness_name: &str,
        binary_path: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tui_matches = self
            .agent_drawer
            .tui
            .as_ref()
            .filter(|t| t.harness_id == harness_id);

        if let Some(tui) = tui_matches {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_3()
                        .py_1p5()
                        .bg(theme::c(SURFACE))
                        .border_b_1()
                        .border_color(theme::c(LINE))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(theme::mono_font())
                                .text_xs()
                                .text_color(theme::c(MUTED))
                                .truncate()
                                .child(format!("TUI · {}", tui.binary_path)),
                        )
                        .child(
                            Button::new("drawer-tui-restart")
                                .hd_outline()
                                .hd_compact()
                                .icon(Icon::new(IconName::RefreshCw))
                                .label("Restart")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.restart_agent_drawer_tui(window, cx);
                                })),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .child(tui.terminal.clone()),
                )
                .into_any_element()
        } else {
            let has_bin = !binary_path.is_empty();
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .p_6()
                .child(theme::harness_logo_badge(harness_id, 44.0))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::c(FG))
                        .child(format!("{harness_name} Interactive TUI")),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .text_xs()
                        .text_color(theme::c(MUTED))
                        .child("Runs the harness CLI directly inside this panel with TERMIVEX_AGENT_TOKEN & tvx injected — great for /login or interactive slash commands."),
                )
                .child(
                    Button::new("drawer-start-tui")
                        .primary()
                        .hd()
                        .disabled(!has_bin)
                        .icon(Icon::new(IconName::Terminal))
                        .label(format!("Start {harness_name} TUI"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.restart_agent_drawer_tui(window, cx);
                        })),
                )
                .into_any_element()
        }
    }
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
