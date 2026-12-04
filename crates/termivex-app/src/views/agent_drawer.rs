//! Right-side docked AI Agent Sidebar with Native Chat UI and embedded TUI mode.
//!
//! Connects directly to whichever installed harness the user selects (Claude Code,
//! Codex, OpenCode, Pi, Oh My Pi, Antigravity CLI, or custom CLI agents) using the
//! user's own accounts and Termivex's local zero-trust Agent Broker (`tvx`).

use crate::TermivexApp;
use crate::app_models::{
    AgentChatMessage, AgentChatRole, AgentChatToolCall, AgentDrawerMode, AgentDrawerTui,
};
use crate::terminal_view::TerminalView;
use crate::theme::{
    self, ACCENT, ACCENT_SOFT, CHROME, DANGER, DANGER_SOFT, FG, HdButtonExt, LINE, LINE_STRONG,
    MUTED, OK, OK_SOFT, RAISED, SOFT, SURFACE, WARN, WARN_SOFT,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::Textarea;
use gpui_kit::component::{Disableable as _, Icon};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, AppContext as _, Context, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
use termivex_core::agent::chat::{AgentChatEvent, AgentChatTurnRequest, spawn_chat_turn};
use termivex_core::agent::{ENV_AGENT_TOKEN, ENV_BROKER_ADDR};
use termivex_core::clipboard_manager::write_clipboard_text;
use uuid::Uuid;

impl TermivexApp {
    /// Open the right-side Agent Sidebar focused on a specific harness in Chat or TUI mode.
    pub fn open_agent_in_drawer(
        &mut self,
        harness_id: String,
        mode: AgentDrawerMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.agent_drawer.open = true;
        self.agent_drawer.active_harness_id = harness_id;
        self.agent_drawer.mode = mode;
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
        self.agent_drawer.active_harness_id = harness_id;
        if self.agent_drawer.mode == AgentDrawerMode::Tui {
            self.switch_agent_drawer_to_tui(window, cx);
        } else {
            cx.notify();
        }
    }

    pub fn switch_agent_drawer_to_tui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.agent_drawer.mode = AgentDrawerMode::Tui;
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

    fn resolve_active_drawer_harness_id(&self) -> String {
        let available = self.available_agent_harnesses();
        if available
            .iter()
            .any(|(id, _, _)| id == &self.agent_drawer.active_harness_id)
        {
            self.agent_drawer.active_harness_id.clone()
        } else {
            available
                .first()
                .map(|(id, _, _)| id.clone())
                .unwrap_or_else(|| self.agent_drawer.active_harness_id.clone())
        }
    }

    pub fn restart_agent_drawer_tui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Tear down previous drawer TUI session if any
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
                            "\x1b[38;5;209m● {hname} Sidebar TUI (tvx broker active)\x1b[0m\r\n"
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

    pub fn reset_active_agent_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_active_agent_chat_turn(cx);
        let hid = self.resolve_active_drawer_harness_id();
        self.agent_drawer.threads.remove(&hid);
        if self.agent_drawer.mode == AgentDrawerMode::Tui {
            self.restart_agent_drawer_tui(window, cx);
        } else {
            cx.notify();
        }
    }

    pub fn submit_agent_drawer_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.agent_drawer.composer.read(cx).value().to_string();
        let prompt = raw.trim().to_string();
        if prompt.is_empty() {
            return;
        }
        self.agent_drawer.composer.update(cx, |ta, cx| {
            ta.set_value("", window, cx);
        });
        self.send_agent_chat_prompt(prompt, cx);
    }

    pub fn cancel_active_agent_chat_turn(&mut self, cx: &mut Context<Self>) {
        if let Some(tx) = self.agent_drawer.active_cancel_tx.take() {
            let _ = tx.send(());
        }
        let hid = self.resolve_active_drawer_harness_id();
        if let Some(thread) = self.agent_drawer.threads.get_mut(&hid) {
            thread.streaming = false;
            if let Some(last) = thread.messages.last_mut() {
                last.streaming = false;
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
        let (sid, tok) = self.core.broker.create_session("Agent Sidebar Chat");
        self.agent_drawer.broker_session_id = Some(sid.clone());
        self.agent_drawer.broker_token = Some(tok.clone());
        (sid, tok)
    }

    pub fn send_agent_chat_prompt(&mut self, prompt: String, cx: &mut Context<Self>) {
        let available = self.available_agent_harnesses();
        let active_id = self.resolve_active_drawer_harness_id();
        let Some((hid, _hname, bin_path)) =
            available.into_iter().find(|(id, _, _)| id == &active_id)
        else {
            self.banner_error = Some("No installed AI agent harness found.".into());
            cx.notify();
            return;
        };

        // Cancel any previous in-flight turn before starting a new one
        if let Some(tx) = self.agent_drawer.active_cancel_tx.take() {
            let _ = tx.send(());
        }

        let (_sid, broker_token) = self.ensure_drawer_broker_token();
        let (_, system_context) = self.active_agent_context_summary();
        let cwd = self.active_local_cwd().map(PathBuf::from);

        let thread = self.agent_drawer.threads.entry(hid.clone()).or_default();
        let resume_session_id = thread.resume_session_id.clone();
        let model_snapshot = thread.model.clone();

        thread.messages.push(AgentChatMessage {
            id: Uuid::new_v4().to_string(),
            role: AgentChatRole::User,
            harness_id: hid.clone(),
            model: None,
            text: prompt.clone(),
            thinking: String::new(),
            tools: Vec::new(),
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
            streaming: true,
        });
        thread.streaming = true;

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
            cwd,
            extra_env,
            system_context: Some(system_context),
        };

        let _guard = self.rt.enter();
        let running = spawn_chat_turn(req);
        let (mut ev_rx, cancel_tx) = running.into_parts();
        self.agent_drawer.active_cancel_tx = cancel_tx;
        self.refresh_agent_broker_state(cx);

        let hid_async = hid.clone();
        let mid_async = assistant_msg_id.clone();
        cx.spawn(async move |this, cx| {
            while let Some(ev) = ev_rx.recv().await {
                let res = this.update(cx, |this, cx| {
                    this.apply_agent_chat_event(&hid_async, &mid_async, ev);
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
        harness_id: &str,
        assistant_msg_id: &str,
        event: AgentChatEvent,
    ) {
        let Some(thread) = self.agent_drawer.threads.get_mut(harness_id) else {
            return;
        };
        let msg = thread
            .messages
            .iter_mut()
            .rev()
            .find(|m| m.id == assistant_msg_id);

        match event {
            AgentChatEvent::SessionId(sid) => {
                thread.resume_session_id = Some(sid);
            }
            AgentChatEvent::Model(m) => {
                thread.model = Some(m.clone());
                if let Some(am) = msg {
                    am.model = Some(m);
                }
            }
            AgentChatEvent::TextDelta(delta) => {
                if let Some(am) = msg {
                    am.text.push_str(&delta);
                }
            }
            AgentChatEvent::ReplaceText(full) => {
                if let Some(am) = msg {
                    am.text = full;
                }
            }
            AgentChatEvent::ThinkingDelta(th) => {
                if let Some(am) = msg {
                    am.thinking.push_str(&th);
                }
            }
            AgentChatEvent::ToolStart { id, name, summary } => {
                if let Some(am) = msg {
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
                if let Some(am) = msg {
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
                thread.messages.push(AgentChatMessage {
                    id: Uuid::new_v4().to_string(),
                    role: AgentChatRole::Error,
                    harness_id: harness_id.to_string(),
                    model: None,
                    text: err_text,
                    thinking: String::new(),
                    tools: Vec::new(),
                    streaming: false,
                });
            }
            AgentChatEvent::Done { .. } => {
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

    /// Short human-readable context label for the currently active workspace/SSH tab.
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
                "You are running inside Termivex's right-side AI Agent Sidebar.\n\
                 Active terminal context: {label}{cwd_note}.\n\
                 Termivex's local Agent Broker is active (`TERMIVEX_AGENT_TOKEN` & `TERMIVEX_BROKER_ADDR` are set in your environment).\n\
                 Use the `tvx` CLI to interact safely with allowed SSH hosts (never ask the user for SSH passwords or keys):\n\
                 - `tvx hosts` — list Vault hosts the user granted you access to\n\
                 - `tvx status <host>` — check CPU/RAM/disk/load metrics\n\
                 - `tvx run <host> <cmd>` — execute a command (Risk Guard & user approval apply)\n\
                 - `tvx read <host> <path>` — read a remote file\n\
                 - `tvx docker <host>` — list Docker/Podman containers\n\
                 - `tvx propose-edit <host> <path> --content <text>` — propose a diff-reviewed file edit\n\
                 Keep answers concise, practical, and formatted cleanly."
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
            "You are running inside Termivex's right-side AI Agent Sidebar.\n\
             {allowed_count} Vault host(s) currently have agent access enabled.\n\
             Termivex's local Agent Broker is active (`TERMIVEX_AGENT_TOKEN` & `TERMIVEX_BROKER_ADDR` are set in your environment).\n\
             Use the `tvx` CLI (`tvx hosts`, `tvx status <host>`, `tvx run <host> <cmd>`, `tvx read <host> <path>`, `tvx docker <host>`, `tvx propose-edit <host> <path>`) to inspect and manage allowed hosts.\n\
             Keep answers concise and clear."
        );
        (label, system)
    }

    pub fn render_agent_drawer(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let width = if self.agent_drawer.wide { 580.0 } else { 440.0 };
        let available = self.available_agent_harnesses();
        let active_id = self.agent_drawer.active_harness_id.clone();

        let active_meta = available
            .iter()
            .find(|(id, _, _)| id == &active_id)
            .cloned()
            .or_else(|| available.first().cloned());

        let (resolved_id, resolved_name, resolved_bin) = active_meta.clone().unwrap_or_else(|| {
            (
                active_id.clone(),
                "No Agent Installed".into(),
                String::new(),
            )
        });

        let thread = self.agent_drawer.threads.get(&resolved_id);
        let is_streaming = thread.is_some_and(|t| t.streaming);
        let model_label = thread.and_then(|t| t.model.clone());
        let session_short = thread
            .and_then(|t| t.resume_session_id.as_deref())
            .map(|s| {
                let short: String = s.chars().take(10).collect();
                short
            });
        let messages: Vec<AgentChatMessage> =
            thread.map(|t| t.messages.clone()).unwrap_or_default();

        let mode = self.agent_drawer.mode;
        let (context_label, _) = self.active_agent_context_summary();
        let brand_hex = theme::harness_brand_color(&resolved_id);

        // Header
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
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2p5()
                    .child(theme::harness_logo_badge(&resolved_id, 30.0))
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
                                            .text_sm()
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
                                        "Streaming response…".to_string()
                                    } else if let Some(ref m) = model_label {
                                        m.clone()
                                    } else if let Some(ref sid) = session_short {
                                        format!("Session {sid}…")
                                    } else if active_meta.is_some() {
                                        "Ready · Local harness".to_string()
                                    } else {
                                        "Install a harness in Agents Hub".to_string()
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .flex_shrink_0()
                    .child(
                        // Segmented Chat / TUI switcher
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
                    .child(
                        Button::new("drawer-new-chat")
                            .ghost()
                            .hd_icon()
                            .icon(Icon::new(IconName::Plus))
                            .tooltip("New conversation")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.reset_active_agent_conversation(window, cx);
                            })),
                    )
                    .child(
                        Button::new("drawer-width")
                            .ghost()
                            .hd_icon()
                            .icon(Icon::new(IconName::ArrowLeftRight))
                            .tooltip(if self.agent_drawer.wide {
                                "Compact width"
                            } else {
                                "Wide view"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.agent_drawer.wide = !this.agent_drawer.wide;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("drawer-close")
                            .ghost()
                            .hd_icon()
                            .icon(Icon::new(IconName::X))
                            .tooltip("Close Agent Sidebar")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.agent_drawer.open = false;
                                cx.notify();
                            })),
                    ),
            );

        // Harness Switcher Strip (with vector brand logos)
        let switcher = div()
            .flex()
            .flex_row()
            .items_center()
            .flex_wrap()
            .gap_1p5()
            .px_3p5()
            .py_2()
            .border_b_1()
            .border_color(theme::c(LINE))
            .bg(theme::c(SURFACE))
            .when(available.is_empty(), |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::c(MUTED))
                                .child("No CLI agent detected yet."),
                        )
                        .child(
                            Button::new("drawer-open-hub")
                                .primary()
                                .hd_compact()
                                .label("Open Agent Hub")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.active_tab_id = None;
                                    this.active_section = crate::app_models::NavSection::Agents;
                                    this.agents_sub_tab = crate::app_models::AgentsSubTab::Hub;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .children(available.iter().map(|(hid, hname, _)| {
                let selected = hid == &resolved_id;
                let id_for_click = hid.clone();
                let short_name = match hid.as_str() {
                    "claude-code" => "Claude",
                    "codex" => "Codex",
                    "opencode" => "OpenCode",
                    "pi" => "Pi",
                    "omp" => "omp",
                    "antigravity-cli" => "Antigravity",
                    _ => hname.as_str(),
                };
                let bcolor = theme::harness_brand_color(hid);
                div()
                    .id(SharedString::from(format!("drawer-sw-{hid}")))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1p5()
                    .h(px(26.))
                    .px_2()
                    .rounded_md()
                    .border_1()
                    .border_color(if selected {
                        theme::hsla(bcolor).opacity(0.65)
                    } else {
                        theme::hsla(LINE)
                    })
                    .bg(if selected {
                        theme::hsla(bcolor).opacity(0.16)
                    } else {
                        theme::hsla(CHROME)
                    })
                    .text_xs()
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if selected {
                        theme::c(FG)
                    } else {
                        theme::c(SOFT)
                    })
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::c(RAISED)).text_color(theme::c(FG)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_agent_drawer_harness(id_for_click.clone(), window, cx);
                    }))
                    .child(theme::harness_logo(hid, 13.0))
                    .child(short_name.to_string())
            }));

        // Context + Broker Bar
        let context_bar = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .px_3p5()
            .py_1p5()
            .border_b_1()
            .border_color(theme::c(LINE))
            .bg(theme::c(CHROME))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(theme::icon(IconName::Server, 12.0, MUTED)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme::c(MUTED))
                            .truncate()
                            .child(context_label),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .bg(theme::hsla(OK).opacity(0.12))
                    .border_1()
                    .border_color(theme::hsla(OK).opacity(0.28))
                    .text_xs()
                    .text_color(theme::c(OK_SOFT))
                    .child("tvx broker"),
            );

        // Main Body: Chat UI or Embedded TUI
        let body: AnyElement = match mode {
            AgentDrawerMode::Tui => self
                .render_agent_drawer_tui_body(&resolved_id, &resolved_name, &resolved_bin, cx)
                .into_any_element(),
            AgentDrawerMode::Chat => self
                .render_agent_drawer_chat_body(
                    &resolved_id,
                    &resolved_name,
                    active_meta.is_some(),
                    is_streaming,
                    brand_hex,
                    messages,
                    cx,
                )
                .into_any_element(),
        };

        div()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(theme::c(CHROME))
            .border_l_1()
            .border_color(theme::c(LINE))
            .overflow_hidden()
            .child(header)
            .child(switcher)
            .child(context_bar)
            .child(body)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_agent_drawer_chat_body(
        &self,
        harness_id: &str,
        harness_name: &str,
        has_binary: bool,
        is_streaming: bool,
        brand_hex: u32,
        messages: Vec<AgentChatMessage>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut message_cards: Vec<AnyElement> = Vec::with_capacity(messages.len());
        for msg in &messages {
            message_cards.push(self.render_chat_message_card(msg, cx).into_any_element());
        }

        let timeline = div()
            .id("agent-drawer-chat-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .px_3p5()
            .py_3p5()
            .flex()
            .flex_col()
            .gap_3()
            .when(messages.is_empty(), |d| {
                let quick_prompts = [
                    ("List allowed SSH hosts", "Run `tvx hosts` and summarize which SSH servers I granted you access to."),
                    ("Check server health", "Check CPU, RAM, disk, and load on my allowed hosts using `tvx hosts` and `tvx status`."),
                    ("Inspect Docker containers", "List running Docker/Podman containers on my active or allowed host using `tvx docker`."),
                ];
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_3()
                        .py_6()
                        .px_2()
                        .child(theme::harness_logo_badge(harness_id, 46.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .text_sm()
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
                                        .child("Connected via your local CLI account & Termivex Agent Broker. Risky SSH commands still require your explicit approval."),
                                ),
                        )
                        .when(has_binary, |box_d| {
                            box_d.child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .pt_2()
                                    .children(quick_prompts.into_iter().enumerate().map(
                                        |(idx, (label, prompt))| {
                                            let p_owned = prompt.to_string();
                                            div()
                                                .id(SharedString::from(format!(
                                                    "drawer-qp-{idx}"
                                                )))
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
                                                        .border_color(theme::hsla(brand_hex).opacity(0.5))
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
            .children(message_cards);

        // Composer Box (bottom)
        let composer = div()
            .p_3()
            .border_t_1()
            .border_color(theme::c(LINE))
            .bg(theme::c(SURFACE))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .w_full()
                    .p_2()
                    .rounded_lg()
                    .bg(theme::c(CHROME))
                    .border_1()
                    .border_color(theme::c(LINE_STRONG))
                    .child(
                        Textarea::new(&self.agent_drawer.composer)
                            .appearance(false)
                            .w_full()
                            .h(px(64.)),
                    ),
            )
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
                            .text_xs()
                            .text_color(theme::c(MUTED))
                            .truncate()
                            .child(if is_streaming {
                                "Agent is running… Ctrl+Shift+K kills all"
                            } else {
                                "Uses your local harness · Switch to TUI for /login"
                            }),
                    )
                    .child(if is_streaming {
                        Button::new("drawer-stop-turn")
                            .danger()
                            .hd_compact()
                            .icon(Icon::new(IconName::Square))
                            .label("Stop")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cancel_active_agent_chat_turn(cx);
                            }))
                    } else {
                        Button::new("drawer-send-turn")
                            .primary()
                            .hd_compact()
                            .disabled(!has_binary)
                            .icon(Icon::new(IconName::ArrowUp))
                            .label("Send")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_agent_drawer_composer(window, cx);
                            }))
                    }),
            );

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(timeline)
            .child(composer)
    }

    fn render_chat_message_card(
        &self,
        msg: &AgentChatMessage,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        match msg.role {
            AgentChatRole::User => div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .justify_end()
                .child(
                    div()
                        .max_w(px(360.))
                        .min_w_0()
                        .px_3()
                        .py_2()
                        .rounded_xl()
                        .bg(theme::hsla(ACCENT).opacity(0.16))
                        .border_1()
                        .border_color(theme::hsla(ACCENT).opacity(0.38))
                        .text_xs()
                        .text_color(theme::c(FG))
                        .whitespace_normal()
                        .child(msg.text.clone()),
                ),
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
                        .child("Tip: If you need to sign in first, switch to TUI mode above to complete login."),
                ),
            AgentChatRole::Assistant => {
                let copy_text = msg.text.clone();
                let mid = msg.id.clone();
                div()
                    .w_full()
                    .min_w_0()
                    .p_3()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .flex()
                    .flex_col()
                    .gap_2()
                    // Assistant Header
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
                                    .child(theme::harness_logo(&msg.harness_id, 14.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::c(FG))
                                            .truncate()
                                            .child(
                                                msg.model
                                                    .clone()
                                                    .unwrap_or_else(|| msg.harness_id.clone()),
                                            ),
                                    )
                                    .when(msg.streaming, |d| {
                                        d.child(
                                            div()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(theme::hsla(WARN).opacity(0.16))
                                                .text_xs()
                                                .text_color(theme::c(WARN_SOFT))
                                                .child("streaming…"),
                                        )
                                    }),
                            )
                            .when(!msg.text.is_empty(), |d| {
                                d.child(
                                    Button::new(SharedString::from(format!("copy-msg-{mid}")))
                                        .ghost()
                                        .hd_icon()
                                        .icon(Icon::new(IconName::Copy))
                                        .tooltip("Copy response")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let _ = write_clipboard_text(copy_text.clone());
                                            this.banner_info =
                                                Some("Agent response copied to clipboard.".into());
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                    // Compact Thinking note (if any)
                    .when(!msg.thinking.trim().is_empty(), |d| {
                        let preview: String = msg.thinking.trim().chars().take(240).collect();
                        d.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .bg(theme::c(CHROME))
                                .border_1()
                                .border_color(theme::c(LINE))
                                .text_xs()
                                .text_color(theme::c(MUTED))
                                .whitespace_normal()
                                .child(format!("Reasoning: {preview}")),
                        )
                    })
                    // Structured Tool Calls
                    .when(!msg.tools.is_empty(), |d| {
                        d.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .children(msg.tools.iter().map(|tc| {
                                    let (status_lbl, status_col) = if tc.running {
                                        ("Running", WARN_SOFT)
                                    } else if tc.is_error {
                                        ("Error", DANGER_SOFT)
                                    } else {
                                        ("Done", OK_SOFT)
                                    };
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(theme::c(CHROME))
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
                                                                ACCENT_SOFT,
                                                            ),
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(theme::c(FG))
                                                                .truncate()
                                                                .child(tc.name.clone()),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_xs()
                                                        .text_color(theme::c(status_col))
                                                        .child(status_lbl),
                                                ),
                                        )
                                        .when(!tc.summary.is_empty(), |td| {
                                            td.child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .font_family(theme::mono_font())
                                                    .text_xs()
                                                    .text_color(theme::c(SOFT))
                                                    .child(tc.summary.clone()),
                                            )
                                        })
                                        .when(!tc.output_preview.is_empty(), |td| {
                                            td.child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .font_family(theme::mono_font())
                                                    .text_xs()
                                                    .text_color(theme::c(MUTED))
                                                    .child(tc.output_preview.clone()),
                                            )
                                        })
                                })),
                        )
                    })
                    // Main Assistant Response Text
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_xs()
                            .text_color(theme::c(FG))
                            .child(if msg.text.is_empty() && msg.streaming {
                                "Thinking…".to_string()
                            } else {
                                msg.text.clone()
                            }),
                    )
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
                        .child("Runs the harness CLI directly inside this right sidebar with TERMIVEX_AGENT_TOKEN & tvx injected — great for /login or interactive slash commands."),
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
