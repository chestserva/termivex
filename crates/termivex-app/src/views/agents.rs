//! Unified `Agents` view:
//! - Sub-tab 1: **Agent Hub** (harness detection, prerequisites, conflicts, guided install/update/uninstall, custom agents)
//! - Sub-tab 2: **Host Permissions** (per-host & bulk-by-tag access matrix, production capped at Ask)
//! - Sub-tab 3: **Sessions & Audit** (active session tokens, encrypted audit log viewer + JSON export)

use crate::TermivexApp;
use crate::app_models::{
    ActiveModal, AgentInstallGuideModal, AgentsSubTab, CustomAgentFormModal, InstallGuideMode,
};
use crate::theme::{
    self, ACCENT, ACCENT_SOFT, CANVAS, CHROME, DANGER, DANGER_SOFT, FAINT, FG, HdButtonExt as _,
    INFO_SOFT, LINE, MUTED, OK, OK_SOFT, SOFT, SURFACE, WARN, WARN_SOFT,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Disableable as _, Icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use termivex_core::agent::chat::AgentPermissionMode;
use termivex_core::agent::{
    AgentAccessLevel, DetectedHarness, HarnessInstallStatus, detect_agent_hub, fetch_acp_registry,
    fetch_install_script_preview,
};
use termivex_core::clipboard_manager::write_clipboard_text;
use termivex_core::pane_tree::has_production_tag;

impl TermivexApp {
    pub fn refresh_agent_broker_state(&mut self, cx: &mut Context<Self>) {
        self.agent_sessions = self.core.broker.list_sessions();
        self.agent_audit_entries = self.core.db.list_agent_audit(100, None).unwrap_or_default();
        self.custom_agents = self.core.db.list_custom_agents().unwrap_or_default();
        cx.notify();
    }

    pub fn refresh_agent_hub(&mut self, cx: &mut Context<Self>) {
        self.agent_hub_scanning = true;
        cx.notify();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let report = rt.spawn_blocking(detect_agent_hub).await;
            if let Ok(rep) = report {
                let _ = this.update(cx, |this, cx| {
                    this.agent_hub_report = rep;
                    this.agent_hub_scanning = false;
                    let avail = this.available_agent_harnesses();
                    // Keep saved default harness if installed; otherwise fall back to first installed
                    if !avail
                        .iter()
                        .any(|(id, _, _)| id == &this.agent_drawer.default_harness_id)
                        && let Some((first_id, _, _)) = avail.first()
                    {
                        this.agent_drawer.default_harness_id = first_id.clone();
                    }
                    if !avail
                        .iter()
                        .any(|(id, _, _)| id == &this.agent_drawer.active_harness_id)
                    {
                        this.agent_drawer.active_harness_id =
                            this.agent_drawer.default_harness_id.clone();
                    }
                    let prefetch_id = this.agent_drawer.active_harness_id.clone();
                    this.ensure_harness_models_loaded(&prefetch_id, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn open_agent_install_guide(
        &mut self,
        harness_id: String,
        mode: InstallGuideMode,
        cx: &mut Context<Self>,
    ) {
        let default_method = self
            .agent_hub_report
            .harnesses
            .iter()
            .find(|h| h.spec.id == harness_id)
            .and_then(|h| {
                // Prefer matching detected method for update/uninstall
                if mode != InstallGuideMode::Install
                    && let Some(det) = h.detected_method.as_deref()
                    && let Some(m) = h
                        .supported_methods
                        .iter()
                        .find(|m| m.id.contains(det) || det.contains(&m.id))
                {
                    return Some(m.id.clone());
                }
                h.supported_methods
                    .first()
                    .or_else(|| h.spec.install_methods.first())
                    .map(|m| m.id.clone())
            })
            .unwrap_or_default();

        self.modal = Some(ActiveModal::AgentInstallGuide(Box::new(
            AgentInstallGuideModal {
                harness_id,
                mode,
                selected_method_id: default_method,
                script_preview: None,
                script_loading: false,
                script_error: None,
            },
        )));
        cx.notify();
    }

    pub fn fetch_guide_script_preview(&mut self, url: String, cx: &mut Context<Self>) {
        if let Some(ActiveModal::AgentInstallGuide(ref mut g)) = self.modal {
            g.script_loading = true;
            g.script_error = None;
            g.script_preview = None;
        }
        cx.notify();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { fetch_install_script_preview(&url).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(ActiveModal::AgentInstallGuide(ref mut g)) = this.modal {
                    g.script_loading = false;
                    match res {
                        Ok(Ok(body)) => g.script_preview = Some(body),
                        Ok(Err(e)) => g.script_error = Some(e.to_string()),
                        Err(e) => g.script_error = Some(e.to_string()),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_custom_agent_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = Some(ActiveModal::CustomAgentForm(CustomAgentFormModal {
            name: cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Aider / My Agent")),
            binary_path: cx.new(|cx| {
                InputState::new(window, cx).placeholder("e.g. /usr/local/bin/my-agent or aider")
            }),
            adapter: "cli".into(),
            context_file: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("AGENTS.md")
                    .default_value("AGENTS.md")
            }),
        }));
        cx.notify();
    }

    pub fn trigger_agent_kill_switch(&mut self, cx: &mut Context<Self>) {
        let revoked = self.core.broker.kill_switch();
        self.cancel_active_agent_chat_turn(cx);
        self.agent_drawer.broker_session_id = None;
        self.agent_drawer.broker_token = None;
        if matches!(self.modal, Some(ActiveModal::AgentApproval(_))) {
            self.modal = None;
        }
        self.pending_agent_approvals.clear();
        self.refresh_agent_broker_state(cx);
        self.banner_info = Some(format!(
            "Kill Switch activated: revoked {revoked} active agent session(s) and cancelled in-flight operations."
        ));
        cx.notify();
    }

    pub fn refresh_acp_registry(&mut self, cx: &mut Context<Self>) {
        if self.acp_registry_loading {
            return;
        }
        self.acp_registry_loading = true;
        self.acp_registry_error = None;
        let rt = self.rt.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = rt.spawn(async { fetch_acp_registry().await }).await;
            let _ = this.update(cx, |this, cx| {
                this.acp_registry_loading = false;
                match res {
                    Ok(Ok(agents)) => {
                        this.acp_registry_agents = agents;
                    }
                    Ok(Err(e)) => {
                        this.acp_registry_error = Some(e);
                    }
                    Err(e) => {
                        this.acp_registry_error = Some(format!("Task failed: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn render_agents_view(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active_sessions = self.core.broker.active_session_count();
        let installed_count = self
            .agent_hub_report
            .harnesses
            .iter()
            .filter(|h| {
                matches!(
                    h.status,
                    HarnessInstallStatus::Installed | HarnessInstallStatus::Conflict
                )
            })
            .count();
        let total_harnesses = self.agent_hub_report.harnesses.len();
        let visible_hosts = self
            .hosts
            .iter()
            .filter(|h| AgentAccessLevel::parse(&h.agent_access).is_visible())
            .count();
        let sub_tab = self.agents_sub_tab;

        div()
            .flex_1()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::c(CANVAS))
            .overflow_hidden()
            // Page Header
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_5()
                    .py_3p5()
                    .border_b_1()
                    .border_color(theme::c(LINE))
                    .child(theme::page_title(
                        IconName::Bot,
                        "Agents",
                        "Detect & guide-install CLI coding agents — Termivex holds all SSH keys & credentials.",
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("ag-open-fullscreen-chat")
                                    .primary()
                                    .hd()
                                    .icon(Icon::new(IconName::Bot))
                                    .label("Agents Mode")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_agents_fullscreen_mode(cx);
                                    })),
                            )
                            .child(
                                Button::new("ag-open-test-shell")
                                    .hd_surface()
                                    .hd()
                                    .icon(Icon::new(IconName::Terminal))
                                    .label("Test Shell")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_agent_test_shell_tab(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("ag-add-custom")
                                    .hd_surface()
                                    .hd()
                                    .icon(Icon::new(IconName::Plus))
                                    .label("Custom Agent")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_custom_agent_modal(window, cx);
                                    })),
                            )
                            .when(active_sessions > 0, |d| {
                                d.child(
                                    Button::new("ag-kill-switch-hdr")
                                        .danger()
                                        .hd()
                                        .icon(Icon::new(IconName::OctagonX))
                                        .label(format!("Kill Switch ({active_sessions})"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.trigger_agent_kill_switch(cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("ag-recheck-btn")
                                    .hd_outline()
                                    .hd()
                                    .icon(Icon::new(IconName::RefreshCw))
                                    .label(if self.agent_hub_scanning {
                                        "Checking…"
                                    } else {
                                        "Re-check"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_agent_hub(cx);
                                        this.refresh_agent_broker_state(cx);
                                    })),
                            ),
                    ),
            )
            // Standard Segmented Sub-Tab Bar
            .child(
                div()
                    .px_6()
                    .py_3()
                    .border_b_1()
                    .border_color(theme::c(LINE))
                    .bg(theme::c(CHROME))
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .p_1()
                            .rounded_lg()
                            .bg(theme::c(CANVAS))
                            .border_1()
                            .border_color(theme::c(LINE))
                            .flex()
                            .flex_row()
                            .gap_1()
                            .child(
                                Button::new("ag-tab-hub")
                                    .with_variant(if sub_tab == AgentsSubTab::Hub {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Ghost
                                    })
                                    .hd_compact()
                                    .icon(Icon::new(IconName::Bot))
                                    .label(format!("Agent Hub ({installed_count}/{total_harnesses})"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.agents_sub_tab = AgentsSubTab::Hub;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ag-tab-perms")
                                    .with_variant(if sub_tab == AgentsSubTab::Permissions {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Ghost
                                    })
                                    .hd_compact()
                                    .icon(Icon::new(IconName::ShieldCheck))
                                    .label(format!(
                                        "Host Permissions ({visible_hosts}/{})",
                                        self.hosts.len()
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.agents_sub_tab = AgentsSubTab::Permissions;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ag-tab-audit")
                                    .with_variant(if sub_tab == AgentsSubTab::Audit {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Ghost
                                    })
                                    .hd_compact()
                                    .icon(Icon::new(IconName::ScrollText))
                                    .label(format!(
                                        "Sessions & Audit ({})",
                                        self.agent_audit_entries.len()
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.agents_sub_tab = AgentsSubTab::Audit;
                                        this.refresh_agent_broker_state(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_family(theme::mono_font())
                            .text_color(theme::c(MUTED))
                            .child(format!(
                                "OS: {} · Kill Switch: Ctrl+Shift+K",
                                self.agent_hub_report.os
                            )),
                    ),
            )
            // Scrollable Sub-Tab Content
            .child(
                div()
                    .id("agents-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_6()
                    .child(match sub_tab {
                        AgentsSubTab::Hub => self.render_agent_hub_tab(cx).into_any_element(),
                        AgentsSubTab::Permissions => {
                            self.render_agent_permissions_tab(cx).into_any_element()
                        }
                        AgentsSubTab::Audit => self.render_agent_audit_tab(cx).into_any_element(),
                    }),
            )
    }

    fn render_agent_hub_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let default_hid = self.resolve_default_harness_id();
        let default_name = self.harness_display_name(&default_hid);
        let default_perm = self.agent_drawer.permission_mode;

        div()
            .flex()
            .flex_col()
            .gap_5()
            // Default Agent Harness & Default Permission Settings Card
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .p_4()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(theme::harness_logo_badge(&default_hid, 38.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(FG))
                                                    .child(format!("Default Agent: {default_name}")),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(theme::hsla(ACCENT).opacity(0.18))
                                                    .text_xs()
                                                    .text_color(theme::c(ACCENT_SOFT))
                                                    .child("Auto-selected"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .child("Opening the Right Agent Sidebar (Ctrl+Shift+A) or Full-Screen Agents Mode automatically starts on this default harness."),
                                    ),
                            ),
                    )
                    // Default Permission Mode Segmented Control
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child("Default permission:"),
                            )
                            .child(
                                div()
                                    .p_0p5()
                                    .rounded_lg()
                                    .bg(theme::c(CHROME))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .flex()
                                    .flex_row()
                                    .gap_0p5()
                                    .children(
                                        [
                                            AgentPermissionMode::Ask,
                                            AgentPermissionMode::AcceptEdits,
                                            AgentPermissionMode::FullAccess,
                                        ]
                                        .into_iter()
                                        .map(|pm| {
                                            let active = pm == default_perm;
                                            Button::new(SharedString::from(format!(
                                                "hub-def-perm-{}",
                                                pm.as_str()
                                            )))
                                            .with_variant(if active {
                                                if pm == AgentPermissionMode::FullAccess {
                                                    ButtonVariant::Warning
                                                } else {
                                                    ButtonVariant::Primary
                                                }
                                            } else {
                                                ButtonVariant::Ghost
                                            })
                                            .hd_compact()
                                            .label(pm.label())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.set_agent_permission_mode(pm, cx);
                                            }))
                                        }),
                                    ),
                            ),
                    ),
            )
            // Zero-trust guarantee banner
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px_4()
                    .py_3()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap_2p5()
                    .child(div().flex_shrink_0().mt_0p5().child(theme::icon(
                        IconName::ShieldCheck,
                        16.0,
                        OK_SOFT,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_xs()
                            .text_color(theme::c(SOFT))
                            .child("Termivex ships no LLM, no API keys, and no bundled agent binaries. Installs are never silent — Termivex guides prerequisites, shows exact commands, and waits for you to review & press Enter."),
                    ),
            )
            // 2-column grid of supported harnesses
            .child({
                let mut cards = Vec::with_capacity(self.agent_hub_report.harnesses.len());
                for h in &self.agent_hub_report.harnesses {
                    cards.push(self.render_harness_card(h, cx).into_any_element());
                }
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_3p5()
                    .w_full()
                    .children(cards)
            })
            // Custom CLI Agents section
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2p5()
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
                                    .child(format!(
                                        "Custom CLI Agents ({})",
                                        self.custom_agents.len()
                                    )),
                            )
                            .child(
                                Button::new("ag-custom-add-inline")
                                    .hd_outline()
                                    .hd_compact()
                                    .icon(Icon::new(IconName::Plus))
                                    .label("Register Custom Agent")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_custom_agent_modal(window, cx);
                                    })),
                            ),
                    )
                    .when(self.custom_agents.is_empty(), |d| {
                        d.child(
                            div()
                                .p_4()
                                .rounded_xl()
                                .bg(theme::c(SURFACE))
                                .border_1()
                                .border_color(theme::c(LINE))
                                .text_xs()
                                .text_color(theme::c(MUTED))
                                .child("Register any other CLI agent by binary path, choosing the `cli` (tvx) or `mcp` adapter and context file name."),
                        )
                    })
                    .children(self.custom_agents.iter().map(|ca| {
                        let del_id = ca.id.clone();
                        let bin_launch = ca.binary_path.clone();
                        let name_launch = ca.name.clone();
                        div()
                            .px_4()
                            .py_3()
                            .rounded_xl()
                            .bg(theme::c(SURFACE))
                            .border_1()
                            .border_color(theme::c(LINE))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(FG))
                                                    .child(ca.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(theme::c(CHROME))
                                                    .font_family(theme::mono_font())
                                                    .text_xs()
                                                    .text_color(theme::c(ACCENT_SOFT))
                                                    .child(ca.adapter.to_uppercase()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_family(theme::mono_font())
                                            .text_color(theme::c(MUTED))
                                            .truncate()
                                            .child(format!(
                                                "{} · context: {}",
                                                ca.binary_path, ca.context_file
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "ca-launch-{}",
                                            ca.id
                                        )))
                                        .primary()
                                        .hd_compact()
                                        .icon(Icon::new(IconName::Bot))
                                        .label("Open Chat")
                                        .on_click({
                                            let cid = format!("custom:{}", ca.id);
                                            cx.listener(move |this, _, _, cx| {
                                                let _ = (&name_launch, &bin_launch);
                                                this.open_agent_in_drawer(cid.clone(), cx);
                                            })
                                        }),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "ca-del-{}",
                                            ca.id
                                        )))
                                        .hd_outline()
                                        .hd_icon()
                                        .icon(Icon::new(IconName::Trash))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let _ = this.core.db.delete_custom_agent(&del_id);
                                            this.refresh_agent_broker_state(cx);
                                        })),
                                    ),
                            )
                    })),
            )
            // Official ACP Registry Discovery Section (`cdn.agentclientprotocol.com`)
            .child(self.render_acp_registry_section(cx))
    }

    fn render_acp_registry_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let q = self
            .acp_registry_search
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let filtered: Vec<_> = self
            .acp_registry_agents
            .iter()
            .filter(|a| {
                q.is_empty()
                    || a.name.to_ascii_lowercase().contains(&q)
                    || a.id.to_ascii_lowercase().contains(&q)
                    || a.description.to_ascii_lowercase().contains(&q)
            })
            .take(18)
            .cloned()
            .collect();

        div()
            .w_full()
            .mt_4()
            .pt_4()
            .border_t_1()
            .border_color(theme::c(LINE))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(FG))
                                    .child(format!(
                                        "ACP Registry ({})",
                                        self.acp_registry_agents.len()
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child("Browse community & vendor ACP agents from cdn.agentclientprotocol.com (SHA-256 verified manifests)."),
                            ),
                    )
                    .child(
                        Button::new("acp-reg-fetch")
                            .hd_outline()
                            .hd_compact()
                            .icon(Icon::new(IconName::RefreshCw))
                            .label(if self.acp_registry_loading {
                                "Loading…"
                            } else if self.acp_registry_agents.is_empty() {
                                "Browse ACP Registry"
                            } else {
                                "Refresh"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_acp_registry(cx);
                            })),
                    ),
            )
            .when_some(self.acp_registry_error.clone(), |d, err| {
                d.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(theme::hsla(DANGER).opacity(0.12))
                        .border_1()
                        .border_color(theme::hsla(DANGER).opacity(0.35))
                        .text_xs()
                        .text_color(theme::c(DANGER_SOFT))
                        .child(err),
                )
            })
            .when(!self.acp_registry_agents.is_empty(), |d| {
                d.child(
                    div()
                        .max_w(px(360.))
                        .child(Input::new(&self.acp_registry_search).cleanable(true)),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .children(filtered.into_iter().map(|agent| {
                            let copy_cmd = agent
                                .install_hint
                                .clone()
                                .or_else(|| agent.binary_cmd.clone())
                                .unwrap_or_default();
                            let id_copy = agent.id.clone();
                            let name_copy = agent.name.clone();
                            let ver = agent.version.clone();
                            let lic = agent.license.clone().unwrap_or_default();
                            div()
                                .w_full()
                                .px_3()
                                .py_2p5()
                                .rounded_lg()
                                .bg(theme::c(SURFACE))
                                .border_1()
                                .border_color(theme::c(LINE))
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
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
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme::c(FG))
                                                        .child(agent.name.clone()),
                                                )
                                                .when(!ver.is_empty(), |r| {
                                                    r.child(
                                                        div()
                                                            .font_family(theme::mono_font())
                                                            .text_xs()
                                                            .text_color(theme::c(MUTED))
                                                            .child(format!("v{ver}")),
                                                    )
                                                })
                                                .when(!lic.is_empty(), |r| {
                                                    r.child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded_sm()
                                                            .bg(theme::c(CHROME))
                                                            .text_xs()
                                                            .text_color(theme::c(SOFT))
                                                            .child(lic),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::c(MUTED))
                                                .truncate()
                                                .child(agent.description.clone()),
                                        ),
                                )
                                .when(!copy_cmd.is_empty(), |r| {
                                    r.child(
                                        Button::new(SharedString::from(format!(
                                            "acp-copy-{id_copy}"
                                        )))
                                        .hd_outline()
                                        .hd_compact()
                                        .icon(Icon::new(IconName::Copy))
                                        .label("Copy Install")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let _ = termivex_core::clipboard_manager::write_clipboard_text(
                                                copy_cmd.clone(),
                                            );
                                            this.banner_info = Some(format!(
                                                "Copied install command for {name_copy}."
                                            ));
                                            cx.notify();
                                        })),
                                    )
                                })
                        })),
                )
            })
    }

    fn render_harness_card(&self, h: &DetectedHarness, cx: &mut Context<Self>) -> impl IntoElement {
        let (status_label, status_bg, status_fg) = match h.status {
            HarnessInstallStatus::Installed => (
                match &h.version {
                    Some(v) => format!("Installed v{v}"),
                    None => "Installed".into(),
                },
                OK,
                OK_SOFT,
            ),
            HarnessInstallStatus::Conflict => ("Conflict".into(), DANGER, DANGER_SOFT),
            HarnessInstallStatus::PrerequisiteMissing => {
                ("Prerequisite Missing".into(), WARN, WARN_SOFT)
            }
            HarnessInstallStatus::NotInstalled => ("Not Installed".into(), LINE, MUTED),
        };
        let is_installed = matches!(
            h.status,
            HarnessInstallStatus::Installed | HarnessInstallStatus::Conflict
        );
        let auth_text = if !h.set_auth_env_vars.is_empty() {
            format!("Env set: {}", h.set_auth_env_vars.join(", "))
        } else {
            "Auth: Unknown — log in when you first open it.".into()
        };

        let id_guide = h.spec.id.clone();
        let id_update = h.spec.id.clone();
        let id_uninst = h.spec.id.clone();
        let id_chat = h.spec.id.clone();
        let id_default = h.spec.id.clone();
        let is_default = self.resolve_default_harness_id() == h.spec.id;

        div()
            .w_full()
            .min_w_0()
            .p_4()
            .rounded_xl()
            .bg(theme::c(SURFACE))
            .border_1()
            .border_color(theme::c(if h.status == HarnessInstallStatus::Conflict {
                DANGER
            } else {
                LINE
            }))
            .flex()
            .flex_col()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    // Title row + Official Brand Logo + Status pill (full title without truncation)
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
                                    .gap_2p5()
                                    .child(theme::harness_logo_badge(&h.spec.id, 34.0))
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
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(FG))
                                                    .truncate()
                                                    .child(h.spec.name.clone()),
                                            )
                                            .when(is_default && is_installed, |d| {
                                                d.child(
                                                    div()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded_sm()
                                                        .bg(theme::hsla(ACCENT).opacity(0.20))
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(theme::c(ACCENT_SOFT))
                                                        .flex_shrink_0()
                                                        .child("Default"),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .bg(theme::hsla(status_bg).opacity(0.18))
                                    .font_family(theme::mono_font())
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::c(status_fg))
                                    .flex_shrink_0()
                                    .child(status_label),
                            ),
                    )
                    // Account + License & Integration metadata
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_xs()
                            .text_color(theme::c(SOFT))
                            .child(format!("Account: {}", h.spec.account)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .font_family(theme::mono_font())
                            .text_color(theme::c(MUTED))
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(if h.spec.open_source {
                                        theme::hsla(OK).opacity(0.14)
                                    } else {
                                        theme::hsla(CHROME)
                                    })
                                    .text_xs()
                                    .text_color(theme::c(if h.spec.open_source {
                                        OK_SOFT
                                    } else {
                                        MUTED
                                    }))
                                    .flex_shrink_0()
                                    .child(h.spec.license.clone()),
                            )
                            .child(format!("· {}", h.spec.adapter_preference.to_uppercase()))
                            .when_some(h.detected_method.clone(), |d, dm| {
                                d.child(format!("· via {dm}"))
                            })
                            .when(h.spec.supports_acp, |d| d.child("· ACP"))
                            .child(format!("· verified {}", h.spec.verified_at)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::c(if !h.set_auth_env_vars.is_empty() {
                                OK_SOFT
                            } else {
                                FAINT
                            }))
                            .truncate()
                            .child(auth_text),
                    )
                    // Conflict banner if any
                    .when(!h.conflicts.is_empty(), |d| {
                        d.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .p_2p5()
                                .rounded_lg()
                                .bg(theme::hsla(DANGER).opacity(0.14))
                                .border_1()
                                .border_color(theme::c(DANGER))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .children(h.conflicts.iter().map(|c| {
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_xs()
                                        .text_color(theme::c(DANGER_SOFT))
                                        .child(c.clone())
                                })),
                        )
                    }),
            )
            // Card Action Row
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap_1p5()
                    .when(is_installed, |d| {
                        d.when(!is_default, |inner| {
                            inner.child(
                                Button::new(SharedString::from(format!("h-def-{}", h.spec.id)))
                                    .hd_outline()
                                    .hd_compact()
                                    .label("Set Default")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_default_agent_harness(id_default.clone(), cx);
                                    })),
                            )
                        })
                        .child(
                            Button::new(SharedString::from(format!("h-launch-{}", h.spec.id)))
                                .primary()
                                .hd_compact()
                                .icon(Icon::new(IconName::Bot))
                                .label("Open Chat")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_agent_in_drawer(id_chat.clone(), cx);
                                })),
                        )
                        .child(
                            Button::new(SharedString::from(format!("h-upd-{}", h.spec.id)))
                                .hd_outline()
                                .hd_compact()
                                .label("Update")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_agent_install_guide(
                                        id_update.clone(),
                                        InstallGuideMode::Update,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new(SharedString::from(format!("h-uninst-{}", h.spec.id)))
                                .hd_outline()
                                .hd_compact()
                                .label("Uninstall")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_agent_install_guide(
                                        id_uninst.clone(),
                                        InstallGuideMode::Uninstall,
                                        cx,
                                    );
                                })),
                        )
                    })
                    .when(!is_installed, |d| {
                        d.child(
                            Button::new(SharedString::from(format!("h-install-{}", h.spec.id)))
                                .primary()
                                .hd_compact()
                                .icon(Icon::new(IconName::Download))
                                .label("Install Guide")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_agent_install_guide(
                                        id_guide.clone(),
                                        InstallGuideMode::Install,
                                        cx,
                                    );
                                })),
                        )
                    }),
            )
    }

    fn render_agent_permissions_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let bulk_level = self.agent_bulk_level;
        div()
            .flex()
            .flex_col()
            .gap_3p5()
            // Bulk edit by tag
            .child(
                div()
                    .w_full()
                    .p_3()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::c(SOFT))
                            .child("Bulk set by tag:"),
                    )
                    .child(
                        div()
                            .w(px(160.))
                            .child(theme::clean_input(&self.agent_bulk_tag_input)),
                    )
                    .child(
                        div()
                            .p_1()
                            .rounded_lg()
                            .bg(theme::c(CHROME))
                            .border_1()
                            .border_color(theme::c(LINE))
                            .flex()
                            .flex_row()
                            .gap_1()
                            .children(AgentAccessLevel::ALL.into_iter().map(|lvl| {
                                let active = bulk_level == lvl;
                                Button::new(SharedString::from(format!(
                                    "bulk-lvl-{}",
                                    lvl.as_str()
                                )))
                                .with_variant(if active {
                                    ButtonVariant::Primary
                                } else {
                                    ButtonVariant::Ghost
                                })
                                .hd_compact()
                                .label(lvl.label())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.agent_bulk_level = lvl;
                                    cx.notify();
                                }))
                            })),
                    )
                    .child(
                        Button::new("ag-bulk-apply")
                            .hd_surface()
                            .hd()
                            .icon(Icon::new(IconName::Check))
                            .label("Apply to Tag")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let tag = this
                                    .agent_bulk_tag_input
                                    .read(cx)
                                    .value()
                                    .trim()
                                    .to_string();
                                if tag.is_empty() {
                                    this.banner_error = Some(
                                        "Enter a host tag (e.g. staging, web) to bulk update."
                                            .into(),
                                    );
                                    cx.notify();
                                    return;
                                }
                                match this
                                    .core
                                    .db
                                    .set_hosts_agent_access_by_tag(&tag, this.agent_bulk_level)
                                {
                                    Ok(n) => {
                                        this.banner_info = Some(format!(
                                            "Updated agent access to '{}' on {n} host(s) tagged '{tag}'.",
                                            this.agent_bulk_level.label()
                                        ));
                                        this.refresh_vault(cx);
                                    }
                                    Err(e) => {
                                        this.banner_error = Some(e.to_string());
                                        cx.notify();
                                    }
                                }
                            })),
                    ),
            )
            // Per-host rows
            .child(if self.hosts.is_empty() {
                div()
                    .p_4()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .text_xs()
                    .text_color(theme::c(MUTED))
                    .child("No Vault SSH hosts saved yet. Add hosts in the Hosts section to grant agent permissions.")
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(self.hosts.iter().map(|h| {
                        let is_prod = has_production_tag(&h.tags);
                        let current_lvl = AgentAccessLevel::parse(&h.agent_access)
                            .effective_for_tags(&h.tags);
                        let hid = h.id.clone();

                        div()
                            .w_full()
                            .min_w_0()
                            .px_4()
                            .py_3()
                            .rounded_xl()
                            .bg(theme::c(SURFACE))
                            .border_1()
                            .border_color(theme::c(LINE))
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(FG))
                                                    .truncate()
                                                    .child(h.label.clone()),
                                            )
                                            .when(is_prod, |d| {
                                                d.child(
                                                    div()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded_sm()
                                                        .bg(theme::hsla(DANGER).opacity(0.20))
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme::c(DANGER_SOFT))
                                                        .child("PROD · max Ask"),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_family(theme::mono_font())
                                            .text_color(theme::c(MUTED))
                                            .truncate()
                                            .child(format!(
                                                "{}@{}:{} · auth: {}{}",
                                                h.username,
                                                h.address,
                                                h.port,
                                                h.auth_method,
                                                if h.tags.is_empty() {
                                                    String::new()
                                                } else {
                                                    format!(" · tags: {}", h.tags.join(", "))
                                                }
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .p_1()
                                    .rounded_lg()
                                    .bg(theme::c(CHROME))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .flex()
                                    .flex_row()
                                    .gap_1()
                                    .flex_shrink_0()
                                    .children(AgentAccessLevel::ALL.into_iter().map(|lvl| {
                                        let active = current_lvl == lvl;
                                        let disabled = is_prod && lvl == AgentAccessLevel::Auto;
                                        let hid_c = hid.clone();
                                        Button::new(SharedString::from(format!(
                                            "h-acc-{}-{}",
                                            h.id,
                                            lvl.as_str()
                                        )))
                                        .with_variant(if active {
                                            ButtonVariant::Primary
                                        } else {
                                            ButtonVariant::Ghost
                                        })
                                        .hd_compact()
                                        .disabled(disabled)
                                        .label(lvl.label())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            match this.core.db.set_host_agent_access(&hid_c, lvl) {
                                                Ok(_) => this.refresh_vault(cx),
                                                Err(e) => {
                                                    this.banner_error = Some(e.to_string());
                                                    cx.notify();
                                                }
                                            }
                                        }))
                                    })),
                            )
                    }))
                    .into_any_element()
            })
    }

    fn render_agent_audit_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_sessions = self.core.broker.active_session_count();
        let endpoint_str = self
            .broker_endpoint
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "Not started".into());

        div()
            .flex()
            .flex_col()
            .gap_5()
            // Broker endpoint info
            .child(
                div()
                    .px_4()
                    .py_2p5()
                    .rounded_lg()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_family(theme::mono_font())
                            .text_color(theme::c(MUTED))
                            .truncate()
                            .child(format!("Broker RPC: {endpoint_str}")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::c(OK_SOFT))
                            .flex_shrink_0()
                            .child(format!("{active_sessions} active session(s)")),
                    ),
            )
            // Sessions
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::c(FG))
                            .child(format!(
                                "Agent Sessions ({} active / {} total)",
                                active_sessions,
                                self.agent_sessions.len()
                            )),
                    )
                    .when(self.agent_sessions.is_empty(), |d| {
                        d.child(
                            div()
                                .p_4()
                                .rounded_xl()
                                .bg(theme::c(SURFACE))
                                .border_1()
                                .border_color(theme::c(LINE))
                                .text_xs()
                                .text_color(theme::c(MUTED))
                                .child("No agent sessions minted yet."),
                        )
                    })
                    .children(self.agent_sessions.iter().map(|s| {
                        let sid_rev = s.id.clone();
                        let revoked = s.revoked;
                        div()
                            .px_4()
                            .py_2p5()
                            .rounded_xl()
                            .bg(theme::c(SURFACE))
                            .border_1()
                            .border_color(theme::c(LINE))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2p5()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .w(px(8.))
                                            .h(px(8.))
                                            .rounded_full()
                                            .flex_shrink_0()
                                            .bg(theme::c(if revoked { MUTED } else { OK })),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme::c(FG))
                                                    .truncate()
                                                    .child(s.label.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_family(theme::mono_font())
                                                    .text_color(theme::c(MUTED))
                                                    .truncate()
                                                    .child(format!(
                                                        "{} · {} cached approval(s) · {}",
                                                        s.id,
                                                        s.approved_exact_count,
                                                        if revoked { "REVOKED" } else { "ACTIVE" }
                                                    )),
                                            ),
                                    ),
                            )
                            .when(!revoked, |d| {
                                d.child(
                                    Button::new(SharedString::from(format!("rev-sess-{}", s.id)))
                                        .danger()
                                        .hd_compact()
                                        .label("Revoke")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.core.broker.revoke_session(&sid_rev);
                                            this.refresh_agent_broker_state(cx);
                                        })),
                                )
                            })
                    })),
            )
            // Audit Log
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(FG))
                                    .child(format!(
                                        "Encrypted Audit Log ({} recent)",
                                        self.agent_audit_entries.len()
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        Button::new("ag-audit-export")
                                            .hd_surface()
                                            .hd_compact()
                                            .icon(Icon::new(IconName::Copy))
                                            .label("Copy JSON")
                                            .disabled(self.agent_audit_entries.is_empty())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Ok(json) = serde_json::to_string_pretty(
                                                    &this.agent_audit_entries,
                                                ) {
                                                    std::thread::spawn(move || {
                                                        let _ = write_clipboard_text(json);
                                                    });
                                                    this.banner_info = Some(
                                                        "Audit log JSON copied to clipboard."
                                                            .into(),
                                                    );
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                    .child(
                                        Button::new("ag-audit-clear")
                                            .hd_outline()
                                            .hd_compact()
                                            .icon(Icon::new(IconName::Trash))
                                            .label("Clear")
                                            .disabled(self.agent_audit_entries.is_empty())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let _ = this.core.db.clear_agent_audit();
                                                this.refresh_agent_broker_state(cx);
                                            })),
                                    ),
                            ),
                    )
                    .when(self.agent_audit_entries.is_empty(), |d| {
                        d.child(
                            div()
                                .p_4()
                                .rounded_xl()
                                .bg(theme::c(SURFACE))
                                .border_1()
                                .border_color(theme::c(LINE))
                                .text_xs()
                                .text_color(theme::c(MUTED))
                                .child("No agent actions recorded yet."),
                        )
                    })
                    .children(self.agent_audit_entries.iter().take(40).map(|e| {
                        let is_denied = e.policy_decision.contains("deny")
                            || e.policy_decision == "killed"
                            || e.approval_outcome
                                .as_deref()
                                .is_some_and(|a| a.starts_with("deny"));
                        let badge_col = if is_denied { DANGER } else { OK };
                        let badge_txt = if is_denied { DANGER_SOFT } else { OK_SOFT };
                        let outcome_label = match &e.approval_outcome {
                            Some(a) => format!("{} ({a})", e.policy_decision),
                            None => e.policy_decision.clone(),
                        };
                        let hash_short = e
                            .output_sha256
                            .as_deref()
                            .map(|h| format!("sha256:{}", &h[..h.len().min(10)]))
                            .unwrap_or_default();

                        div()
                            .w_full()
                            .min_w_0()
                            .px_3p5()
                            .py_2p5()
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
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(theme::hsla(ACCENT).opacity(0.16))
                                                    .font_family(theme::mono_font())
                                                    .text_xs()
                                                    .text_color(theme::c(ACCENT_SOFT))
                                                    .child(e.tool.clone()),
                                            )
                                            .when_some(e.host_label.clone(), |d, hl| {
                                                d.child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme::c(FG))
                                                        .child(hl),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(theme::hsla(badge_col).opacity(0.16))
                                                    .font_family(theme::mono_font())
                                                    .text_xs()
                                                    .text_color(theme::c(badge_txt))
                                                    .child(outcome_label),
                                            )
                                            .when(e.redacted_count > 0, |d| {
                                                d.child(
                                                    div()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded_sm()
                                                        .bg(theme::hsla(WARN).opacity(0.18))
                                                        .text_xs()
                                                        .text_color(theme::c(WARN_SOFT))
                                                        .child(format!(
                                                            "{} redacted",
                                                            e.redacted_count
                                                        )),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_family(theme::mono_font())
                                            .text_color(theme::c(FAINT))
                                            .child(format!(
                                                "{} {} {}",
                                                e.session_label,
                                                hash_short,
                                                e.created_at.get(..19).unwrap_or(&e.created_at)
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .font_family(theme::mono_font())
                                    .text_xs()
                                    .text_color(theme::c(INFO_SOFT))
                                    .child(e.command_or_path.clone()),
                            )
                    })),
            )
    }
}
