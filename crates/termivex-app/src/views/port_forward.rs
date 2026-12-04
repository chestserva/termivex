use crate::TermivexApp;
use crate::app_models::{ActiveModal, ForwardFormModal};
use crate::theme::{
    self, ACCENT_SOFT, CANVAS, CHROME, DANGER_SOFT, FG, HdButtonExt as _, LINE, MUTED, OK, SOFT,
    SURFACE,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::InputState;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl TermivexApp {
    pub fn open_forward_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let default_host = self
            .hosts
            .first()
            .map(|h| h.id.clone())
            .or_else(|| {
                self.ssh_config_hosts
                    .first()
                    .map(|h| format!("sshcfg:{}", h.alias))
            })
            .unwrap_or_default();
        self.modal = Some(ActiveModal::ForwardForm(ForwardFormModal {
            label: cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Postgres Tunnel")),
            host_id: default_host,
            host_picker_open: false,
            host_search: cx.new(|cx| {
                InputState::new(window, cx).placeholder("Search saved & ~/.ssh/config hosts...")
            }),
            forward_type: "local".into(),
            bind_address: cx.new(|cx| InputState::new(window, cx).default_value("127.0.0.1")),
            bind_port: cx.new(|cx| InputState::new(window, cx).default_value("8080")),
            target_address: cx.new(|cx| InputState::new(window, cx).default_value("127.0.0.1")),
            target_port: cx.new(|cx| InputState::new(window, cx).default_value("5432")),
        }));
        cx.notify();
    }

    pub fn toggle_port_forward(&mut self, rule_id: String, active: bool, cx: &mut Context<Self>) {
        let core = self.core.clone();
        let rt = self.rt.clone();
        if active {
            let _ = core.forward.stop_forward(&rule_id);
            self.forward_statuses = core.forward.list_statuses();
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    core.forward
                        .start_forward(core.db.clone(), core.host_key_verifier(), &rule_id)
                        .await
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(_)) => {
                        this.forward_statuses = this.core.forward.list_statuses();
                    }
                    Ok(Err(e)) => this.banner_error = Some(e.to_string()),
                    Err(e) => this.banner_error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn render_port_forward_view(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex_1()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::c(CANVAS))
            .overflow_hidden()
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
                        IconName::Network,
                        "SSH Port Forwarding & SOCKS5 Tunnels",
                        "Local (-L), Remote (-R), and Dynamic SOCKS5 (-D) tunnels over native russh.",
                    ))
                    .child(
                        Button::new("new-pf-btn")
                            .primary()
                            .small()
                            .icon(Icon::new(IconName::Plus))
                            .label("New Tunnel Rule")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_forward_form(window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("pf-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .when(self.port_forwards.is_empty(), |d| {
                        d.child(
                            theme::empty_state(
                                IconName::Network,
                                "No tunnel rules yet",
                                "Create a Local (-L), Remote (-R), or Dynamic SOCKS5 (-D) port forwarding tunnel through any saved SSH host.",
                            )
                            .child(
                                div().mt_2().child(
                                    Button::new("empty-new-pf")
                                        .primary()
                                        .small()
                                        .icon(Icon::new(IconName::Plus))
                                        .label("New Tunnel Rule")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_forward_form(window, cx);
                                        })),
                                ),
                            ),
                        )
                    })
                    .children(self.port_forwards.iter().map(|rule| {
                        let status = self
                            .forward_statuses
                            .iter()
                            .find(|s| s.rule_id == rule.id);
                        let is_active = status.is_some_and(|s| s.active);
                        let host_label = if let Some(alias) = rule.host_id.strip_prefix("sshcfg:") {
                            alias.to_string()
                        } else {
                            self.hosts
                                .iter()
                                .find(|h| h.id == rule.host_id)
                                .map(|h| h.label.clone())
                                .unwrap_or_else(|| "Unknown host".into())
                        };
                        let id_toggle = rule.id.clone();
                        let id_del = rule.id.clone();
                        let mapping = if rule.forward_type == "dynamic" {
                            format!("SOCKS5 {}:{}", rule.bind_address, rule.bind_port)
                        } else {
                            format!(
                                "{}:{} → {}:{}",
                                rule.bind_address,
                                rule.bind_port,
                                rule.target_address,
                                rule.target_port
                            )
                        };

                        div()
                            .p_4()
                            .rounded_xl()
                            .bg(theme::c(SURFACE))
                            .border_1()
                            .border_color(if is_active {
                                theme::c(OK)
                            } else {
                                theme::c(LINE)
                            })
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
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
                                                    .child(rule.label.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(theme::c(CHROME))
                                                    .text_xs()
                                                    .text_color(theme::c(ACCENT_SOFT))
                                                    .child(rule.forward_type.to_uppercase()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::c(MUTED))
                                                    .child(format!("via {host_label}")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_family(theme::mono_font())
                                            .text_color(theme::c(SOFT))
                                            .child(mapping),
                                    )
                                    .when_some(status, |d, st| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(if st.error.is_some() {
                                                    theme::c(DANGER_SOFT)
                                                } else {
                                                    theme::c(OK)
                                                })
                                                .child(if let Some(ref e) = st.error {
                                                    format!("Error: {e}")
                                                } else {
                                                    format!(
                                                        "● Active · {} conn(s) · {} KB transferred",
                                                        st.connections,
                                                        st.bytes_transferred / 1024
                                                    )
                                                }),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap_1p5()
                                    .child(
                                        Button::new(SharedString::from(format!("pf-toggle-{}", rule.id)))
                                            .with_variant(if is_active {
                                                gpui_kit::component::button::ButtonVariant::Danger
                                            } else {
                                                gpui_kit::component::button::ButtonVariant::Primary
                                            })
                                            .hd_compact()
                                            .icon(Icon::new(if is_active {
                                                IconName::Square
                                            } else {
                                                IconName::Play
                                            }))
                                            .label(if is_active { "Stop" } else { "Start" })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_port_forward(id_toggle.clone(), is_active, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!("pf-del-{}", rule.id)))
                                            .hd_outline()
                                            .hd_compact()
                                            .label("Delete")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let _ = this.core.forward.stop_forward(&id_del);
                                                let _ = this.core.db.delete_port_forward(&id_del);
                                                this.refresh_vault(cx);
                                            })),
                                    ),
                            )
                    })),
            )
    }
}
