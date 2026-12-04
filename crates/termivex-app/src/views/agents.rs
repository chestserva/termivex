//! Agent Broker Dashboard view (Phase A):
//! - Per-host & bulk-by-tag Agent Access Policy controls (`none`..`auto`, production capped at `ask`)
//! - Active session token manager + "Open Test Agent Shell" (injects `TERMIVEX_AGENT_TOKEN` & `tvx`)
//! - Global Kill Switch button
//! - Encrypted local Audit Log viewer + JSON export

use crate::TermivexApp;
use crate::theme::{
    self, ACCENT, ACCENT_SOFT, CANVAS, CHROME, DANGER, DANGER_SOFT, FAINT, FG, HdButtonExt as _,
    INFO_SOFT, LINE, MUTED, OK, OK_SOFT, SOFT, SURFACE, WARN, WARN_SOFT,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use termivex_core::agent::AgentAccessLevel;
use termivex_core::clipboard_manager::write_clipboard_text;
use termivex_core::pane_tree::has_production_tag;

impl TermivexApp {
    pub fn refresh_agent_broker_state(&mut self, cx: &mut Context<Self>) {
        self.agent_sessions = self.core.broker.list_sessions();
        self.agent_audit_entries = self.core.db.list_agent_audit(100, None).unwrap_or_default();
        cx.notify();
    }

    pub fn trigger_agent_kill_switch(&mut self, cx: &mut Context<Self>) {
        let revoked = self.core.broker.kill_switch();
        if matches!(
            self.modal,
            Some(crate::app_models::ActiveModal::AgentApproval(_))
        ) {
            self.modal = None;
        }
        self.pending_agent_approvals.clear();
        self.refresh_agent_broker_state(cx);
        self.banner_info = Some(format!(
            "Kill Switch activated: revoked {revoked} active agent session(s) and cancelled in-flight operations."
        ));
        cx.notify();
    }

    pub fn render_agents_view(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active_sessions = self.core.broker.active_session_count();
        let visible_hosts = self
            .hosts
            .iter()
            .filter(|h| AgentAccessLevel::parse(&h.agent_access).is_visible())
            .count();
        let bulk_level = self.agent_bulk_level;
        let endpoint_str = self
            .broker_endpoint
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "Not started".into());

        div()
            .flex_1()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::c(CANVAS))
            .overflow_hidden()
            // Header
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
                        "AI Agent Broker",
                        "Zero-trust permissioned gateway — agents never see your SSH keys or passwords.",
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("ag-open-test-shell")
                                    .primary()
                                    .hd()
                                    .icon(Icon::new(IconName::Terminal))
                                    .label("Open Test Agent Shell")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_agent_test_shell_tab(window, cx);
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
                                Button::new("ag-refresh-btn")
                                    .hd_outline()
                                    .hd()
                                    .icon(Icon::new(IconName::RefreshCw))
                                    .label("Refresh")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_agent_broker_state(cx);
                                    })),
                            ),
                    ),
            )
            // Scrollable body
            .child(
                div()
                    .id("agents-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_5()
                    // Security & Endpoint Status Card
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
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_row()
                                    .items_start()
                                    .gap_3()
                                    .child(div().flex_shrink_0().mt_0p5().child(theme::icon(
                                        IconName::ShieldCheck,
                                        18.0,
                                        OK_SOFT,
                                    )))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(FG))
                                                    .child("Broker Active · Default-Deny Policy Enforced"),
                                            )
                                            .child(
                                                div()
                                                    .whitespace_normal()
                                                    .text_xs()
                                                    .text_color(theme::c(MUTED))
                                                    .child(format!(
                                                        "RPC endpoint: {endpoint_str} · {visible_hosts}/{} host(s) exposed · Global Kill Switch: Ctrl+Shift+K",
                                                        self.hosts.len()
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .px_2p5()
                                            .py_1()
                                            .rounded_md()
                                            .bg(theme::hsla(OK).opacity(0.14))
                                            .border_1()
                                            .border_color(theme::c(OK))
                                            .font_family(theme::mono_font())
                                            .text_xs()
                                            .text_color(theme::c(OK_SOFT))
                                            .child(format!("{active_sessions} active session(s)")),
                                    ),
                            ),
                    )
                    // Section 1: Per-Host & Bulk-by-Tag Access Policy Matrix
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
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
                                            .flex_col()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(FG))
                                                    .child("Host Access Permissions"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::c(MUTED))
                                                    .child("Every host defaults to None (invisible). Hosts tagged production/prod are capped at Ask."),
                                            ),
                                    ),
                            )
                            // Bulk edit by tag bar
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
                                                                        .bg(theme::hsla(DANGER)
                                                                            .opacity(0.20))
                                                                        .text_xs()
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(theme::c(
                                                                            DANGER_SOFT,
                                                                        ))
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
                                                                    format!(
                                                                        " · tags: {}",
                                                                        h.tags.join(", ")
                                                                    )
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
                                                    .children(AgentAccessLevel::ALL.into_iter().map(
                                                        |lvl| {
                                                            let active = current_lvl == lvl;
                                                            let disabled =
                                                                is_prod && lvl == AgentAccessLevel::Auto;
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
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    match this
                                                                        .core
                                                                        .db
                                                                        .set_host_agent_access(
                                                                            &hid_c, lvl,
                                                                        ) {
                                                                        Ok(_) => {
                                                                            this.refresh_vault(cx);
                                                                        }
                                                                        Err(e) => {
                                                                            this.banner_error =
                                                                                Some(e.to_string());
                                                                            cx.notify();
                                                                        }
                                                                    }
                                                                },
                                                            ))
                                                        },
                                                    )),
                                            )
                                    }))
                                    .into_any_element()
                            }),
                    )
                    // Section 2: Active & Recent Agent Sessions
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2p5()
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
                            .child(if self.agent_sessions.is_empty() {
                                div()
                                    .p_4()
                                    .rounded_xl()
                                    .bg(theme::c(SURFACE))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child("No agent sessions minted yet. Click 'Open Test Agent Shell' above to try `tvx hosts`, `tvx status`, and native approval dialogs.")
                                    .into_any_element()
                            } else {
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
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
                                                            .bg(theme::c(if revoked {
                                                                MUTED
                                                            } else {
                                                                OK
                                                            })),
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
                                                                        if revoked {
                                                                            "REVOKED"
                                                                        } else {
                                                                            "ACTIVE"
                                                                        }
                                                                    )),
                                                            ),
                                                    ),
                                            )
                                            .when(!revoked, |d| {
                                                d.child(
                                                    Button::new(SharedString::from(format!(
                                                        "rev-sess-{}",
                                                        s.id
                                                    )))
                                                    .danger()
                                                    .hd_compact()
                                                    .label("Revoke")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.core.broker.revoke_session(&sid_rev);
                                                        this.refresh_agent_broker_state(cx);
                                                    })),
                                                )
                                            })
                                    }))
                                    .into_any_element()
                            }),
                    )
                    // Section 3: Encrypted Audit Log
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
                            .child(if self.agent_audit_entries.is_empty() {
                                div()
                                    .p_4()
                                    .rounded_xl()
                                    .bg(theme::c(SURFACE))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child("No agent actions recorded yet. Every broker tool call, approval decision, redaction count, and output hash is logged locally here.")
                                    .into_any_element()
                            } else {
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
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
                                                                    .bg(theme::hsla(ACCENT)
                                                                        .opacity(0.16))
                                                                    .font_family(theme::mono_font())
                                                                    .text_xs()
                                                                    .text_color(theme::c(
                                                                        ACCENT_SOFT,
                                                                    ))
                                                                    .child(e.tool.clone()),
                                                            )
                                                            .when_some(e.host_label.clone(), |d, hl| {
                                                                d.child(
                                                                    div()
                                                                        .text_xs()
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(theme::c(FG))
                                                                        .child(hl),
                                                                )
                                                            })
                                                            .child(
                                                                div()
                                                                    .px_1p5()
                                                                    .py_0p5()
                                                                    .rounded_sm()
                                                                    .bg(theme::hsla(badge_col)
                                                                        .opacity(0.16))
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
                                                                        .bg(theme::hsla(WARN)
                                                                            .opacity(0.18))
                                                                        .text_xs()
                                                                        .text_color(theme::c(
                                                                            WARN_SOFT,
                                                                        ))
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
                                                                e.created_at
                                                                    .get(..19)
                                                                    .unwrap_or(&e.created_at)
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
                                    }))
                                    .into_any_element()
                            }),
                    ),
            )
    }
}
