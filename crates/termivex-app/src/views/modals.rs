use crate::TermivexApp;
use crate::app_models::{
    ActiveModal, InstallGuideMode, UpdaterUiState, VaultTransferModal, VaultTransferMode,
};
use crate::theme::{
    self, ACCENT, ACCENT_SOFT, CANVAS, CHROME, DANGER, DANGER_SOFT, FG, HdButtonExt as _,
    INFO_SOFT, LINE, MUTED, OK_SOFT, SOFT, SURFACE, WARN, WARN_SOFT,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::InputState;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use termivex_core::agent::{AgentAccessLevel, AgentApprovalDecision};
use termivex_core::clipboard_manager::write_clipboard_text;
use termivex_core::db::{CustomAgentInput, HostInput, PortForwardInput, ProjectInput};
use termivex_core::events::HostKeyDecision;
use termivex_core::pane_tree::{SplitAxis, has_production_tag};
use termivex_core::{key_export, vault_transfer};

fn field_label(text: &'static str) -> impl IntoElement {
    div()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::c(SOFT))
        .child(text)
}

fn field_group(label: &'static str, control: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(field_label(label))
        .child(control)
}

impl TermivexApp {
    pub fn open_vault_transfer_modal(
        &mut self,
        mode: VaultTransferMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.modal = Some(ActiveModal::VaultTransfer(VaultTransferModal {
            mode,
            selected_path: None,
            passphrase: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Vault backup passphrase")
                    .masked(true)
            }),
            confirm_passphrase: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Confirm passphrase")
                    .masked(true)
            }),
            error_msg: None,
            busy: false,
        }));
        cx.notify();
    }

    pub fn render_active_modal(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let modal = self.modal.as_ref()?;

        let card: AnyElement = match modal {
            ActiveModal::HostForm(f) => {
                let auth_is_password = f.auth_method == "password";
                let auth_is_key = f.auth_method == "key";
                let auth_is_agent = f.auth_method == "agent";
                let editing_id = f.editing_id.clone();
                let label_e = f.label.clone();
                let addr_e = f.address.clone();
                let port_e = f.port.clone();
                let user_e = f.username.clone();
                let pass_e = f.password.clone();
                let tags_e = f.tags.clone();
                let cmd_e = f.startup_command.clone();
                let keepalive_e = f.keepalive_secs.clone();
                let mux_session_e = f.multiplexer_session.clone();
                let auto_reconnect_on = f.auto_reconnect;
                let current_mux = f.multiplexer.clone();
                let status_bar_on = f.status_bar_enabled;
                let status_poll_e = f.status_poll_secs.clone();
                let forward_agent_on = f.forward_agent;
                let current_agent_access = AgentAccessLevel::parse(&f.agent_access);
                let host_tags_preview: Vec<String> = f
                    .tags
                    .read(cx)
                    .value()
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                let form_is_prod = has_production_tag(&host_tags_preview);
                let key_picker_open = f.key_picker_open;
                let group_picker_open = f.group_picker_open;
                let selected_key = f
                    .ssh_key_id
                    .as_deref()
                    .and_then(|kid| self.ssh_keys.iter().find(|k| k.id == kid))
                    .cloned();
                let linked_key_path = f.identity_file_path.clone();
                let selected_group = f
                    .group_id
                    .as_deref()
                    .and_then(|gid| self.groups.iter().find(|g| g.id == gid))
                    .cloned();

                div()
                    .w(px(580.))
                    .max_h(px(760.))
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px_6()
                            .py_4()
                            .border_b_1()
                            .border_color(theme::c(LINE))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::c(FG))
                                            .child(if editing_id.is_some() {
                                                "Edit SSH Host"
                                            } else {
                                                "New SSH Host"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .child("Credentials are encrypted locally with ChaCha20-Poly1305."),
                                    ),
                            )
                            .child(
                                Button::new("host-x-close")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::X))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .id("host-form-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px_6()
                            .py_5()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .child(field_group("Label", theme::clean_input(&f.label)))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap_3()
                                    .child(
                                        div().flex_1().child(field_group(
                                            "Address / Hostname",
                                            theme::clean_input(&f.address),
                                        )),
                                    )
                                    .child(
                                        div()
                                            .w(px(110.))
                                            .child(field_group("Port", theme::clean_input(&f.port))),
                                    ),
                            )
                            .child(field_group("Username", theme::clean_input(&f.username)))
                            .child(field_group(
                                "Authentication",
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap_1p5()
                                    .p_1()
                                    .rounded_lg()
                                    .bg(theme::c(CHROME))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .child(
                                        div().flex_1().child(
                                            Button::new("auth-pw")
                                                .with_variant(if auth_is_password {
                                                    gpui_kit::component::button::ButtonVariant::Primary
                                                } else {
                                                    gpui_kit::component::button::ButtonVariant::Ghost
                                                })
                                                .small()
                                                .w_full()
                                                .label("Password")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(ActiveModal::HostForm(ref mut hf)) =
                                                        this.modal
                                                    {
                                                        hf.auth_method = "password".into();
                                                        cx.notify();
                                                    }
                                                })),
                                        ),
                                    )
                                    .child(
                                        div().flex_1().child(
                                            Button::new("auth-key")
                                                .with_variant(if auth_is_key {
                                                    gpui_kit::component::button::ButtonVariant::Primary
                                                } else {
                                                    gpui_kit::component::button::ButtonVariant::Ghost
                                                })
                                                .small()
                                                .w_full()
                                                .label("SSH Key")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(ActiveModal::HostForm(ref mut hf)) =
                                                        this.modal
                                                    {
                                                        hf.auth_method = "key".into();
                                                        if hf.ssh_key_id.is_none() {
                                                            hf.ssh_key_id = this
                                                                .ssh_keys
                                                                .first()
                                                                .map(|k| k.id.clone());
                                                        }
                                                        cx.notify();
                                                    }
                                                })),
                                        ),
                                    )
                                    .child(
                                        div().flex_1().child(
                                            Button::new("auth-agent")
                                                .with_variant(if auth_is_agent {
                                                    gpui_kit::component::button::ButtonVariant::Primary
                                                } else {
                                                    gpui_kit::component::button::ButtonVariant::Ghost
                                                })
                                                .small()
                                                .w_full()
                                                .label("SSH Agent")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(ActiveModal::HostForm(ref mut hf)) =
                                                        this.modal
                                                    {
                                                        hf.auth_method = "agent".into();
                                                    }
                                                    this.refresh_agent_status(cx);
                                                    cx.notify();
                                                })),
                                        ),
                                    ),
                            ))
                            .when(auth_is_password, |d| {
                                d.child(field_group("Password", theme::clean_input(&f.password)))
                            })
                            .when(auth_is_agent, |d| {
                                let hw_count = self
                                    .agent_status
                                    .identities
                                    .iter()
                                    .filter(|k| k.is_hardware_key)
                                    .count();
                                let detail = if self.agent_status.available {
                                    if hw_count > 0 {
                                        format!(
                                            "{} · {} key(s) loaded ({hw_count} FIDO2 hardware)",
                                            self.agent_status.source_label,
                                            self.agent_status.identities.len()
                                        )
                                    } else {
                                        format!(
                                            "{} · {} key(s) loaded",
                                            self.agent_status.source_label,
                                            self.agent_status.identities.len()
                                        )
                                    }
                                } else {
                                    "No SSH agent detected (start ssh-agent, 1Password, Bitwarden, or Pageant).".into()
                                };
                                d.child(
                                    div()
                                        .px_3()
                                        .py_2p5()
                                        .rounded_lg()
                                        .bg(theme::c(CHROME))
                                        .border_1()
                                        .border_color(theme::c(if self.agent_status.available {
                                            theme::OK
                                        } else {
                                            LINE
                                        }))
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme::c(if self.agent_status.available {
                                                    theme::OK_SOFT
                                                } else {
                                                    WARN_SOFT
                                                }))
                                                .child(detail),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::c(MUTED))
                                                .child("Private keys stay inside your agent (supports 1Password, Bitwarden, ssh-agent, Pageant & FIDO2 sk-* keys)."),
                                        ),
                                )
                            })
                            .when(auth_is_key, |d| {
                                let trigger_label = if let Some(ref k) = selected_key {
                                    k.label.clone()
                                } else if let Some(ref p) = linked_key_path {
                                    format!("Linked file: {p}")
                                } else if self.ssh_keys.is_empty() {
                                    "No keys in Keychain yet".into()
                                } else {
                                    "Select a Keychain SSH key...".into()
                                };
                                let trigger_meta = selected_key
                                    .as_ref()
                                    .map(|k| k.algorithm.clone());
                                let has_selection =
                                    selected_key.is_some() || linked_key_path.is_some();

                                d.child(field_group(
                                    "Keychain SSH Key",
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .id("host-key-dropdown-btn")
                                                .w_full()
                                                .h(px(40.))
                                                .px_3()
                                                .rounded_lg()
                                                .bg(theme::c(CHROME))
                                                .border_1()
                                                .border_color(if key_picker_open {
                                                    theme::c(ACCENT)
                                                } else {
                                                    theme::c(LINE)
                                                })
                                                .cursor_pointer()
                                                .hover(|s| s.border_color(theme::c(ACCENT)))
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .gap_2p5()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(ActiveModal::HostForm(ref mut hf)) =
                                                        this.modal
                                                    {
                                                        hf.key_picker_open = !hf.key_picker_open;
                                                        if hf.key_picker_open {
                                                            hf.group_picker_open = false;
                                                        }
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2p5()
                                                        .child(theme::icon(
                                                            IconName::Key,
                                                            14.0,
                                                            if has_selection {
                                                                ACCENT_SOFT
                                                            } else {
                                                                MUTED
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_sm()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(if has_selection {
                                                                    theme::c(FG)
                                                                } else {
                                                                    theme::c(MUTED)
                                                                })
                                                                .truncate()
                                                                .child(trigger_label),
                                                        )
                                                        .when_some(trigger_meta, |d, alg| {
                                                            d.child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_family(theme::mono_font())
                                                                    .text_color(theme::c(MUTED))
                                                                    .child(alg),
                                                            )
                                                        }),
                                                )
                                                .child(theme::icon(
                                                    if key_picker_open {
                                                        IconName::ChevronDown
                                                    } else {
                                                        IconName::ChevronRight
                                                    },
                                                    14.0,
                                                    MUTED,
                                                )),
                                        )
                                        .when(key_picker_open, |d| {
                                            d.child(
                                                div()
                                                    .id("host-key-dropdown-list")
                                                    .max_h(px(190.))
                                                    .min_h_0()
                                                    .overflow_y_scroll()
                                                    .on_scroll(|_, _, cx| cx.stop_propagation())
                                                    .rounded_xl()
                                                    .bg(theme::c(CANVAS))
                                                    .border_1()
                                                    .border_color(theme::c(LINE))
                                                    .p_1p5()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_0p5()
                                                    .when(self.ssh_keys.is_empty(), |d| {
                                                        d.child(
                                                            div()
                                                                .px_3()
                                                                .py_2()
                                                                .text_xs()
                                                                .text_color(theme::c(MUTED))
                                                                .child("Generate or import a key in the Keychain section first."),
                                                        )
                                                    })
                                                    .children(self.ssh_keys.iter().map(|k| {
                                                        let kid = k.id.clone();
                                                        let active =
                                                            f.ssh_key_id.as_deref() == Some(&k.id);
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "pick-key-{}",
                                                                k.id
                                                            )))
                                                            .px_3()
                                                            .py_2()
                                                            .rounded_lg()
                                                            .cursor_pointer()
                                                            .bg(if active {
                                                                theme::hsla(ACCENT).opacity(0.14)
                                                            } else {
                                                                theme::hsla(CANVAS)
                                                            })
                                                            .hover(|s| {
                                                                s.bg(theme::hsla(theme::RAISED))
                                                            })
                                                            .flex()
                                                            .flex_row()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap_2()
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    if let Some(
                                                                        ActiveModal::HostForm(
                                                                            ref mut hf,
                                                                        ),
                                                                    ) = this.modal
                                                                    {
                                                                        hf.ssh_key_id =
                                                                            Some(kid.clone());
                                                                        hf.key_picker_open = false;
                                                                    }
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .flex_row()
                                                                    .items_center()
                                                                    .gap_2()
                                                                    .min_w_0()
                                                                    .child(theme::icon(
                                                                        IconName::Key,
                                                                        13.0,
                                                                        if active {
                                                                            ACCENT_SOFT
                                                                        } else {
                                                                            MUTED
                                                                        },
                                                                    ))
                                                                    .child(
                                                                        div()
                                                                            .text_xs()
                                                                            .font_weight(
                                                                                FontWeight::MEDIUM,
                                                                            )
                                                                            .text_color(theme::c(
                                                                                FG,
                                                                            ))
                                                                            .truncate()
                                                                            .child(k.label.clone()),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .font_family(
                                                                                theme::mono_font(),
                                                                            )
                                                                            .text_xs()
                                                                            .text_color(theme::c(
                                                                                MUTED,
                                                                            ))
                                                                            .child(
                                                                                k.algorithm.clone(),
                                                                            ),
                                                                    ),
                                                            )
                                                            .when(active, |d| {
                                                                d.child(theme::icon(
                                                                    IconName::Check,
                                                                    13.0,
                                                                    ACCENT_SOFT,
                                                                ))
                                                            })
                                                    })),
                                            )
                                        }),
                                ))
                            })
                            .when(!self.groups.is_empty(), |d| {
                                let grp_label = selected_group
                                    .as_ref()
                                    .map(|g| g.name.clone())
                                    .unwrap_or_else(|| "No Group".into());
                                let has_grp = selected_group.is_some();

                                d.child(field_group(
                                    "Group",
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .id("host-grp-dropdown-btn")
                                                .w_full()
                                                .h(px(40.))
                                                .px_3()
                                                .rounded_lg()
                                                .bg(theme::c(CHROME))
                                                .border_1()
                                                .border_color(if group_picker_open {
                                                    theme::c(ACCENT)
                                                } else {
                                                    theme::c(LINE)
                                                })
                                                .cursor_pointer()
                                                .hover(|s| s.border_color(theme::c(ACCENT)))
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .gap_2p5()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(ActiveModal::HostForm(ref mut hf)) =
                                                        this.modal
                                                    {
                                                        hf.group_picker_open =
                                                            !hf.group_picker_open;
                                                        if hf.group_picker_open {
                                                            hf.key_picker_open = false;
                                                        }
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2p5()
                                                        .min_w_0()
                                                        .child(theme::icon(
                                                            IconName::Folder,
                                                            14.0,
                                                            if has_grp {
                                                                ACCENT_SOFT
                                                            } else {
                                                                MUTED
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_sm()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(if has_grp {
                                                                    theme::c(FG)
                                                                } else {
                                                                    theme::c(MUTED)
                                                                })
                                                                .truncate()
                                                                .child(grp_label),
                                                        ),
                                                )
                                                .child(theme::icon(
                                                    if group_picker_open {
                                                        IconName::ChevronDown
                                                    } else {
                                                        IconName::ChevronRight
                                                    },
                                                    14.0,
                                                    MUTED,
                                                )),
                                        )
                                        .when(group_picker_open, |d| {
                                            d.child(
                                                div()
                                                    .id("host-grp-dropdown-list")
                                                    .max_h(px(170.))
                                                    .min_h_0()
                                                    .overflow_y_scroll()
                                                    .on_scroll(|_, _, cx| cx.stop_propagation())
                                                    .rounded_xl()
                                                    .bg(theme::c(CANVAS))
                                                    .border_1()
                                                    .border_color(theme::c(LINE))
                                                    .p_1p5()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_0p5()
                                                    .child(
                                                        div()
                                                            .id("pick-grp-none")
                                                            .px_3()
                                                            .py_2()
                                                            .rounded_lg()
                                                            .cursor_pointer()
                                                            .bg(if f.group_id.is_none() {
                                                                theme::hsla(ACCENT).opacity(0.14)
                                                            } else {
                                                                theme::hsla(CANVAS)
                                                            })
                                                            .hover(|s| {
                                                                s.bg(theme::hsla(theme::RAISED))
                                                            })
                                                            .flex()
                                                            .flex_row()
                                                            .items_center()
                                                            .justify_between()
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    if let Some(
                                                                        ActiveModal::HostForm(
                                                                            ref mut hf,
                                                                        ),
                                                                    ) = this.modal
                                                                    {
                                                                        hf.group_id = None;
                                                                        hf.group_picker_open =
                                                                            false;
                                                                    }
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(theme::c(MUTED))
                                                                    .child("No Group"),
                                                            )
                                                            .when(f.group_id.is_none(), |d| {
                                                                d.child(theme::icon(
                                                                    IconName::Check,
                                                                    13.0,
                                                                    ACCENT_SOFT,
                                                                ))
                                                            }),
                                                    )
                                                    .children(self.groups.iter().map(|g| {
                                                        let gid = g.id.clone();
                                                        let active =
                                                            f.group_id.as_deref() == Some(&g.id);
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "pick-grp-{}",
                                                                g.id
                                                            )))
                                                            .px_3()
                                                            .py_2()
                                                            .rounded_lg()
                                                            .cursor_pointer()
                                                            .bg(if active {
                                                                theme::hsla(ACCENT).opacity(0.14)
                                                            } else {
                                                                theme::hsla(CANVAS)
                                                            })
                                                            .hover(|s| {
                                                                s.bg(theme::hsla(theme::RAISED))
                                                            })
                                                            .flex()
                                                            .flex_row()
                                                            .items_center()
                                                            .justify_between()
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    if let Some(
                                                                        ActiveModal::HostForm(
                                                                            ref mut hf,
                                                                        ),
                                                                    ) = this.modal
                                                                    {
                                                                        hf.group_id =
                                                                            Some(gid.clone());
                                                                        hf.group_picker_open =
                                                                            false;
                                                                    }
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .flex_row()
                                                                    .items_center()
                                                                    .gap_2()
                                                                    .child(theme::icon(
                                                                        IconName::Folder,
                                                                        13.0,
                                                                        if active {
                                                                            ACCENT_SOFT
                                                                        } else {
                                                                            MUTED
                                                                        },
                                                                    ))
                                                                    .child(
                                                                        div()
                                                                            .text_xs()
                                                                            .font_weight(
                                                                                FontWeight::MEDIUM,
                                                                            )
                                                                            .text_color(theme::c(
                                                                                FG,
                                                                            ))
                                                                            .child(g.name.clone()),
                                                                    ),
                                                            )
                                                            .when(active, |d| {
                                                                d.child(theme::icon(
                                                                    IconName::Check,
                                                                    13.0,
                                                                    ACCENT_SOFT,
                                                                ))
                                                            })
                                                    })),
                                            )
                                        }),
                                ))
                            })
                            .child(field_group(
                                "Tags (comma separated)",
                                theme::clean_input(&f.tags),
                            ))
                            .child(field_group(
                                "Startup Command (optional)",
                                theme::clean_input(&f.startup_command),
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_start()
                                    .gap_3()
                                    .child(
                                        div().flex_1().child(field_group(
                                            "Auto-Reconnect",
                                            div()
                                                .flex()
                                                .flex_row()
                                                .gap_1()
                                                .p_1()
                                                .rounded_lg()
                                                .bg(theme::c(CHROME))
                                                .border_1()
                                                .border_color(theme::c(LINE))
                                                .child(
                                                    div().flex_1().child(
                                                        Button::new("host-auto-reconn-on")
                                                            .with_variant(if auto_reconnect_on {
                                                                gpui_kit::component::button::ButtonVariant::Primary
                                                            } else {
                                                                gpui_kit::component::button::ButtonVariant::Ghost
                                                            })
                                                            .small()
                                                            .w_full()
                                                            .label("Enabled")
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    if let Some(
                                                                        ActiveModal::HostForm(
                                                                            ref mut hf,
                                                                        ),
                                                                    ) = this.modal
                                                                    {
                                                                        hf.auto_reconnect = true;
                                                                        cx.notify();
                                                                    }
                                                                },
                                                            )),
                                                    ),
                                                )
                                                .child(
                                                    div().flex_1().child(
                                                        Button::new("host-auto-reconn-off")
                                                            .with_variant(if !auto_reconnect_on {
                                                                gpui_kit::component::button::ButtonVariant::Primary
                                                            } else {
                                                                gpui_kit::component::button::ButtonVariant::Ghost
                                                            })
                                                            .small()
                                                            .w_full()
                                                            .label("Off")
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    if let Some(
                                                                        ActiveModal::HostForm(
                                                                            ref mut hf,
                                                                        ),
                                                                    ) = this.modal
                                                                    {
                                                                        hf.auto_reconnect = false;
                                                                        cx.notify();
                                                                    }
                                                                },
                                                            )),
                                                    ),
                                                ),
                                        )),
                                    )
                                    .child(
                                        div().w(px(140.)).child(field_group(
                                            "Keepalive (sec)",
                                            theme::clean_input(&f.keepalive_secs),
                                        )),
                                    ),
                            )
                            .child(field_group(
                                "Terminal Multiplexer",
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap_1()
                                    .p_1()
                                    .rounded_lg()
                                    .bg(theme::c(CHROME))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .children(
                                        [
                                            (None, "None"),
                                            (Some("tmux".to_string()), "tmux"),
                                            (Some("zellij".to_string()), "zellij"),
                                        ]
                                        .into_iter()
                                        .enumerate()
                                        .map(|(i, (val, lbl))| {
                                            let active = current_mux == val;
                                            div().flex_1().child(
                                                Button::new(SharedString::from(format!(
                                                    "host-mux-{i}"
                                                )))
                                                .with_variant(if active {
                                                    gpui_kit::component::button::ButtonVariant::Primary
                                                } else {
                                                    gpui_kit::component::button::ButtonVariant::Ghost
                                                })
                                                .small()
                                                .w_full()
                                                .label(lbl)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if let Some(ActiveModal::HostForm(ref mut hf)) =
                                                        this.modal
                                                    {
                                                        hf.multiplexer = val.clone();
                                                        cx.notify();
                                                    }
                                                })),
                                            )
                                        }),
                                    ),
                            ))
                            .when(current_mux.is_some(), |d| {
                                d.child(field_group(
                                    "Multiplexer Session Name",
                                    theme::clean_input(&f.multiplexer_session),
                                ))
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_end()
                                    .gap_3()
                                    .child(div().flex_1().child(field_group(
                                        "Server Status Bar (Linux)",
                                        div()
                                            .w_full()
                                            .p_1()
                                            .rounded_lg()
                                            .bg(theme::c(CHROME))
                                            .border_1()
                                            .border_color(theme::c(LINE))
                                            .flex()
                                            .flex_row()
                                            .gap_1()
                                            .child(
                                                div().flex_1().child(
                                                    Button::new("hf-status-on")
                                                        .with_variant(if status_bar_on {
                                                            gpui_kit::component::button::ButtonVariant::Primary
                                                        } else {
                                                            gpui_kit::component::button::ButtonVariant::Ghost
                                                        })
                                                        .small()
                                                        .w_full()
                                                        .label("Enabled")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            if let Some(ActiveModal::HostForm(
                                                                ref mut m,
                                                            )) = this.modal
                                                            {
                                                                m.status_bar_enabled = true;
                                                            }
                                                            cx.notify();
                                                        })),
                                                ),
                                            )
                                            .child(
                                                div().flex_1().child(
                                                    Button::new("hf-status-off")
                                                        .with_variant(if !status_bar_on {
                                                            gpui_kit::component::button::ButtonVariant::Primary
                                                        } else {
                                                            gpui_kit::component::button::ButtonVariant::Ghost
                                                        })
                                                        .small()
                                                        .w_full()
                                                        .label("Disabled")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            if let Some(ActiveModal::HostForm(
                                                                ref mut m,
                                                            )) = this.modal
                                                            {
                                                                m.status_bar_enabled = false;
                                                            }
                                                            cx.notify();
                                                        })),
                                                ),
                                            ),
                                    )))
                                    .child(div().w(px(140.)).child(field_group(
                                        "Poll (sec)",
                                        theme::clean_input(&f.status_poll_secs),
                                    ))),
                            )
                            .child(field_group(
                                "SSH Agent Forwarding (Off by default)",
                                div()
                                    .w_full()
                                    .p_1()
                                    .rounded_lg()
                                    .bg(theme::c(CHROME))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .flex()
                                    .flex_row()
                                    .gap_1()
                                    .child(
                                        div().flex_1().child(
                                            Button::new("hf-fwd-agent-off")
                                                .with_variant(if !forward_agent_on {
                                                    gpui_kit::component::button::ButtonVariant::Primary
                                                } else {
                                                    gpui_kit::component::button::ButtonVariant::Ghost
                                                })
                                                .small()
                                                .w_full()
                                                .label("Off (Recommended)")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(ActiveModal::HostForm(ref mut m)) =
                                                        this.modal
                                                    {
                                                        m.forward_agent = false;
                                                    }
                                                    cx.notify();
                                                })),
                                        ),
                                    )
                                    .child(
                                        div().flex_1().child(
                                            Button::new("hf-fwd-agent-on")
                                                .with_variant(if forward_agent_on {
                                                    gpui_kit::component::button::ButtonVariant::Danger
                                                } else {
                                                    gpui_kit::component::button::ButtonVariant::Ghost
                                                })
                                                .small()
                                                .w_full()
                                                .label("On (Forward Agent)")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(ActiveModal::HostForm(ref mut m)) =
                                                        this.modal
                                                    {
                                                        m.forward_agent = true;
                                                    }
                                                    cx.notify();
                                                })),
                                        ),
                                    ),
                            ))
                            .when(forward_agent_on, |d| {
                                d.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .px_3()
                                        .py_2()
                                        .rounded_lg()
                                        .bg(theme::hsla(WARN).opacity(0.16))
                                        .border_1()
                                        .border_color(theme::c(WARN))
                                        .flex()
                                        .flex_row()
                                        .items_start()
                                        .gap_2()
                                        .child(
                                            div().flex_shrink_0().mt_0p5().child(theme::icon(
                                                IconName::TriangleAlert,
                                                14.0,
                                                WARN_SOFT,
                                            )),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_xs()
                                                .text_color(theme::c(WARN_SOFT))
                                                .child("Security warning: Agent forwarding lets anyone with root access on the remote server use your local SSH agent while connected. Enable only on hosts you trust."),
                                        ),
                                )
                            })
                            .child(field_group(
                                "AI Agent Access (default: None / invisible)",
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .gap_1()
                                            .p_1()
                                            .rounded_lg()
                                            .bg(theme::c(CHROME))
                                            .border_1()
                                            .border_color(theme::c(LINE))
                                            .children(AgentAccessLevel::ALL.into_iter().map(
                                                |lvl| {
                                                    let eff = current_agent_access
                                                        .effective_for_tags(&host_tags_preview);
                                                    let active = eff == lvl;
                                                    let disabled = form_is_prod
                                                        && lvl == AgentAccessLevel::Auto;
                                                    div().flex_1().child(
                                                        Button::new(SharedString::from(format!(
                                                            "hf-ag-acc-{}",
                                                            lvl.as_str()
                                                        )))
                                                        .with_variant(if active {
                                                            ButtonVariant::Primary
                                                        } else {
                                                            ButtonVariant::Ghost
                                                        })
                                                        .hd_compact()
                                                        .w_full()
                                                        .disabled(disabled)
                                                        .label(lvl.label())
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if let Some(
                                                                    ActiveModal::HostForm(
                                                                        ref mut hf,
                                                                    ),
                                                                ) = this.modal
                                                                {
                                                                    hf.agent_access =
                                                                        lvl.as_str().into();
                                                                }
                                                                cx.notify();
                                                            },
                                                        )),
                                                    )
                                                },
                                            )),
                                    )
                                    .when(form_is_prod, |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::c(WARN_SOFT))
                                                .child("Production-tagged hosts are capped at Ask (Auto is disabled)."),
                                        )
                                    }),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2p5()
                            .px_6()
                            .py_4()
                            .border_t_1()
                            .border_color(theme::c(LINE))
                            .bg(theme::c(CHROME))
                            .child(
                                Button::new("host-cancel")
                                    .ghost()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("host-save")
                                    .primary()
                                    .small()
                                    .label("Save Host")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let Some(ActiveModal::HostForm(hf)) = this.modal.as_ref()
                                        else {
                                            return;
                                        };
                                        let label = label_e.read(cx).value().trim().to_string();
                                        let address = addr_e.read(cx).value().trim().to_string();
                                        let port = port_e
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .parse::<u16>()
                                            .unwrap_or(22);
                                        let username = {
                                            let u = user_e.read(cx).value().trim().to_string();
                                            if u.is_empty() { "root".into() } else { u }
                                        };
                                        let password = {
                                            let p = pass_e.read(cx).value().to_string();
                                            if p.is_empty() { None } else { Some(p) }
                                        };
                                        let tags: Vec<String> = tags_e
                                            .read(cx)
                                            .value()
                                            .split(',')
                                            .map(|s| s.trim().to_string())
                                            .filter(|s| !s.is_empty())
                                            .collect();
                                        let startup_command = {
                                            let c = cmd_e.read(cx).value().trim().to_string();
                                            if c.is_empty() { None } else { Some(c) }
                                        };
                                        let keepalive_interval_secs = keepalive_e
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .parse::<u16>()
                                            .ok()
                                            .filter(|&v| v >= 5);
                                        let multiplexer_session = {
                                            let s =
                                                mux_session_e.read(cx).value().trim().to_string();
                                            if s.is_empty() { None } else { Some(s) }
                                        };
                                        let status_poll_secs = status_poll_e
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .parse::<u32>()
                                            .ok()
                                            .filter(|&v| v >= 2);
                                        let input = HostInput {
                                            id: editing_id.clone(),
                                            label: if label.is_empty() {
                                                address.clone()
                                            } else {
                                                label
                                            },
                                            address,
                                            port,
                                            username,
                                            auth_method: hf.auth_method.clone(),
                                            password,
                                            ssh_key_id: hf.ssh_key_id.clone(),
                                            identity_file_path: hf.identity_file_path.clone(),
                                            jump_host_id: hf.jump_host_id.clone(),
                                            proxy_command: hf.proxy_command.clone(),
                                            group_id: hf.group_id.clone(),
                                            tags,
                                            startup_command,
                                            auto_reconnect: hf.auto_reconnect,
                                            keepalive_interval_secs,
                                            multiplexer: hf.multiplexer.clone(),
                                            multiplexer_session,
                                            status_bar_enabled: hf.status_bar_enabled,
                                            status_poll_secs,
                                            forward_agent: hf.forward_agent,
                                            agent_access: hf.agent_access.clone(),
                                        };
                                        match this.core.db.save_host(input) {
                                            Ok(_) => {
                                                this.modal = None;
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
                    .into_any_element()
            }

            ActiveModal::GroupForm(g) => {
                let name_e = g.name.clone();
                let color = g.color.clone();
                div()
                    .w(px(460.))
                    .p_6()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::c(FG))
                            .child("New Host Group"),
                    )
                    .child(field_group("Group Name", theme::clean_input(&g.name)))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("grp-cancel")
                                    .ghost()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("grp-save")
                                    .primary()
                                    .small()
                                    .label("Create Group")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let name = name_e.read(cx).value().trim().to_string();
                                        if name.is_empty() {
                                            return;
                                        }
                                        if let Err(e) = this.core.db.save_group(
                                            None,
                                            name,
                                            "server".into(),
                                            color.clone(),
                                        ) {
                                            this.banner_error = Some(e.to_string());
                                        } else {
                                            this.modal = None;
                                            this.refresh_vault(cx);
                                        }
                                    })),
                            ),
                    )
                    .into_any_element()
            }

            ActiveModal::ProjectForm(p) => {
                let edit_id = p.editing_id.clone();
                let name_e = p.name.clone();
                let path_e = p.path.clone();
                let path_browse = p.path.clone();
                let shell = p.shell.clone();

                div()
                    .w(px(520.))
                    .p_6()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::c(FG))
                            .child(if edit_id.is_some() {
                                "Edit Project"
                            } else {
                                "New Project"
                            }),
                    )
                    .child(field_group("Project Name", theme::clean_input(&p.name)))
                    .child(field_group(
                        "Folder Path",
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().child(theme::clean_input(&p.path)))
                            .child(
                                Button::new("proj-browse")
                                    .secondary()
                                    .small()
                                    .label("Browse...")
                                    .on_click(cx.listener(move |_this, _, window, cx| {
                                        let rx = cx.prompt_for_paths(PathPromptOptions {
                                            files: false,
                                            directories: true,
                                            multiple: false,
                                            prompt: Some("Select Project Folder".into()),
                                        });
                                        let path_target = path_browse.clone();
                                        cx.spawn_in(window, async move |_this, cx| {
                                            if let Ok(Ok(Some(paths))) = rx.await
                                                && let Some(dir) = paths.into_iter().next()
                                            {
                                                let s = dir.to_string_lossy().to_string();
                                                let _ = cx.update(|window, cx| {
                                                    path_target.update(cx, |st, cx| {
                                                        st.set_value(s, window, cx)
                                                    });
                                                });
                                            }
                                        })
                                        .detach();
                                    })),
                            ),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("proj-cancel")
                                    .ghost()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("proj-save")
                                    .primary()
                                    .small()
                                    .label("Save Project")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let input = ProjectInput {
                                            id: edit_id.clone(),
                                            name: name_e.read(cx).value().to_string(),
                                            path: path_e.read(cx).value().to_string(),
                                            shell: shell.clone(),
                                        };
                                        match this.core.db.save_project(input) {
                                            Ok(_) => {
                                                this.modal = None;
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
                    .into_any_element()
            }

            ActiveModal::KeyGen(kg) => {
                let label_e = kg.label.clone();
                let comment_e = kg.comment.clone();
                let alg = kg.algorithm.clone();

                div()
                    .w(px(500.))
                    .p_6()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::c(FG))
                            .child("Generate SSH Key Pair"),
                    )
                    .child(field_group("Label", theme::clean_input(&kg.label)))
                    .child(field_group(
                        "Algorithm",
                        div()
                            .flex()
                            .flex_row()
                            .gap_1()
                            .p_1()
                            .rounded_lg()
                            .bg(theme::c(CHROME))
                            .border_1()
                            .border_color(theme::c(LINE))
                            .children(["ed25519", "ecdsa", "rsa"].into_iter().map(|a| {
                                let active = alg == a;
                                div().flex_1().child(
                                    Button::new(SharedString::from(format!("alg-{a}")))
                                        .with_variant(if active {
                                            gpui_kit::component::button::ButtonVariant::Primary
                                        } else {
                                            gpui_kit::component::button::ButtonVariant::Ghost
                                        })
                                        .small()
                                        .w_full()
                                        .label(a.to_uppercase())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(ActiveModal::KeyGen(ref mut k)) = this.modal
                                            {
                                                k.algorithm = a.into();
                                                cx.notify();
                                            }
                                        })),
                                )
                            })),
                    ))
                    .child(field_group("Comment", theme::clean_input(&kg.comment)))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("kg-cancel")
                                    .ghost()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("kg-create")
                                    .primary()
                                    .small()
                                    .label("Generate")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let label = label_e.read(cx).value().trim().to_string();
                                        let comment = comment_e.read(cx).value().trim().to_string();
                                        if label.is_empty() {
                                            return;
                                        }
                                        match this.core.db.create_generated_ssh_key(
                                            label,
                                            alg.clone(),
                                            comment,
                                        ) {
                                            Ok(_) => {
                                                this.modal = None;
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
                    .into_any_element()
            }

            ActiveModal::KeyImport(ki) => {
                let label_e = ki.label.clone();
                let pem_e = ki.pem.clone();
                let pass_e = ki.passphrase.clone();

                div()
                    .w(px(560.))
                    .p_6()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::c(FG))
                            .child("Import OpenSSH Private Key"),
                    )
                    .child(field_group("Label", theme::clean_input(&ki.label)))
                    .child(field_group(
                        "Private Key PEM",
                        theme::clean_textarea(&ki.pem, 160.0),
                    ))
                    .child(field_group(
                        "Passphrase (if encrypted)",
                        theme::clean_input(&ki.passphrase),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("ki-cancel")
                                    .ghost()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ki-import")
                                    .primary()
                                    .small()
                                    .label("Import Key")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let label = label_e.read(cx).value().trim().to_string();
                                        let pem = pem_e.read(cx).value().to_string();
                                        let pass = {
                                            let s = pass_e.read(cx).value().to_string();
                                            if s.is_empty() { None } else { Some(s) }
                                        };
                                        match this.core.db.import_ssh_key(label, pem, pass) {
                                            Ok(_) => {
                                                this.modal = None;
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
                    .into_any_element()
            }

            ActiveModal::KeyExport(ke) => {
                let target = ke.target.clone();
                let pass_e = ke.passphrase.clone();
                let confirm_e = ke.confirm_passphrase.clone();
                let title = match &target {
                    Some((_, lbl)) => format!("Export Key \"{lbl}\""),
                    None => "Backup All Keychain Keys".into(),
                };

                div()
                    .w(px(500.))
                    .p_6()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::c(FG))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::c(MUTED))
                            .child("Exported private keys are locked to current-user permissions (0600 / owner-only ACL)."),
                    )
                    .child(field_group(
                        "Passphrase (optional)",
                        theme::clean_input(&ke.passphrase),
                    ))
                    .child(field_group(
                        "Confirm Passphrase",
                        theme::clean_input(&ke.confirm_passphrase),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("ke-cancel")
                                    .ghost()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ke-go")
                                    .primary()
                                    .small()
                                    .label("Choose Destination & Export")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let pw = pass_e.read(cx).value().to_string();
                                        let confirm = confirm_e.read(cx).value().to_string();
                                        if pw != confirm {
                                            this.banner_error =
                                                Some("Passphrases do not match.".into());
                                            cx.notify();
                                            return;
                                        }
                                        let opt_pw = if pw.is_empty() { None } else { Some(pw) };
                                        let start_dir = std::path::PathBuf::from(termivex_core::sftp_manager::get_default_local_dir());
                                        match target.clone() {
                                            Some((kid, lbl)) => {
                                                let default_name = key_export::key_file_name(&lbl);
                                                let rx = cx.prompt_for_new_path(
                                                    &start_dir,
                                                    Some(&default_name),
                                                );
                                                cx.spawn(async move |this, cx| {
                                                    if let Ok(Ok(Some(dest))) = rx.await {
                                                        let _ = this.update(cx, |this, cx| {
                                                            match key_export::export_key_to(
                                                                &this.core.db,
                                                                &kid,
                                                                &dest,
                                                                opt_pw.as_deref(),
                                                            ) {
                                                                Ok(pub_p) => {
                                                                    this.modal = None;
                                                                    this.banner_info = Some(format!(
                                                                        "Exported key + {}",
                                                                        pub_p.display()
                                                                    ));
                                                                }
                                                                Err(e) => {
                                                                    this.banner_error =
                                                                        Some(e.to_string());
                                                                }
                                                            }
                                                            cx.notify();
                                                        });
                                                    }
                                                })
                                                .detach();
                                            }
                                            None => {
                                                let rx = cx.prompt_for_paths(PathPromptOptions {
                                                    files: false,
                                                    directories: true,
                                                    multiple: false,
                                                    prompt: Some("Select Key Backup Folder".into()),
                                                });
                                                cx.spawn(async move |this, cx| {
                                                    if let Ok(Ok(Some(paths))) = rx.await
                                                        && let Some(dir) = paths.into_iter().next()
                                                    {
                                                        let _ = this.update(cx, |this, cx| {
                                                            match key_export::backup_all_keys(
                                                                &this.core.db,
                                                                &dir,
                                                                opt_pw.as_deref(),
                                                            ) {
                                                                Ok((f, n)) => {
                                                                    this.modal = None;
                                                                    this.banner_info = Some(format!(
                                                                        "Backed up {n} key(s) to {}",
                                                                        f.display()
                                                                    ));
                                                                }
                                                                Err(e) => {
                                                                    this.banner_error =
                                                                        Some(e.to_string());
                                                                }
                                                            }
                                                            cx.notify();
                                                        });
                                                    }
                                                })
                                                .detach();
                                            }
                                        }
                                    })),
                            ),
                    )
                    .into_any_element()
            }

            ActiveModal::ForwardForm(ff) => {
                let label_e = ff.label.clone();
                let bind_a = ff.bind_address.clone();
                let bind_p = ff.bind_port.clone();
                let tgt_a = ff.target_address.clone();
                let tgt_p = ff.target_port.clone();
                let ftype = ff.forward_type.clone();
                let host_id = ff.host_id.clone();
                let picker_open = ff.host_picker_open;
                let host_search_e = ff.host_search.clone();

                let selected_host_display: Option<(String, String, bool)> =
                    if let Some(alias) = host_id.strip_prefix("sshcfg:") {
                        self.ssh_config_hosts
                            .iter()
                            .find(|h| h.alias.eq_ignore_ascii_case(alias))
                            .map(|h| {
                                (
                                    h.alias.clone(),
                                    format!(
                                        "{}@{}:{}",
                                        h.user.as_deref().unwrap_or("root"),
                                        h.hostname,
                                        h.port
                                    ),
                                    h.is_cloudflare,
                                )
                            })
                    } else {
                        self.hosts.iter().find(|h| h.id == host_id).map(|h| {
                            (
                                h.label.clone(),
                                format!("{}@{}:{}", h.username, h.address, h.port),
                                false,
                            )
                        })
                    };

                let search_q = ff.host_search.read(cx).value().trim().to_lowercase();
                let vault_opts: Vec<_> = if picker_open {
                    self.hosts
                        .iter()
                        .filter(|h| {
                            search_q.is_empty()
                                || h.label.to_lowercase().contains(&search_q)
                                || h.address.to_lowercase().contains(&search_q)
                                || h.username.to_lowercase().contains(&search_q)
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                let sshcfg_opts: Vec<_> = if picker_open {
                    self.ssh_config_hosts
                        .iter()
                        .filter(|h| {
                            search_q.is_empty()
                                || h.alias.to_lowercase().contains(&search_q)
                                || h.hostname.to_lowercase().contains(&search_q)
                                || h.user
                                    .as_deref()
                                    .unwrap_or("")
                                    .to_lowercase()
                                    .contains(&search_q)
                                || (h.is_cloudflare && "cloudflare".contains(&search_q))
                        })
                        .collect()
                } else {
                    Vec::new()
                };

                div()
                    .w(px(560.))
                    .max_h(px(760.))
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .shadow_lg()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px_6()
                            .py_4()
                            .border_b_1()
                            .border_color(theme::c(LINE))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(FG))
                                    .child("New Port Forwarding Tunnel"),
                            )
                            .child(
                                Button::new("ff-x-close")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::X))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_modal(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .px_6()
                            .py_5()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .child(field_group("Label", theme::clean_input(&ff.label)))
                            .child(field_group(
                                "SSH Host",
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    // Dropdown Trigger (same clean UX as SFTP Host Selector)
                                    .child(
                                        div()
                                            .id("pf-host-dropdown-btn")
                                            .w_full()
                                            .h(px(40.))
                                            .px_3()
                                            .rounded_lg()
                                            .bg(theme::c(CHROME))
                                            .border_1()
                                            .border_color(if picker_open {
                                                theme::c(ACCENT)
                                            } else {
                                                theme::c(LINE)
                                            })
                                            .cursor_pointer()
                                            .hover(|d| d.border_color(theme::c(ACCENT)))
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap_2p5()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if let Some(ActiveModal::ForwardForm(ref mut m)) =
                                                    this.modal
                                                {
                                                    m.host_picker_open = !m.host_picker_open;
                                                    if m.host_picker_open {
                                                        host_search_e.update(cx, |s, cx| {
                                                            s.focus(window, cx)
                                                        });
                                                    }
                                                }
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_2p5()
                                                    .child(theme::icon(
                                                        if selected_host_display
                                                            .as_ref()
                                                            .is_some_and(|x| x.2)
                                                        {
                                                            IconName::Cloud
                                                        } else {
                                                            IconName::Server
                                                        },
                                                        15.0,
                                                        ACCENT_SOFT,
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if selected_host_display.is_some() {
                                                                theme::c(FG)
                                                            } else {
                                                                theme::c(MUTED)
                                                            })
                                                            .truncate()
                                                            .child(
                                                                selected_host_display
                                                                    .as_ref()
                                                                    .map(|(n, _, _)| n.clone())
                                                                    .unwrap_or_else(|| {
                                                                        "Select an SSH host...".into()
                                                                    }),
                                                            ),
                                                    )
                                                    .when_some(selected_host_display, |d, (_, ep, _)| {
                                                        d.child(
                                                            div()
                                                                .text_xs()
                                                                .font_family(theme::mono_font())
                                                                .text_color(theme::c(MUTED))
                                                                .truncate()
                                                                .child(ep),
                                                        )
                                                    }),
                                            )
                                            .child(theme::icon(
                                                if picker_open {
                                                    IconName::ChevronDown
                                                } else {
                                                    IconName::ChevronRight
                                                },
                                                14.0,
                                                MUTED,
                                            )),
                                    )
                                    // Expandable searchable host list (scales to hundreds of hosts!)
                                    .when(picker_open, |d| {
                                        d.child(
                                            div()
                                                .rounded_xl()
                                                .bg(theme::c(CANVAS))
                                                .border_1()
                                                .border_color(theme::c(LINE))
                                                .overflow_hidden()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .p_2p5()
                                                        .border_b_1()
                                                        .border_color(theme::c(LINE))
                                                        .child(theme::search_input(&ff.host_search)),
                                                )
                                                .child(
                                                    div()
                                                        .id("pf-host-picker-scroll")
                                                        .h(px(210.))
                                                        .min_h_0()
                                                        .overflow_y_scroll()
                                                        .on_scroll(|_, _, cx| {
                                                            cx.stop_propagation();
                                                        })
                                                        .p_2()
                                                        .flex()
                                                        .flex_col()
                                                        .gap_1()
                                                        .when(
                                                            vault_opts.is_empty()
                                                                && sshcfg_opts.is_empty(),
                                                            |d| {
                                                                d.child(
                                                                    div()
                                                                        .py_6()
                                                                        .text_center()
                                                                        .text_xs()
                                                                        .text_color(theme::c(MUTED))
                                                                        .child("No matching hosts"),
                                                                )
                                                            },
                                                        )
                                                        .when(!vault_opts.is_empty(), |d| {
                                                            d.child(
                                                                div()
                                                                    .px_2()
                                                                    .pt_1()
                                                                    .text_xs()
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(theme::c(MUTED))
                                                                    .child(format!(
                                                                        "SAVED VAULT ({})",
                                                                        vault_opts.len()
                                                                    )),
                                                            )
                                                            .children(vault_opts.into_iter().map(
                                                                |h| {
                                                                    let hid = h.id.clone();
                                                                    let is_sel = host_id == h.id;
                                                                    let is_key = h.auth_method == "key";
                                                                    div()
                                                                        .id(SharedString::from(
                                                                            format!("pf-v-{}", h.id),
                                                                        ))
                                                                        .flex()
                                                                        .flex_row()
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .gap_2()
                                                                        .px_2p5()
                                                                        .py_2()
                                                                        .rounded_lg()
                                                                        .cursor_pointer()
                                                                        .when(is_sel, |d| {
                                                                            d.bg(theme::c(
                                                                                theme::RAISED,
                                                                            ))
                                                                        })
                                                                        .hover(|d| {
                                                                            d.bg(theme::c(
                                                                                theme::RAISED,
                                                                            ))
                                                                        })
                                                                        .on_click(cx.listener(
                                                                            move |this, _, _, cx| {
                                                                                if let Some(
                                                                                    ActiveModal::ForwardForm(
                                                                                        ref mut m,
                                                                                    ),
                                                                                ) = this.modal
                                                                                {
                                                                                    m.host_id =
                                                                                        hid.clone();
                                                                                    m.host_picker_open =
                                                                                        false;
                                                                                }
                                                                                cx.notify();
                                                                            },
                                                                        ))
                                                                        .child(
                                                                            div()
                                                                                .flex_1()
                                                                                .min_w_0()
                                                                                .flex()
                                                                                .flex_row()
                                                                                .items_center()
                                                                                .gap_2()
                                                                                .child(theme::icon(
                                                                                    if is_key {
                                                                                        IconName::KeyRound
                                                                                    } else {
                                                                                        IconName::Server
                                                                                    },
                                                                                    14.0,
                                                                                    if is_key {
                                                                                        INFO_SOFT
                                                                                    } else {
                                                                                        ACCENT_SOFT
                                                                                    },
                                                                                ))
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
                                                                                                .child(h.label.clone()),
                                                                                        )
                                                                                        .child(
                                                                                            div()
                                                                                                .text_xs()
                                                                                                .font_family(theme::mono_font())
                                                                                                .text_color(theme::c(MUTED))
                                                                                                .truncate()
                                                                                                .child(format!(
                                                                                                    "{}@{}:{}",
                                                                                                    h.username,
                                                                                                    h.address,
                                                                                                    h.port
                                                                                                )),
                                                                                        ),
                                                                                ),
                                                                        )
                                                                        .when(is_sel, |d| {
                                                                            d.child(
                                                                                div()
                                                                                    .w(px(7.))
                                                                                    .h(px(7.))
                                                                                    .rounded_full()
                                                                                    .bg(theme::c(ACCENT)),
                                                                            )
                                                                        })
                                                                },
                                                            ))
                                                        })
                                                        .when(!sshcfg_opts.is_empty(), |d| {
                                                            d.child(
                                                                div()
                                                                    .px_2()
                                                                    .pt_2()
                                                                    .text_xs()
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(theme::c(MUTED))
                                                                    .child(format!(
                                                                        "~/.SSH/CONFIG ({})",
                                                                        sshcfg_opts.len()
                                                                    )),
                                                            )
                                                            .children(sshcfg_opts.into_iter().map(
                                                                |h| {
                                                                    let hid =
                                                                        format!("sshcfg:{}", h.alias);
                                                                    let is_sel = host_id == hid;
                                                                    div()
                                                                        .id(SharedString::from(
                                                                            format!(
                                                                                "pf-c-{}",
                                                                                h.alias
                                                                            ),
                                                                        ))
                                                                        .flex()
                                                                        .flex_row()
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .gap_2()
                                                                        .px_2p5()
                                                                        .py_2()
                                                                        .rounded_lg()
                                                                        .cursor_pointer()
                                                                        .when(is_sel, |d| {
                                                                            d.bg(theme::c(
                                                                                theme::RAISED,
                                                                            ))
                                                                        })
                                                                        .hover(|d| {
                                                                            d.bg(theme::c(
                                                                                theme::RAISED,
                                                                            ))
                                                                        })
                                                                        .on_click(cx.listener(
                                                                            move |this, _, _, cx| {
                                                                                if let Some(
                                                                                    ActiveModal::ForwardForm(
                                                                                        ref mut m,
                                                                                    ),
                                                                                ) = this.modal
                                                                                {
                                                                                    m.host_id =
                                                                                        hid.clone();
                                                                                    m.host_picker_open =
                                                                                        false;
                                                                                }
                                                                                cx.notify();
                                                                            },
                                                                        ))
                                                                        .child(
                                                                            div()
                                                                                .flex_1()
                                                                                .min_w_0()
                                                                                .flex()
                                                                                .flex_row()
                                                                                .items_center()
                                                                                .gap_2()
                                                                                .child(theme::icon(
                                                                                    if h.is_cloudflare {
                                                                                        IconName::Cloud
                                                                                    } else {
                                                                                        IconName::Server
                                                                                    },
                                                                                    14.0,
                                                                                    if h.is_cloudflare {
                                                                                        ACCENT_SOFT
                                                                                    } else {
                                                                                        INFO_SOFT
                                                                                    },
                                                                                ))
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
                                                                                                .child(h.alias.clone()),
                                                                                        )
                                                                                        .child(
                                                                                            div()
                                                                                                .text_xs()
                                                                                                .font_family(theme::mono_font())
                                                                                                .text_color(theme::c(MUTED))
                                                                                                .truncate()
                                                                                                .child(format!(
                                                                                                    "{}@{}:{}",
                                                                                                    h.user
                                                                                                        .as_deref()
                                                                                                        .unwrap_or("root"),
                                                                                                    h.hostname,
                                                                                                    h.port
                                                                                                )),
                                                                                        ),
                                                                                ),
                                                                        )
                                                                        .when(is_sel, |d| {
                                                                            d.child(
                                                                                div()
                                                                                    .w(px(7.))
                                                                                    .h(px(7.))
                                                                                    .rounded_full()
                                                                                    .bg(theme::c(ACCENT)),
                                                                            )
                                                                        })
                                                                },
                                                            ))
                                                        }),
                                                ),
                                        )
                                    }),
                            ))
                            .child(field_group(
                                "Tunnel Type",
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap_1p5()
                                    .p_1()
                                    .rounded_lg()
                                    .bg(theme::c(CHROME))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .children(["local", "remote", "dynamic"].into_iter().map(|t| {
                                        let active = ftype == t;
                                        div().flex_1().child(
                                            Button::new(SharedString::from(format!("pf-t-{t}")))
                                                .with_variant(if active {
                                                    gpui_kit::component::button::ButtonVariant::Primary
                                                } else {
                                                    gpui_kit::component::button::ButtonVariant::Ghost
                                                })
                                                .small()
                                                .w_full()
                                                .label(t.to_uppercase())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if let Some(ActiveModal::ForwardForm(
                                                        ref mut m,
                                                    )) = this.modal
                                                    {
                                                        m.forward_type = t.into();
                                                        cx.notify();
                                                    }
                                                })),
                                        )
                                    })),
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap_3()
                                    .child(div().flex_1().child(field_group(
                                        "Bind Address",
                                        theme::clean_input(&ff.bind_address),
                                    )))
                                    .child(div().w(px(120.)).child(field_group(
                                        "Bind Port",
                                        theme::clean_input(&ff.bind_port),
                                    ))),
                            )
                            .when(ftype != "dynamic", |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .gap_3()
                                        .child(div().flex_1().child(field_group(
                                            "Target Address",
                                            theme::clean_input(&ff.target_address),
                                        )))
                                        .child(div().w(px(120.)).child(field_group(
                                            "Target Port",
                                            theme::clean_input(&ff.target_port),
                                        ))),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2p5()
                            .px_6()
                            .py_4()
                            .border_t_1()
                            .border_color(theme::c(LINE))
                            .bg(theme::c(CHROME))
                            .child(
                                Button::new("ff-cancel")
                                    .ghost()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ff-save")
                                    .primary()
                                    .small()
                                    .label("Save Rule")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if host_id.is_empty() {
                                            this.banner_error =
                                                Some("Select an SSH host first.".into());
                                            cx.notify();
                                            return;
                                        }
                                        let bp = bind_p
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .parse::<u16>()
                                            .unwrap_or(8080);
                                        let tp = tgt_p
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .parse::<u16>()
                                            .unwrap_or(80);
                                        let lbl = label_e.read(cx).value().trim().to_string();
                                        let input = PortForwardInput {
                                            id: None,
                                            label: if lbl.is_empty() {
                                                format!("{} :{bp}", ftype.to_uppercase())
                                            } else {
                                                lbl
                                            },
                                            host_id: host_id.clone(),
                                            forward_type: ftype.clone(),
                                            bind_address: bind_a.read(cx).value().to_string(),
                                            bind_port: bp,
                                            target_address: tgt_a.read(cx).value().to_string(),
                                            target_port: tp,
                                        };
                                        match this.core.db.save_port_forward(input) {
                                            Ok(_) => {
                                                this.modal = None;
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
                    .into_any_element()
            }

            ActiveModal::SnippetForm(sf) => {
                let label_e = sf.label.clone();
                let cat_e = sf.category.clone();
                let cmd_e = sf.command.clone();
                div()
                    .w(px(520.))
                    .p_6()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::c(FG))
                            .child("New Command Snippet"),
                    )
                    .child(field_group("Label", theme::clean_input(&sf.label)))
                    .child(field_group("Category", theme::clean_input(&sf.category)))
                    .child(field_group(
                        "Command",
                        theme::clean_textarea(&sf.command, 110.0),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("sn-cancel")
                                    .ghost()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("sn-save")
                                    .primary()
                                    .small()
                                    .label("Save Snippet")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let label = label_e.read(cx).value().trim().to_string();
                                        let cmd = cmd_e.read(cx).value().trim().to_string();
                                        let cat = cat_e.read(cx).value().trim().to_string();
                                        if label.is_empty() || cmd.is_empty() {
                                            return;
                                        }
                                        if let Err(e) = this.core.db.save_snippet(
                                            None,
                                            label,
                                            cmd,
                                            if cat.is_empty() {
                                                "General".into()
                                            } else {
                                                cat
                                            },
                                        ) {
                                            this.banner_error = Some(e.to_string());
                                        } else {
                                            this.modal = None;
                                            this.refresh_vault(cx);
                                        }
                                    })),
                            ),
                    )
                    .into_any_element()
            }

            ActiveModal::VaultTransfer(vt) => {
                let mode = vt.mode;
                let pass_e = vt.passphrase.clone();
                let confirm_e = vt.confirm_passphrase.clone();
                let selected_path = vt.selected_path.clone();
                let inline_err = vt.error_msg.clone();
                let is_export = mode == VaultTransferMode::Export;
                let selected_display = selected_path
                    .as_deref()
                    .and_then(|p| p.rsplit(['/', '\\']).next())
                    .map(|s| s.to_string());

                div()
                    .w(px(520.))
                    .p_6()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(FG))
                                    .child(if is_export {
                                        "Backup Encrypted Vault (.tvex)"
                                    } else {
                                        "Restore Encrypted Vault (.tvex / .tvault)"
                                    }),
                            )
                            .child(
                                Button::new("vt-x-close")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::X))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::c(MUTED))
                            .child(if is_export {
                                "Sealed with Argon2id + ChaCha20-Poly1305. Safe to transfer across devices."
                            } else {
                                "Supports both Termivex (.tvex) and legacy Terminux (.tvault) backups without overwriting local edits."
                            }),
                    )
                    .when(!is_export, |d| {
                        d.child(field_group(
                            "Backup File (.tvex / .tvault)",
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h(px(38.))
                                        .px_3()
                                        .rounded_lg()
                                        .bg(theme::c(CHROME))
                                        .border_1()
                                        .border_color(theme::c(LINE))
                                        .flex()
                                        .items_center()
                                        .text_xs()
                                        .font_family(theme::mono_font())
                                        .text_color(if selected_display.is_some() {
                                            theme::c(FG)
                                        } else {
                                            theme::c(MUTED)
                                        })
                                        .truncate()
                                        .child(
                                            selected_display
                                                .clone()
                                                .unwrap_or_else(|| "No file selected yet...".into()),
                                        ),
                                )
                                .child(
                                    Button::new("vt-browse-import")
                                        .secondary()
                                        .small()
                                        .icon(Icon::new(IconName::FolderOpen))
                                        .label("Browse...")
                                        .on_click(cx.listener(|_this, _, _, cx| {
                                            let rx = cx.prompt_for_paths(PathPromptOptions {
                                                files: true,
                                                directories: false,
                                                multiple: false,
                                                prompt: Some(
                                                    "Select Vault Backup (.tvex or .tvault)".into(),
                                                ),
                                            });
                                            cx.spawn(async move |this, cx| {
                                                let picked = rx.await;
                                                let _ = this.update(cx, |this, cx| {
                                                    if let Some(ActiveModal::VaultTransfer(
                                                        ref mut m,
                                                    )) = this.modal
                                                    {
                                                        match picked {
                                                            Ok(Ok(Some(paths))) => {
                                                                if let Some(p) =
                                                                    paths.into_iter().next()
                                                                {
                                                                    m.selected_path = Some(
                                                                        p.to_string_lossy()
                                                                            .to_string(),
                                                                    );
                                                                    m.error_msg = None;
                                                                }
                                                            }
                                                            Ok(Err(e)) => {
                                                                m.error_msg = Some(format!(
                                                                    "Could not open file picker: {e}"
                                                                ));
                                                            }
                                                            _ => {}
                                                        }
                                                    }
                                                    cx.notify();
                                                });
                                            })
                                            .detach();
                                        })),
                                ),
                        ))
                    })
                    .child(field_group("Passphrase", theme::clean_input(&vt.passphrase)))
                    .when(is_export, |d| {
                        d.child(field_group(
                            "Confirm Passphrase",
                            theme::clean_input(&vt.confirm_passphrase),
                        ))
                    })
                    .when_some(inline_err, |d, err| {
                        d.child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded_lg()
                                .bg(theme::c(CHROME))
                                .border_1()
                                .border_color(theme::c(DANGER))
                                .text_xs()
                                .text_color(theme::c(DANGER_SOFT))
                                .child(err),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .pt_1()
                            .child(
                                Button::new("vt-cancel")
                                    .ghost()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("vt-go")
                                    .primary()
                                    .small()
                                    .label(if is_export {
                                        "Choose File & Export"
                                    } else if selected_path.is_some() {
                                        "Import Vault"
                                    } else {
                                        "Choose File & Import"
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let pw = pass_e.read(cx).value().to_string();
                                        if is_export {
                                            if pw.is_empty() {
                                                if let Some(ActiveModal::VaultTransfer(ref mut m)) =
                                                    this.modal
                                                {
                                                    m.error_msg =
                                                        Some("Enter a passphrase first.".into());
                                                }
                                                cx.notify();
                                                return;
                                            }
                                            if pw != confirm_e.read(cx).value().as_ref() {
                                                if let Some(ActiveModal::VaultTransfer(ref mut m)) =
                                                    this.modal
                                                {
                                                    m.error_msg =
                                                        Some("Passphrases do not match.".into());
                                                }
                                                cx.notify();
                                                return;
                                            }
                                            let start_dir = std::path::PathBuf::from(termivex_core::sftp_manager::get_default_local_dir());
                                            let rx = cx.prompt_for_new_path(
                                                &start_dir,
                                                Some("termivex-backup.tvex"),
                                            );
                                            cx.spawn(async move |this, cx| {
                                                let picked = rx.await;
                                                let _ = this.update(cx, |this, cx| {
                                                    match picked {
                                                        Ok(Ok(Some(path))) => {
                                                            match vault_transfer::export_vault_file(
                                                                &this.core.db,
                                                                &path,
                                                                &pw,
                                                            ) {
                                                                Ok(s) => {
                                                                    this.modal = None;
                                                                    this.banner_info = Some(format!(
                                                                        "Exported {} hosts, {} keys, {} projects to {}",
                                                                        s.hosts,
                                                                        s.ssh_keys,
                                                                        s.projects,
                                                                        path.display()
                                                                    ));
                                                                }
                                                                Err(e) => {
                                                                    if let Some(
                                                                        ActiveModal::VaultTransfer(
                                                                            ref mut m,
                                                                        ),
                                                                    ) = this.modal
                                                                    {
                                                                        m.error_msg =
                                                                            Some(e.to_string());
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        Ok(Err(e)) => {
                                                            if let Some(
                                                                ActiveModal::VaultTransfer(
                                                                    ref mut m,
                                                                ),
                                                            ) = this.modal
                                                            {
                                                                m.error_msg = Some(format!(
                                                                    "Could not open save dialog: {e}"
                                                                ));
                                                            }
                                                        }
                                                        _ => {}
                                                    }
                                                    cx.notify();
                                                });
                                            })
                                            .detach();
                                        } else if let Some(ref existing) = selected_path {
                                            if pw.is_empty() {
                                                if let Some(ActiveModal::VaultTransfer(ref mut m)) =
                                                    this.modal
                                                {
                                                    m.error_msg = Some(
                                                        "Enter the vault backup passphrase.".into(),
                                                    );
                                                }
                                                cx.notify();
                                                return;
                                            }
                                            let path = std::path::PathBuf::from(existing);
                                            match vault_transfer::import_vault_file(
                                                &this.core.db,
                                                &path,
                                                &pw,
                                            ) {
                                                Ok(s) => {
                                                    this.modal = None;
                                                    this.refresh_vault(cx);
                                                    this.banner_info = Some(format!(
                                                        "Imported {} hosts, {} keys, {} projects ({} skipped)",
                                                        s.hosts, s.ssh_keys, s.projects, s.skipped
                                                    ));
                                                }
                                                Err(e) => {
                                                    if let Some(ActiveModal::VaultTransfer(
                                                        ref mut m,
                                                    )) = this.modal
                                                    {
                                                        m.error_msg = Some(e.to_string());
                                                    }
                                                }
                                            }
                                            cx.notify();
                                        } else {
                                            // No file picked yet: open native file picker right away!
                                            let rx = cx.prompt_for_paths(PathPromptOptions {
                                                files: true,
                                                directories: false,
                                                multiple: false,
                                                prompt: Some(
                                                    "Select Vault Backup (.tvex or .tvault)".into(),
                                                ),
                                            });
                                            cx.spawn(async move |this, cx| {
                                                let picked = rx.await;
                                                let _ = this.update(cx, |this, cx| {
                                                    match picked {
                                                        Ok(Ok(Some(paths))) => {
                                                            if let Some(path) =
                                                                paths.into_iter().next()
                                                            {
                                                                if pw.is_empty() {
                                                                    if let Some(
                                                                        ActiveModal::VaultTransfer(
                                                                            ref mut m,
                                                                        ),
                                                                    ) = this.modal
                                                                    {
                                                                        m.selected_path = Some(
                                                                            path.to_string_lossy()
                                                                                .to_string(),
                                                                        );
                                                                        m.error_msg = Some(
                                                                            "File selected. Enter your passphrase and click Import Vault.".into(),
                                                                        );
                                                                    }
                                                                } else {
                                                                    match vault_transfer::import_vault_file(
                                                                        &this.core.db,
                                                                        &path,
                                                                        &pw,
                                                                    ) {
                                                                        Ok(s) => {
                                                                            this.modal = None;
                                                                            this.refresh_vault(cx);
                                                                            this.banner_info = Some(format!(
                                                                                "Imported {} hosts, {} keys, {} projects ({} skipped)",
                                                                                s.hosts, s.ssh_keys, s.projects, s.skipped
                                                                            ));
                                                                        }
                                                                        Err(e) => {
                                                                            if let Some(
                                                                                ActiveModal::VaultTransfer(
                                                                                    ref mut m,
                                                                                ),
                                                                            ) = this.modal
                                                                            {
                                                                                m.selected_path = Some(
                                                                                    path.to_string_lossy()
                                                                                        .to_string(),
                                                                                );
                                                                                m.error_msg = Some(
                                                                                    e.to_string(),
                                                                                );
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        Ok(Err(e)) => {
                                                            if let Some(
                                                                ActiveModal::VaultTransfer(
                                                                    ref mut m,
                                                                ),
                                                            ) = this.modal
                                                            {
                                                                m.error_msg = Some(format!(
                                                                    "Could not open file picker: {e}"
                                                                ));
                                                            }
                                                        }
                                                        _ => {}
                                                    }
                                                    cx.notify();
                                                });
                                            })
                                            .detach();
                                        }
                                    })),
                            ),
                    )
                    .into_any_element()
            }

            ActiveModal::HostKeyVerify(prompt) => {
                let req_save = prompt.request_id.clone();
                let req_once = prompt.request_id.clone();
                let req_reject = prompt.request_id.clone();
                let is_mismatch = prompt.existing_fingerprint.is_some();

                div()
                    .w(px(520.))
                    .p_5()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_2()
                    .border_color(if is_mismatch {
                        theme::c(DANGER)
                    } else {
                        theme::c(ACCENT)
                    })
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(if is_mismatch {
                                theme::icon(IconName::ShieldAlert, 18.0, DANGER_SOFT)
                            } else {
                                theme::icon(IconName::Shield, 18.0, WARN_SOFT)
                            })
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(if is_mismatch {
                                        theme::c(DANGER_SOFT)
                                    } else {
                                        theme::c(WARN_SOFT)
                                    })
                                    .child(if is_mismatch {
                                        "WARNING: SSH HOST KEY CHANGED (POSSIBLE MITM)"
                                    } else {
                                        "Verify SSH Server Host Key"
                                    }),
                            ),
                    )
                    .child(div().text_xs().text_color(theme::c(SOFT)).child(format!(
                        "Server: {}:{} ({})",
                        prompt.host, prompt.port, prompt.algorithm
                    )))
                    .child(
                        div()
                            .p_3()
                            .rounded_md()
                            .bg(theme::c(CHROME))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child("Presented Fingerprint:"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(theme::mono_font())
                                    .text_color(theme::c(FG))
                                    .child(prompt.fingerprint.clone()),
                            )
                            .when_some(prompt.existing_fingerprint.clone(), |d, prev| {
                                d.child(
                                    div()
                                        .mt_2()
                                        .text_xs()
                                        .text_color(theme::c(DANGER_SOFT))
                                        .child("Previously Trusted Fingerprint:"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_family(theme::mono_font())
                                        .text_color(theme::c(DANGER_SOFT))
                                        .child(prev),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("hk-reject")
                                    .danger()
                                    .small()
                                    .label("Reject Connection")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.core
                                            .host_keys
                                            .resolve(&req_reject, HostKeyDecision::Reject);
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("hk-once")
                                    .secondary()
                                    .small()
                                    .label("Trust Once")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.core
                                            .host_keys
                                            .resolve(&req_once, HostKeyDecision::TrustOnce);
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("hk-save")
                                    .primary()
                                    .small()
                                    .label("Trust & Save")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.core
                                            .host_keys
                                            .resolve(&req_save, HostKeyDecision::TrustAndSave);
                                        this.modal = None;
                                        this.refresh_vault(cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }

            ActiveModal::UnsavedClose(uc) => {
                let target_tab = uc.target_tab_id.clone();
                let target_tab_save = uc.target_tab_id.clone();
                div()
                    .w(px(440.))
                    .p_5()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::c(FG))
                            .child("Unsaved Files"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::c(MUTED))
                            .child("The following files in the Files panel have unsaved changes:"),
                    )
                    .child(
                        div()
                            .p_2()
                            .rounded_md()
                            .bg(theme::c(CHROME))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(uc.dirty_files.iter().map(|f| {
                                div()
                                    .text_xs()
                                    .font_family(theme::mono_font())
                                    .text_color(theme::c(ACCENT_SOFT))
                                    .child(f.clone())
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("uc-cancel")
                                    .ghost()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("uc-discard")
                                    .danger()
                                    .small()
                                    .label("Discard & Close")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.modal = None;
                                        if let Some(ref tid) = target_tab {
                                            this.force_close_tab(tid.clone(), cx);
                                        } else {
                                            window.remove_window();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("uc-save")
                                    .primary()
                                    .small()
                                    .label("Save All & Close")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let ok = this
                                            .save_all_dirty_files(target_tab_save.as_deref(), cx);
                                        if ok {
                                            this.modal = None;
                                            if let Some(ref tid) = target_tab_save {
                                                this.force_close_tab(tid.clone(), cx);
                                            } else {
                                                window.remove_window();
                                            }
                                        }
                                    })),
                            ),
                    )
                    .into_any_element()
            }

            ActiveModal::UpdateDetails => {
                let can_self_replace = matches!(
                    termivex_updater::detect_install_capability(),
                    termivex_updater::InstallCapability::SelfReplaceable
                );

                let (title, body, release_opt, progress_opt, downloaded_opt, show_retry) =
                    match &self.updater_state {
                        UpdaterUiState::Checking => (
                            "Checking for Updates...".into(),
                            format!(
                                "Current version: v{}. Querying latest release...",
                                env!("CARGO_PKG_VERSION")
                            ),
                            None,
                            None,
                            None,
                            false,
                        ),
                        UpdaterUiState::Available(r) => (
                            format!("Termivex v{} Available", r.version),
                            if r.notes.is_empty() {
                                "A new release is ready to install.".into()
                            } else {
                                r.notes.clone()
                            },
                            Some(r.clone()),
                            None,
                            None,
                            false,
                        ),
                        UpdaterUiState::Downloading {
                            release,
                            progress_pct,
                            downloaded_bytes,
                            total_bytes,
                        } => {
                            let size_info = if *total_bytes > 0 {
                                format!(
                                    "{:.1} / {:.1} MB",
                                    *downloaded_bytes as f64 / 1_048_576.0,
                                    *total_bytes as f64 / 1_048_576.0
                                )
                            } else {
                                format!("{:.1} MB", *downloaded_bytes as f64 / 1_048_576.0)
                            };
                            (
                                format!("Downloading v{} ({progress_pct}%)...", release.version),
                                format!(
                                    "Downloaded {size_info}. SHA-256 checksum will be verified automatically before installing."
                                ),
                                None,
                                Some((*progress_pct, false)),
                                None,
                                false,
                            )
                        }
                        UpdaterUiState::Installing { release } => (
                            format!("Installing v{}...", release.version),
                            "Extracting verified binary and restarting Termivex...".into(),
                            None,
                            Some((100, true)),
                            None,
                            false,
                        ),
                        UpdaterUiState::Downloaded {
                            release,
                            file_path,
                            command_hint,
                        } => (
                            format!("v{} Downloaded & Verified", release.version),
                            format!("Saved & SHA-256 verified at:\n{file_path}"),
                            None,
                            None,
                            Some((file_path.clone(), command_hint.clone())),
                            false,
                        ),
                        UpdaterUiState::Error(e) => {
                            ("Update Error".into(), e.clone(), None, None, None, true)
                        }
                        UpdaterUiState::Idle => (
                            "Termivex is Up to Date".into(),
                            format!(
                                "You are running Termivex v{}, the latest available version.",
                                env!("CARGO_PKG_VERSION")
                            ),
                            None,
                            None,
                            None,
                            true,
                        ),
                    };

                let is_busy = matches!(
                    self.updater_state,
                    UpdaterUiState::Downloading { .. } | UpdaterUiState::Installing { .. }
                );
                let primary_label = if can_self_replace {
                    "Update & Restart"
                } else {
                    "Download & Verify"
                };

                div()
                    .w(px(500.))
                    .p_5()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::c(FG))
                            .child(title),
                    )
                    .child(
                        div()
                            .id("upd-notes-scroll")
                            .max_h(px(240.))
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_3()
                            .rounded_md()
                            .bg(theme::c(CHROME))
                            .text_xs()
                            .text_color(theme::c(SOFT))
                            .child(body),
                    )
                    .when_some(progress_opt, |d, (pct, installing)| {
                        let fill_w = if installing {
                            1.0_f32
                        } else {
                            (pct as f32 / 100.0).clamp(0.02, 1.0)
                        };
                        d.child(
                            div()
                                .w_full()
                                .h(px(6.))
                                .rounded_full()
                                .bg(theme::c(CHROME))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(fill_w))
                                        .rounded_full()
                                        .bg(theme::c(ACCENT)),
                                ),
                        )
                    })
                    .when(
                        release_opt.is_some() && !can_self_replace,
                        |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child("Installed in a system-managed path — Termivex will download & verify the package for you to install."),
                            )
                        },
                    )
                    .when_some(
                        downloaded_opt
                            .as_ref()
                            .and_then(|(_, hint)| hint.clone()),
                        |d, cmd| {
                            d.child(
                                div()
                                    .p_2p5()
                                    .rounded_md()
                                    .bg(theme::c(CANVAS))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .font_family(theme::mono_font())
                                    .text_xs()
                                    .text_color(theme::c(FG))
                                    .child(cmd),
                            )
                        },
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .when(!is_busy, |d| {
                                d.child(
                                    Button::new("upd-close")
                                        .ghost()
                                        .small()
                                        .label("Close")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.modal = None;
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(show_retry, |d| {
                                d.child(
                                    Button::new("upd-check-again")
                                        .secondary()
                                        .small()
                                        .label("Check Again")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.check_github_updates(cx);
                                        })),
                                )
                            })
                            .when_some(release_opt, |d, rel| {
                                let url = rel.html_url.clone();
                                d.child(
                                    Button::new("upd-open-gh")
                                        .secondary()
                                        .small()
                                        .label("Release Notes")
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.open_url(&url);
                                        })),
                                )
                                .when(rel.asset_url.is_some(), |d| {
                                    d.child(
                                        Button::new("upd-install")
                                            .primary()
                                            .small()
                                            .label(primary_label)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.install_release_update(rel.clone(), cx);
                                            })),
                                    )
                                })
                            })
                            .when_some(downloaded_opt, |d, (p, hint)| {
                                d.when_some(hint, |d, cmd| {
                                    d.child(
                                        Button::new("upd-copy-cmd")
                                            .secondary()
                                            .small()
                                            .label("Copy Command")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.write_to_clipboard(
                                                    gpui::ClipboardItem::new_string(cmd.clone()),
                                                );
                                                this.banner_info =
                                                    Some("Install command copied to clipboard.".into());
                                                cx.notify();
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("upd-open-folder")
                                        .primary()
                                        .small()
                                        .label("Open Download Folder")
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            if let Some(parent) = std::path::Path::new(&p).parent()
                                            {
                                                cx.open_url(&format!(
                                                    "file://{}",
                                                    parent.display()
                                                ));
                                            }
                                        })),
                                )
                            }),
                    )
                    .into_any_element()
            }

            ActiveModal::SshConfigList => div()
                .w(px(520.))
                .max_h(px(560.))
                .p_5()
                .rounded_xl()
                .bg(theme::c(SURFACE))
                .border_1()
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
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::c(FG))
                                .child("~/.ssh/config Hosts"),
                        )
                        .child(
                            Button::new("sshcfg-close")
                                .hd_outline()
                                .hd_compact()
                                .label("Close")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.modal = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .id("sshcfg-list-scroll")
                        .flex_1()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(self.ssh_config_hosts.iter().map(|entry| {
                            let alias = entry.alias.clone();
                            div()
                                .p_3()
                                .rounded_lg()
                                .bg(theme::c(CANVAS))
                                .border_1()
                                .border_color(theme::c(LINE))
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::c(FG))
                                                .child(entry.alias.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_family(theme::mono_font())
                                                .text_color(theme::c(INFO_SOFT))
                                                .child(format!(
                                                    "{}@{}:{}",
                                                    entry.user.as_deref().unwrap_or("root"),
                                                    entry.hostname,
                                                    entry.port
                                                )),
                                        ),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "sshcfg-go-{}",
                                        entry.alias
                                    )))
                                    .primary()
                                    .hd_compact()
                                    .label("Connect")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.modal = None;
                                        this.connect_ssh_config_tab(alias.clone(), window, cx);
                                    })),
                                )
                        })),
                )
                .into_any_element(),

            ActiveModal::AuthPrompt(ap) => {
                let req_id_cancel = ap.prompt.request_id.clone();
                let req_id_submit = ap.prompt.request_id.clone();
                let input_e = ap.input.clone();
                div()
                    .w(px(460.))
                    .p_5()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(ACCENT))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_3p5()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(FG))
                                    .child(ap.prompt.title.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child(format!("Host: {}", ap.prompt.host_label)),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::c(SOFT))
                            .child(ap.prompt.prompt.clone()),
                    )
                    .child(theme::clean_input(&ap.input))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("auth-prompt-cancel")
                                    .ghost()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.core.auth_prompts.resolve(&req_id_cancel, None);
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("auth-prompt-submit")
                                    .primary()
                                    .small()
                                    .label("Continue")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let answer = input_e.read(cx).value().to_string();
                                        this.core
                                            .auth_prompts
                                            .resolve(&req_id_submit, Some(answer));
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .into_any_element()
            }

            ActiveModal::ConfirmBroadcast(cb) => {
                let tab_id = cb.tab_id.clone();
                let target_ids = cb.target_pane_ids.clone();
                let target_count = target_ids.len();
                let prod_hosts = cb.production_hosts.clone();
                div()
                    .w(px(480.))
                    .p_5()
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(WARN))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .w(px(34.))
                                    .h(px(34.))
                                    .rounded_lg()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(theme::hsla(WARN).opacity(0.18))
                                    .child(theme::icon(IconName::TriangleAlert, 18.0, WARN_SOFT)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::c(FG))
                                            .child("Broadcast includes Production hosts"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .child(format!(
                                                "Every keystroke and paste will be sent to {target_count} panes simultaneously."
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .p_3()
                            .rounded_lg()
                            .bg(theme::c(CANVAS))
                            .border_1()
                            .border_color(theme::c(LINE))
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(DANGER_SOFT))
                                    .child("Production-tagged panes in target group:"),
                            )
                            .children(prod_hosts.into_iter().map(|host_label| {
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .px_1()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(theme::hsla(DANGER).opacity(0.20))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::c(DANGER_SOFT))
                                            .child("PROD"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_family(theme::mono_font())
                                            .text_color(theme::c(FG))
                                            .truncate()
                                            .child(host_label),
                                    )
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("confirm-bcast-cancel")
                                    .ghost()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_modal(cx);
                                    })),
                            )
                            .child(
                                Button::new("confirm-bcast-enable")
                                    .danger()
                                    .small()
                                    .icon(Icon::new(IconName::Radio))
                                    .label("Enable Broadcast")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.confirm_enable_broadcast(
                                            &tab_id,
                                            target_ids.clone(),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .into_any_element()
            }

            ActiveModal::SplitHostPicker(sp) => {
                let tab_id = sp.tab_id.clone();
                let axis = sp.axis;
                let query = sp.search.read(cx).value().trim().to_lowercase();
                let show_local = query.is_empty()
                    || "local shell terminal".contains(&query)
                    || "bash zsh powershell".contains(&query);

                let filtered_hosts: Vec<_> = self
                    .hosts
                    .iter()
                    .filter(|h| {
                        query.is_empty()
                            || h.label.to_lowercase().contains(&query)
                            || h.address.to_lowercase().contains(&query)
                            || h.username.to_lowercase().contains(&query)
                            || h.tags.iter().any(|t| t.to_lowercase().contains(&query))
                    })
                    .cloned()
                    .collect();

                let filtered_ssh_cfg: Vec<_> = self
                    .ssh_config_hosts
                    .iter()
                    .filter(|c| {
                        query.is_empty()
                            || c.alias.to_lowercase().contains(&query)
                            || c.hostname.to_lowercase().contains(&query)
                    })
                    .cloned()
                    .collect();

                let tab_id_local = tab_id.clone();

                div()
                    .w(px(520.))
                    .max_h(px(620.))
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px_5()
                            .py_4()
                            .border_b_1()
                            .border_color(theme::c(LINE))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::c(FG))
                                            .child("Split Pane with Session"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .child("Open a local shell or SSH host alongside the active pane."),
                                    ),
                            )
                            .child(
                                Button::new("split-picker-close")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::X))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_modal(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .px_5()
                            .pt_3p5()
                            .pb_3()
                            .border_b_1()
                            .border_color(theme::c(LINE))
                            .flex()
                            .flex_col()
                            .gap_2p5()
                            .child(
                                // Standard segmented control for split axis
                                div()
                                    .w_full()
                                    .p_1()
                                    .rounded_lg()
                                    .bg(theme::c(CHROME))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .flex()
                                    .flex_row()
                                    .gap_1()
                                    .child(
                                        div().flex_1().child(
                                            Button::new("split-axis-h")
                                                .with_variant(if axis == SplitAxis::Horizontal {
                                                    gpui_kit::component::button::ButtonVariant::Primary
                                                } else {
                                                    gpui_kit::component::button::ButtonVariant::Ghost
                                                })
                                                .small()
                                                .w_full()
                                                .icon(Icon::new(IconName::Columns2))
                                                .label("Split Right")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(ActiveModal::SplitHostPicker(
                                                        ref mut m,
                                                    )) = this.modal
                                                    {
                                                        m.axis = SplitAxis::Horizontal;
                                                    }
                                                    cx.notify();
                                                })),
                                        ),
                                    )
                                    .child(
                                        div().flex_1().child(
                                            Button::new("split-axis-v")
                                                .with_variant(if axis == SplitAxis::Vertical {
                                                    gpui_kit::component::button::ButtonVariant::Primary
                                                } else {
                                                    gpui_kit::component::button::ButtonVariant::Ghost
                                                })
                                                .small()
                                                .w_full()
                                                .icon(Icon::new(IconName::Rows2))
                                                .label("Split Down")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(ActiveModal::SplitHostPicker(
                                                        ref mut m,
                                                    )) = this.modal
                                                    {
                                                        m.axis = SplitAxis::Vertical;
                                                    }
                                                    cx.notify();
                                                })),
                                        ),
                                    ),
                            )
                            .child(theme::search_input(&sp.search)),
                    )
                    .child(
                        div()
                            .id("split-host-picker-list")
                            .flex_1()
                            .min_h_0()
                            .h(px(340.))
                            .overflow_y_scroll()
                            .on_scroll(|_, _, cx| {
                                cx.stop_propagation();
                            })
                            .p_3()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .when(show_local, |d| {
                                d.child(
                                    div()
                                        .id("split-pick-local")
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .px_3()
                                        .py_2()
                                        .rounded_lg()
                                        .bg(theme::c(CANVAS))
                                        .border_1()
                                        .border_color(theme::c(LINE))
                                        .cursor_pointer()
                                        .hover(|s| s.border_color(theme::c(ACCENT)))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.modal = None;
                                            this.split_pane_with_local(
                                                &tab_id_local,
                                                axis,
                                                None,
                                                None,
                                                None,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .gap_2p5()
                                                .child(theme::icon(
                                                    IconName::Terminal,
                                                    15.0,
                                                    ACCENT_SOFT,
                                                ))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .child(
                                                            div()
                                                                .text_sm()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(theme::c(FG))
                                                                .child("Local Shell"),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(theme::c(MUTED))
                                                                .child("Open a new local terminal pane"),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::c(ACCENT_SOFT))
                                                .child("Open"),
                                        ),
                                )
                            })
                            .children(filtered_hosts.into_iter().map(|h| {
                                let tid = tab_id.clone();
                                let hid = h.id.clone();
                                let label = h.label.clone();
                                let endpoint = format!("{}@{}:{}", h.username, h.address, h.port);
                                let endpoint_click = endpoint.clone();
                                let is_prod = has_production_tag(&h.tags);
                                div()
                                    .id(SharedString::from(format!("split-pick-host-{}", h.id)))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .px_3()
                                    .py_2()
                                    .rounded_lg()
                                    .bg(theme::c(CANVAS))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .cursor_pointer()
                                    .hover(|s| s.border_color(theme::c(ACCENT)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.modal = None;
                                        this.split_pane_with_ssh(
                                            &tid,
                                            axis,
                                            hid.clone(),
                                            label.clone(),
                                            endpoint_click.clone(),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_2p5()
                                            .child(theme::icon(
                                                IconName::Server,
                                                15.0,
                                                ACCENT_SOFT,
                                            ))
                                            .child(
                                                div()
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
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(theme::c(FG))
                                                                    .truncate()
                                                                    .child(h.label.clone()),
                                                            )
                                                            .when(is_prod, |d| {
                                                                d.child(
                                                                    div()
                                                                        .px_1()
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
                                                                        .child("PROD"),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_family(theme::mono_font())
                                                            .text_color(theme::c(MUTED))
                                                            .truncate()
                                                            .child(endpoint),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(ACCENT_SOFT))
                                            .flex_shrink_0()
                                            .child("Connect"),
                                    )
                            }))
                            .children(filtered_ssh_cfg.into_iter().map(|entry| {
                                let tid = tab_id.clone();
                                let alias = entry.alias.clone();
                                let host_id = format!("sshcfg:{alias}");
                                let endpoint = format!(
                                    "{}@{}:{}",
                                    entry.user.as_deref().unwrap_or("root"),
                                    entry.hostname,
                                    entry.port
                                );
                                div()
                                    .id(SharedString::from(format!(
                                        "split-pick-sshcfg-{}",
                                        entry.alias
                                    )))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .px_3()
                                    .py_2()
                                    .rounded_lg()
                                    .bg(theme::c(CANVAS))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .cursor_pointer()
                                    .hover(|s| s.border_color(theme::c(ACCENT)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.modal = None;
                                        this.split_pane_with_ssh(
                                            &tid,
                                            axis,
                                            host_id.clone(),
                                            alias.clone(),
                                            "~/.ssh/config".into(),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_2p5()
                                            .child(theme::icon(IconName::Cloud, 15.0, INFO_SOFT))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex()
                                                    .flex_col()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(theme::c(FG))
                                                            .truncate()
                                                            .child(entry.alias.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_family(theme::mono_font())
                                                            .text_color(theme::c(INFO_SOFT))
                                                            .truncate()
                                                            .child(endpoint),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .flex_shrink_0()
                                            .child("~/.ssh/config"),
                                    )
                            })),
                    )
                    .into_any_element()
            }

            ActiveModal::CloudSync(m) => self.render_cloud_sync_modal(m, cx).into_any_element(),

            ActiveModal::ImportHosts(m) => self.render_import_hosts_modal(m, cx).into_any_element(),

            ActiveModal::SftpHostPicker => {
                self.render_sftp_host_picker_modal(cx).into_any_element()
            }

            ActiveModal::CommandPalette(cp) => {
                self.render_command_palette_modal(cp, cx).into_any_element()
            }

            ActiveModal::SnippetRun(sr) => self.render_snippet_run_modal(sr, cx).into_any_element(),

            ActiveModal::AgentApproval(prompt) => {
                let req_id_once = prompt.request_id.clone();
                let req_id_sess = prompt.request_id.clone();
                let req_id_deny = prompt.request_id.clone();
                let req_id_stop = prompt.request_id.clone();
                let has_prod = prompt.targets.iter().any(|t| t.is_production);
                let has_risk = !prompt.risk_flags.is_empty();
                let border_col = if has_prod || has_risk { DANGER } else { WARN };
                let is_edit = prompt.tool == "propose_edit";

                div()
                    .w(px(640.))
                    .max_h(px(760.))
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_2()
                    .border_color(theme::c(border_col))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    // Header
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .px_6()
                            .py_4()
                            .bg(theme::hsla(border_col).opacity(0.12))
                            .border_b_1()
                            .border_color(theme::c(border_col))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2p5()
                                    .child(div().flex_shrink_0().child(theme::icon(
                                        IconName::ShieldAlert,
                                        20.0,
                                        if has_prod || has_risk {
                                            DANGER_SOFT
                                        } else {
                                            WARN_SOFT
                                        },
                                    )))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_base()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(FG))
                                                    .child(format!(
                                                        "Agent Approval Required · {}",
                                                        prompt.tool
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::c(MUTED))
                                                    .truncate()
                                                    .child(format!(
                                                        "Session: {} · Auto-denies in {}s if unanswered",
                                                        prompt.session_label, prompt.timeout_secs
                                                    )),
                                            ),
                                    ),
                            ),
                    )
                    // Scrollable Body
                    .child(
                        div()
                            .id("ag-approval-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .px_6()
                            .py_4()
                            .flex()
                            .flex_col()
                            .gap_3p5()
                            // Target Host(s)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .child(field_label("Target Host(s)"))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .flex_wrap()
                                            .gap_2()
                                            .children(prompt.targets.iter().map(|t| {
                                                div()
                                                    .px_2p5()
                                                    .py_1p5()
                                                    .rounded_lg()
                                                    .bg(theme::c(CHROME))
                                                    .border_1()
                                                    .border_color(theme::c(if t.is_production {
                                                        DANGER
                                                    } else {
                                                        LINE
                                                    }))
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(theme::c(FG))
                                                            .child(t.host_label.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_family(theme::mono_font())
                                                            .text_color(theme::c(MUTED))
                                                            .child(t.address.clone()),
                                                    )
                                                    .when(t.is_production, |d| {
                                                        d.child(
                                                            div()
                                                                .px_1p5()
                                                                .py_0p5()
                                                                .rounded_sm()
                                                                .bg(theme::hsla(DANGER)
                                                                    .opacity(0.24))
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(theme::c(DANGER_SOFT))
                                                                .child("PRODUCTION"),
                                                        )
                                                    })
                                            })),
                                    ),
                            )
                            // Risk Guard flags
                            .when(has_risk, |d| {
                                d.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .p_3()
                                        .rounded_lg()
                                        .bg(theme::hsla(DANGER).opacity(0.16))
                                        .border_1()
                                        .border_color(theme::c(DANGER))
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .gap_1p5()
                                                .child(theme::icon(
                                                    IconName::TriangleAlert,
                                                    14.0,
                                                    DANGER_SOFT,
                                                ))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme::c(DANGER_SOFT))
                                                        .child("Risk Guard Warning"),
                                                ),
                                        )
                                        .children(prompt.risk_flags.iter().map(|rf| {
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_xs()
                                                .text_color(theme::c(DANGER_SOFT))
                                                .child(format!("• [{}] {}", rf.code, rf.description))
                                        })),
                                )
                            })
                            // Stated reason
                            .when_some(prompt.reason.clone(), |d, reason| {
                                d.child(field_group(
                                    "Agent's Stated Reason",
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .px_3()
                                        .py_2()
                                        .rounded_lg()
                                        .bg(theme::c(CHROME))
                                        .border_1()
                                        .border_color(theme::c(LINE))
                                        .text_xs()
                                        .text_color(theme::c(SOFT))
                                        .child(reason),
                                ))
                            })
                            // Exact command or file path
                            .child(field_group(
                                if is_edit {
                                    "Remote File Path (backup created before write)"
                                } else {
                                    "Exact Command"
                                },
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .p_3()
                                    .rounded_lg()
                                    .bg(theme::c(CANVAS))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .font_family(theme::mono_font())
                                    .text_xs()
                                    .text_color(theme::c(FG))
                                    .child(prompt.command_or_path.clone()),
                            ))
                            // Unified diff preview for propose_edit
                            .when_some(prompt.diff_preview.clone(), |d, diff| {
                                let lines: Vec<String> = diff.lines().map(str::to_string).collect();
                                d.child(field_group(
                                    "Proposed Diff Preview",
                                    div()
                                        .id("ag-approval-diff")
                                        .w_full()
                                        .min_w_0()
                                        .max_h(px(220.))
                                        .overflow_y_scroll()
                                        .on_scroll(|_, _, cx| cx.stop_propagation())
                                        .p_2p5()
                                        .rounded_lg()
                                        .bg(theme::c(CANVAS))
                                        .border_1()
                                        .border_color(theme::c(LINE))
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .font_family(theme::mono_font())
                                        .text_xs()
                                        .children(lines.into_iter().map(|line| {
                                            let col = if line.starts_with('+')
                                                && !line.starts_with("+++")
                                            {
                                                OK_SOFT
                                            } else if line.starts_with('-')
                                                && !line.starts_with("---")
                                            {
                                                DANGER_SOFT
                                            } else {
                                                MUTED
                                            };
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_color(theme::c(col))
                                                .child(line)
                                        })),
                                ))
                            }),
                    )
                    // Footer with exact 4 spec actions
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_6()
                            .py_3p5()
                            .border_t_1()
                            .border_color(theme::c(LINE))
                            .bg(theme::c(CHROME))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new("ag-app-stop")
                                            .danger()
                                            .hd()
                                            .icon(Icon::new(IconName::OctagonX))
                                            .label("Deny + Stop Agent")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.resolve_agent_approval(
                                                    &req_id_stop,
                                                    AgentApprovalDecision::DenyAndStopAgent,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("ag-app-deny")
                                            .hd_outline()
                                            .hd()
                                            .label("Deny")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.resolve_agent_approval(
                                                    &req_id_deny,
                                                    AgentApprovalDecision::Deny,
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .when(!is_edit, |d| {
                                        d.child(
                                            Button::new("ag-app-session")
                                                .hd_surface()
                                                .hd()
                                                .label("Allow Exact for Session")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.resolve_agent_approval(
                                                        &req_id_sess,
                                                        AgentApprovalDecision::AllowExactForSession,
                                                        cx,
                                                    );
                                                })),
                                        )
                                    })
                                    .child(
                                        Button::new("ag-app-once")
                                            .primary()
                                            .hd()
                                            .icon(Icon::new(IconName::Check))
                                            .label("Allow Once")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.resolve_agent_approval(
                                                    &req_id_once,
                                                    AgentApprovalDecision::AllowOnce,
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element()
            }

            ActiveModal::AgentInstallGuide(g) => {
                let harness_opt = self
                    .agent_hub_report
                    .harnesses
                    .iter()
                    .find(|h| h.spec.id == g.harness_id)
                    .cloned();
                let h = harness_opt?;
                let mode = g.mode;
                let selected_id = g.selected_method_id.clone();
                let current_method = h
                    .supported_methods
                    .iter()
                    .find(|m| m.id == selected_id)
                    .or_else(|| h.supported_methods.first())
                    .or_else(|| h.spec.install_methods.first())
                    .cloned();
                let active_cmd = current_method.as_ref().and_then(|m| match mode {
                    InstallGuideMode::Install => Some(m.command.clone()),
                    InstallGuideMode::Update => {
                        m.update_command.clone().or_else(|| Some(m.command.clone()))
                    }
                    InstallGuideMode::Uninstall => m.uninstall_command.clone(),
                });
                let is_installed = matches!(
                    h.status,
                    termivex_core::agent::HarnessInstallStatus::Installed
                        | termivex_core::agent::HarnessInstallStatus::Conflict
                );
                let title_prefix = match mode {
                    InstallGuideMode::Install => "Install Guide",
                    InstallGuideMode::Update => "Update Guide",
                    InstallGuideMode::Uninstall => "Uninstall Guide",
                };

                div()
                    .w(px(680.))
                    .max_h(px(780.))
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    // Header
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .px_6()
                            .py_4()
                            .border_b_1()
                            .border_color(theme::c(LINE))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .child(theme::harness_logo_badge(&h.spec.id, 34.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_base()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(FG))
                                                    .child(format!(
                                                        "{title_prefix} · {}",
                                                        h.spec.name
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::c(MUTED))
                                                    .truncate()
                                                    .child(format!(
                                                        "OS: {} · Verified {} · Source: {}",
                                                        self.agent_hub_report.os,
                                                        h.spec.verified_at,
                                                        h.spec.docs
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                Button::new("ag-guide-x")
                                    .ghost()
                                    .hd_icon()
                                    .icon(Icon::new(IconName::X))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    // Scrollable Body
                    .child(
                        div()
                            .id("ag-guide-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .px_6()
                            .py_4()
                            .flex()
                            .flex_col()
                            .gap_4()
                            // Mode switcher (Install / Update / Uninstall)
                            .when(is_installed, |d| {
                                d.child(
                                    div()
                                        .p_1()
                                        .rounded_lg()
                                        .bg(theme::c(CHROME))
                                        .border_1()
                                        .border_color(theme::c(LINE))
                                        .flex()
                                        .flex_row()
                                        .gap_1()
                                        .children(
                                            [
                                                (InstallGuideMode::Install, "Install"),
                                                (InstallGuideMode::Update, "Update"),
                                                (InstallGuideMode::Uninstall, "Uninstall"),
                                            ]
                                            .into_iter()
                                            .map(|(m_val, lbl)| {
                                                let active = mode == m_val;
                                                div().flex_1().child(
                                                    Button::new(SharedString::from(format!(
                                                        "guide-mode-{lbl}"
                                                    )))
                                                    .with_variant(if active {
                                                        ButtonVariant::Primary
                                                    } else {
                                                        ButtonVariant::Ghost
                                                    })
                                                    .hd_compact()
                                                    .w_full()
                                                    .label(lbl)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Some(
                                                            ActiveModal::AgentInstallGuide(
                                                                ref mut gm,
                                                            ),
                                                        ) = this.modal
                                                        {
                                                            gm.mode = m_val;
                                                            gm.script_preview = None;
                                                            gm.script_error = None;
                                                        }
                                                        cx.notify();
                                                    })),
                                                )
                                            }),
                                        ),
                                )
                            })
                            // Step 1: Prerequisites checklist
                            .when(!h.prerequisites.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1p5()
                                        .child(field_label("1. Prerequisites"))
                                        .children(h.prerequisites.iter().map(|pr| {
                                            let col = if pr.satisfied {
                                                OK_SOFT
                                            } else if pr.optional {
                                                MUTED
                                            } else {
                                                WARN_SOFT
                                            };
                                            let detail = match &pr.found_version {
                                                Some(v) => format!("found v{v}"),
                                                None if pr.satisfied => "installed".into(),
                                                None => format!("missing · {}", pr.install_url),
                                            };
                                            div()
                                                .px_3()
                                                .py_2()
                                                .rounded_lg()
                                                .bg(theme::c(CHROME))
                                                .border_1()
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
                                                        .child(theme::icon(
                                                            if pr.satisfied {
                                                                IconName::Check
                                                            } else {
                                                                IconName::TriangleAlert
                                                            },
                                                            13.0,
                                                            col,
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(theme::c(FG))
                                                                .child(pr.label.clone()),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_family(theme::mono_font())
                                                        .text_color(theme::c(col))
                                                        .child(detail),
                                                )
                                        })),
                                )
                            })
                            // Step 2: Method picker (OS-filtered)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .child(field_label("2. Method for Your Machine"))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .flex_wrap()
                                            .gap_1p5()
                                            .children(h.supported_methods.iter().map(|m| {
                                                let active = current_method
                                                    .as_ref()
                                                    .is_some_and(|cm| cm.id == m.id);
                                                let mid = m.id.clone();
                                                Button::new(SharedString::from(format!(
                                                    "guide-meth-{}",
                                                    m.id
                                                )))
                                                .with_variant(if active {
                                                    ButtonVariant::Primary
                                                } else {
                                                    ButtonVariant::Secondary
                                                })
                                                .when(!active, |b| {
                                                    b.border_1()
                                                        .border_color(theme::c(theme::LINE_STRONG))
                                                })
                                                .hd_compact()
                                                .label(m.label.clone())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if let Some(ActiveModal::AgentInstallGuide(
                                                        ref mut gm,
                                                    )) = this.modal
                                                    {
                                                        gm.selected_method_id = mid.clone();
                                                        gm.script_preview = None;
                                                        gm.script_error = None;
                                                    }
                                                    cx.notify();
                                                }))
                                            })),
                                    )
                                    .when(!h.missing_dep_methods.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_xs()
                                                .text_color(theme::c(MUTED))
                                                .child(format!(
                                                    "Other methods unavailable (missing tools): {}",
                                                    h.missing_dep_methods
                                                        .iter()
                                                        .map(|(m, miss)| format!(
                                                            "{} (install {} first)",
                                                            m.label,
                                                            miss.join(", ")
                                                        ))
                                                        .collect::<Vec<_>>()
                                                        .join(" · ")
                                                )),
                                        )
                                    }),
                            )
                            // Step 3: Exact command + View Script + Safety notes
                            .when_some(current_method.clone(), |d, m| {
                                let cmd_str = active_cmd.clone().unwrap_or_else(|| {
                                    "No uninstall command listed for this method.".into()
                                });
                                let has_cmd = active_cmd.is_some();
                                let cmd_copy = cmd_str.clone();
                                let cmd_term = cmd_str.clone();
                                let term_title = format!("{title_prefix}: {}", h.spec.name);
                                let req_admin = m.requires_admin;
                                let script_url = m.script_url.clone();

                                d.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .child(field_label(
                                            "3. Exact Command (Review before pressing Enter)",
                                        ))
                                        .when(req_admin, |d| {
                                            d.child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .px_3()
                                                    .py_2()
                                                    .rounded_lg()
                                                    .bg(theme::hsla(WARN).opacity(0.16))
                                                    .border_1()
                                                    .border_color(theme::c(WARN))
                                                    .whitespace_normal()
                                                    .text_xs()
                                                    .text_color(theme::c(WARN_SOFT))
                                                    .child("Requires administrator rights. Termivex never adds `sudo` automatically."),
                                            )
                                        })
                                        .when(m.pipes_remote_script && mode != InstallGuideMode::Uninstall, |d| {
                                            d.child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .px_3()
                                                    .py_2()
                                                    .rounded_lg()
                                                    .bg(theme::hsla(WARN).opacity(0.14))
                                                    .border_1()
                                                    .border_color(theme::c(WARN))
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
                                                            .text_color(theme::c(WARN_SOFT))
                                                            .child("This method pipes a remote installer script into your shell. Inspect the script first or pick a package manager method above."),
                                                    )
                                                    .when_some(script_url.clone(), |d, u| {
                                                        d.child(
                                                            Button::new("guide-view-script")
                                                                .hd_surface()
                                                                .hd_compact()
                                                                .label(if g.script_loading {
                                                                    "Fetching…"
                                                                } else {
                                                                    "View Script"
                                                                })
                                                                .disabled(g.script_loading)
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.fetch_guide_script_preview(
                                                                            u.clone(),
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                    }),
                                            )
                                        })
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .p_3()
                                                .rounded_lg()
                                                .bg(theme::c(CANVAS))
                                                .border_1()
                                                .border_color(theme::c(LINE))
                                                .font_family(theme::mono_font())
                                                .text_xs()
                                                .text_color(theme::c(FG))
                                                .child(cmd_str),
                                        )
                                        .when_some(g.script_error.clone(), |d, err| {
                                            d.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::c(DANGER_SOFT))
                                                    .child(err),
                                            )
                                        })
                                        .when_some(g.script_preview.clone(), |d, body| {
                                            d.child(
                                                div()
                                                    .id("guide-script-preview")
                                                    .w_full()
                                                    .min_w_0()
                                                    .max_h(px(180.))
                                                    .overflow_y_scroll()
                                                    .on_scroll(|_, _, cx| cx.stop_propagation())
                                                    .p_2p5()
                                                    .rounded_lg()
                                                    .bg(theme::c(CHROME))
                                                    .border_1()
                                                    .border_color(theme::c(LINE))
                                                    .whitespace_normal()
                                                    .font_family(theme::mono_font())
                                                    .text_xs()
                                                    .text_color(theme::c(SOFT))
                                                    .child(body),
                                            )
                                        })
                                        .when_some(m.post_install.clone(), |d, note| {
                                            d.child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .text_xs()
                                                    .text_color(theme::c(MUTED))
                                                    .child(note),
                                            )
                                        })
                                        .when(has_cmd, |d| {
                                            d.child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        Button::new("guide-copy-cmd")
                                                            .hd_surface()
                                                            .hd()
                                                            .icon(Icon::new(IconName::Copy))
                                                            .label("Copy Command")
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    let txt = cmd_copy.clone();
                                                                    std::thread::spawn(move || {
                                                                        let _ =
                                                                            write_clipboard_text(
                                                                                txt,
                                                                            );
                                                                    });
                                                                    this.banner_info = Some(
                                                                        "Command copied to clipboard."
                                                                            .into(),
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new("guide-open-term")
                                                            .primary()
                                                            .hd()
                                                            .icon(Icon::new(IconName::Terminal))
                                                            .label("Open in Terminal (No Auto-Enter)")
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.modal = None;
                                                                    this.open_guided_install_terminal(
                                                                        term_title.clone(),
                                                                        cmd_term.clone(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    ),
                                            )
                                        }),
                                )
                            })
                            // Step 4: Login & Troubleshooting
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .child(field_label("4. Next Step: Login"))
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .px_3()
                                            .py_2p5()
                                            .rounded_lg()
                                            .bg(theme::c(CHROME))
                                            .border_1()
                                            .border_color(theme::c(LINE))
                                            .text_xs()
                                            .text_color(theme::c(SOFT))
                                            .child(h.spec.login_steps.clone()),
                                    ),
                            )
                            .when(!h.spec.troubleshooting.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1p5()
                                        .child(field_label("Troubleshooting"))
                                        .children(h.spec.troubleshooting.iter().map(|ts| {
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .px_3()
                                                .py_2()
                                                .rounded_lg()
                                                .bg(theme::c(CHROME))
                                                .border_1()
                                                .border_color(theme::c(LINE))
                                                .flex()
                                                .flex_col()
                                                .gap_0p5()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme::c(WARN_SOFT))
                                                        .child(ts.symptom.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .whitespace_normal()
                                                        .text_xs()
                                                        .text_color(theme::c(MUTED))
                                                        .child(ts.fix.clone()),
                                                )
                                        })),
                                )
                            }),
                    )
                    // Footer
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .px_6()
                            .py_3p5()
                            .border_t_1()
                            .border_color(theme::c(LINE))
                            .bg(theme::c(CHROME))
                            .child(
                                Button::new("ag-guide-close")
                                    .hd_outline()
                                    .hd()
                                    .label("Close")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .into_any_element()
            }

            ActiveModal::CustomAgentForm(ca) => {
                let name_e = ca.name.clone();
                let bin_e = ca.binary_path.clone();
                let ctx_e = ca.context_file.clone();
                let adapter = ca.adapter.clone();
                div()
                    .w(px(500.))
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px_6()
                            .py_4()
                            .border_b_1()
                            .border_color(theme::c(LINE))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(FG))
                                    .child("Register Custom CLI Agent"),
                            )
                            .child(
                                Button::new("ca-x")
                                    .ghost()
                                    .hd_icon()
                                    .icon(Icon::new(IconName::X))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .px_6()
                            .py_5()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .child(field_group("Agent Name", theme::clean_input(&ca.name)))
                            .child(field_group(
                                "Binary Path or Command",
                                theme::clean_input(&ca.binary_path),
                            ))
                            .child(field_group(
                                "Broker Adapter",
                                div()
                                    .p_1()
                                    .rounded_lg()
                                    .bg(theme::c(CHROME))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .flex()
                                    .flex_row()
                                    .gap_1()
                                    .child(
                                        div().flex_1().child(
                                            Button::new("ca-ad-cli")
                                                .with_variant(if adapter == "cli" {
                                                    ButtonVariant::Primary
                                                } else {
                                                    ButtonVariant::Ghost
                                                })
                                                .hd_compact()
                                                .w_full()
                                                .label("CLI (tvx)")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(ActiveModal::CustomAgentForm(
                                                        ref mut m,
                                                    )) = this.modal
                                                    {
                                                        m.adapter = "cli".into();
                                                    }
                                                    cx.notify();
                                                })),
                                        ),
                                    )
                                    .child(
                                        div().flex_1().child(
                                            Button::new("ca-ad-mcp")
                                                .with_variant(if adapter == "mcp" {
                                                    ButtonVariant::Primary
                                                } else {
                                                    ButtonVariant::Ghost
                                                })
                                                .hd_compact()
                                                .w_full()
                                                .label("MCP (tvx mcp)")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(ActiveModal::CustomAgentForm(
                                                        ref mut m,
                                                    )) = this.modal
                                                    {
                                                        m.adapter = "mcp".into();
                                                    }
                                                    cx.notify();
                                                })),
                                        ),
                                    ),
                            ))
                            .child(field_group(
                                "Context File Name",
                                theme::clean_input(&ca.context_file),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .px_6()
                            .py_3p5()
                            .border_t_1()
                            .border_color(theme::c(LINE))
                            .bg(theme::c(CHROME))
                            .child(
                                Button::new("ca-cancel")
                                    .hd_outline()
                                    .hd()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ca-save")
                                    .primary()
                                    .hd()
                                    .label("Save Custom Agent")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let ad = match &this.modal {
                                            Some(ActiveModal::CustomAgentForm(m)) => {
                                                m.adapter.clone()
                                            }
                                            _ => "cli".into(),
                                        };
                                        let res =
                                            this.core.db.save_custom_agent(CustomAgentInput {
                                                name: name_e.read(cx).value().to_string(),
                                                binary_path: bin_e.read(cx).value().to_string(),
                                                adapter: ad,
                                                context_file: ctx_e.read(cx).value().to_string(),
                                            });
                                        match res {
                                            Ok(_) => {
                                                this.modal = None;
                                                this.refresh_agent_broker_state(cx);
                                            }
                                            Err(e) => {
                                                this.banner_error = Some(e.to_string());
                                                cx.notify();
                                            }
                                        }
                                    })),
                            ),
                    )
                    .into_any_element()
            }

            ActiveModal::ConfirmRecording(cr) => {
                let tid = cr.tab_id.clone();
                let pid = cr.pane_id.clone();
                let path_input = cr.output_path.clone();
                div()
                    .w(px(520.))
                    .rounded_xl()
                    .bg(theme::c(SURFACE))
                    .border_1()
                    .border_color(theme::c(WARN))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px_6()
                            .py_4()
                            .border_b_1()
                            .border_color(theme::c(LINE))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2p5()
                                    .child(div().flex_shrink_0().child(theme::icon(
                                        IconName::Video,
                                        18.0,
                                        DANGER_SOFT,
                                    )))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_base()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(FG))
                                                    .child("Record Terminal Session (.cast)"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::c(MUTED))
                                                    .truncate()
                                                    .child(format!("Pane: {}", cr.pane_title)),
                                            ),
                                    ),
                            )
                            .child(
                                Button::new("rec-x-close")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::X))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .px_6()
                            .py_5()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .p_3()
                                    .rounded_lg()
                                    .bg(theme::hsla(WARN).opacity(0.14))
                                    .border_1()
                                    .border_color(theme::c(WARN))
                                    .flex()
                                    .flex_row()
                                    .items_start()
                                    .gap_2p5()
                                    .child(div().flex_shrink_0().mt_0p5().child(theme::icon(
                                        IconName::TriangleAlert,
                                        16.0,
                                        WARN_SOFT,
                                    )))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_xs()
                                            .text_color(theme::c(WARN_SOFT))
                                            .child("Security Notice: Session recording captures all output printed to this terminal — including any echoed passwords, API tokens, or secrets. Output is saved in standard asciinema v2 (.cast) format with owner-only permissions (0600)."),
                                    ),
                            )
                            .child(field_group(
                                "Output .cast File Path (automatically listed in Recordings sidebar)",
                                theme::clean_input(&cr.output_path),
                            ))
                            .when(self.asciinema_version.is_none(), |d| {
                                d.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .px_3()
                                        .py_2()
                                        .rounded_lg()
                                        .bg(theme::c(CHROME))
                                        .border_1()
                                        .border_color(theme::c(LINE))
                                        .flex()
                                        .flex_row()
                                        .items_start()
                                        .gap_2()
                                        .child(div().flex_shrink_0().mt_0p5().child(theme::icon(
                                            IconName::Info,
                                            14.0,
                                            INFO_SOFT,
                                        )))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_xs()
                                                .text_color(theme::c(MUTED))
                                                .child("`asciinema` CLI is not installed on PATH — you can still replay saved recordings directly inside Termivex from the Recordings sidebar tab."),
                                        ),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .px_6()
                            .py_3p5()
                            .border_t_1()
                            .border_color(theme::c(LINE))
                            .bg(theme::c(CHROME))
                            .child(
                                Button::new("rec-cancel")
                                    .ghost()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("rec-confirm")
                                    .danger()
                                    .small()
                                    .icon(Icon::new(IconName::Video))
                                    .label("Start Recording")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let raw = path_input.read(cx).value().trim().to_string();
                                        let path = std::path::PathBuf::from(raw);
                                        this.confirm_start_recording(&tid, &pid, path, cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }
        };

        Some(
            div()
                .id("modal-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(Hsla::from(Rgba {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.74,
                }))
                .on_scroll(|_, _, cx| {
                    cx.stop_propagation();
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.close_modal(cx);
                    }),
                )
                .child(
                    div()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_scroll(|_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(card),
                )
                .into_any_element(),
        )
    }
}
