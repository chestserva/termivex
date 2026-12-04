use crate::TermivexApp;
use crate::app_models::{ActiveModal, KeyExportFormModal, KeyGenFormModal, KeyImportFormModal};
use crate::theme::{
    self, ACCENT, ACCENT_SOFT, CANVAS, CHROME, FG, HdButtonExt as _, INFO_SOFT, LINE, MUTED, OK,
    OK_SOFT, SOFT, SURFACE,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use termivex_core::clipboard_manager::write_clipboard_text;

impl TermivexApp {
    pub fn open_key_gen_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = Some(ActiveModal::KeyGen(KeyGenFormModal {
            label: cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Prod Ed25519")),
            algorithm: "ed25519".into(),
            comment: cx.new(|cx| InputState::new(window, cx).default_value("termivex@vault")),
        }));
        cx.notify();
    }

    pub fn open_key_import_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = Some(ActiveModal::KeyImport(KeyImportFormModal {
            label: cx.new(|cx| InputState::new(window, cx).placeholder("Key label")),
            pem: cx.new(|cx| {
                TextareaState::new(window, cx).placeholder("-----BEGIN OPENSSH PRIVATE KEY-----")
            }),
            passphrase: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Optional passphrase")
                    .masked(true)
            }),
        }));
        cx.notify();
    }

    pub fn open_key_export_modal(
        &mut self,
        target: Option<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.modal = Some(ActiveModal::KeyExport(KeyExportFormModal {
            target,
            passphrase: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Optional passphrase for exported key")
                    .masked(true)
            }),
            confirm_passphrase: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Confirm passphrase")
                    .masked(true)
            }),
        }));
        cx.notify();
    }

    pub fn render_keychain_view(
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
                        IconName::KeyRound,
                        "SSH Keychain & Trusted Hosts",
                        "Keys encrypted with per-install ChaCha20-Poly1305 vault key in OS Keyring.",
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap_2()
                            .when(!self.ssh_keys.is_empty(), |d| {
                                d.child(
                                    Button::new("backup-all-keys")
                                        .ghost()
                                        .small()
                                        .icon(Icon::new(IconName::Upload))
                                        .label("Backup All")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_key_export_modal(None, window, cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("import-key-btn")
                                    .secondary()
                                    .small()
                                    .icon(Icon::new(IconName::Download))
                                    .label("Import PEM")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_key_import_modal(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("gen-key-btn")
                                    .primary()
                                    .small()
                                    .icon(Icon::new(IconName::Plus))
                                    .label("Generate Key")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_key_gen_modal(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("keychain-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_6()
                    // System SSH Agent Section (ssh-agent, 1Password, Bitwarden, Pageant, FIDO2)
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
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .w(px(8.))
                                                    .h(px(8.))
                                                    .rounded_full()
                                                    .bg(theme::c(if self.agent_status.available {
                                                        OK
                                                    } else {
                                                        MUTED
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(FG))
                                                    .child(format!(
                                                        "System SSH Agent ({})",
                                                        self.agent_status.identities.len()
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::c(
                                                        if self.agent_status.available {
                                                            OK_SOFT
                                                        } else {
                                                            MUTED
                                                        },
                                                    ))
                                                    .child(self.agent_status.source_label.clone()),
                                            ),
                                    )
                                    .child(
                                        Button::new("refresh-ssh-agent")
                                            .hd_outline()
                                            .hd_compact()
                                            .icon(Icon::new(IconName::RefreshCw))
                                            .label("Refresh")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.refresh_agent_status(cx);
                                            })),
                                    ),
                            )
                            .child(if !self.agent_status.available {
                                div()
                                    .px_4()
                                    .py_3()
                                    .rounded_xl()
                                    .bg(theme::c(SURFACE))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child("No local SSH agent detected. Start `ssh-agent`, 1Password SSH Agent, Bitwarden SSH Agent, Windows OpenSSH Agent, or Pageant to authenticate without importing private keys (supports FIDO2 `sk-ssh-ed25519` hardware keys).")
                                    .into_any_element()
                            } else if self.agent_status.identities.is_empty() {
                                div()
                                    .px_4()
                                    .py_3()
                                    .rounded_xl()
                                    .bg(theme::c(SURFACE))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child("SSH agent connected, but no identities are currently loaded. Run `ssh-add` (or `ssh-add -K` for FIDO2 hardware keys) or unlock your password manager.")
                                    .into_any_element()
                            } else {
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .children(self.agent_status.identities.iter().map(|id| {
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
                                                                    .text_xs()
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(theme::c(FG))
                                                                    .truncate()
                                                                    .child(if id.comment.is_empty()
                                                                    {
                                                                        "(no comment)".into()
                                                                    } else {
                                                                        id.comment.clone()
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .px_1p5()
                                                                    .py_0p5()
                                                                    .rounded_sm()
                                                                    .bg(theme::c(CHROME))
                                                                    .font_family(theme::mono_font())
                                                                    .text_xs()
                                                                    .text_color(theme::c(INFO_SOFT))
                                                                    .child(id.algorithm.clone()),
                                                            )
                                                            .when(id.is_hardware_key, |d| {
                                                                d.child(
                                                                    div()
                                                                        .px_1p5()
                                                                        .py_0p5()
                                                                        .rounded_sm()
                                                                        .bg(theme::hsla(ACCENT)
                                                                            .opacity(0.20))
                                                                        .text_xs()
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(theme::c(
                                                                            ACCENT_SOFT,
                                                                        ))
                                                                        .child("FIDO2 / HW"),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_family(theme::mono_font())
                                                            .text_color(theme::c(SOFT))
                                                            .truncate()
                                                            .child(id.fingerprint.clone()),
                                                    ),
                                            )
                                    }))
                                    .into_any_element()
                            }),
                    )
                    // SSH Keys Section
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(MUTED))
                                    .child(format!("SSH KEYS ({})", self.ssh_keys.len())),
                            )
                            .when(self.ssh_keys.is_empty(), |d| {
                                d.child(
                                    div()
                                        .p_5()
                                        .rounded_xl()
                                        .bg(theme::c(SURFACE))
                                        .border_1()
                                        .border_color(theme::c(LINE))
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .gap_3()
                                                .child(theme::icon(
                                                    IconName::KeyRound,
                                                    18.0,
                                                    theme::ACCENT_SOFT,
                                                ))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap_0p5()
                                                        .child(
                                                            div()
                                                                .text_sm()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(theme::c(FG))
                                                                .child("No SSH keys stored yet"),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(theme::c(MUTED))
                                                                .child("Generate an Ed25519 / ECDSA / RSA key pair or import an existing PEM file."),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            Button::new("empty-gen-key")
                                                .primary()
                                                .hd_compact()
                                                .icon(Icon::new(IconName::Plus))
                                                .label("Generate Key")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.open_key_gen_modal(window, cx);
                                                })),
                                        ),
                                )
                            })
                            .children(self.ssh_keys.iter().map(|k| {
                                let pub_copy = k.public_key.clone();
                                let exp_id = k.id.clone();
                                let exp_label = k.label.clone();
                                let del_id = k.id.clone();

                                div()
                                    .p_4()
                                    .rounded_xl()
                                    .bg(theme::c(SURFACE))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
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
                                                            .child(k.label.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded_sm()
                                                            .bg(theme::c(CHROME))
                                                            .text_xs()
                                                            .text_color(theme::c(INFO_SOFT))
                                                            .child(k.algorithm.clone()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .gap_1p5()
                                                    .child(
                                                        Button::new(SharedString::from(format!("copy-pub-{}", k.id)))
                                                            .hd_surface()
                                                            .hd_compact()
                                                            .icon(Icon::new(IconName::Copy))
                                                            .label("Copy Public Key")
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let text = pub_copy.clone();
                                                                std::thread::spawn(move || {
                                                                    let _ = write_clipboard_text(text);
                                                                });
                                                                this.banner_info = Some("Public key copied to clipboard.".into());
                                                                cx.notify();
                                                            })),
                                                    )
                                                    .child(
                                                        Button::new(SharedString::from(format!("exp-key-{}", k.id)))
                                                            .hd_outline()
                                                            .hd_compact()
                                                            .label("Export")
                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                this.open_key_export_modal(
                                                                    Some((exp_id.clone(), exp_label.clone())),
                                                                    window,
                                                                    cx,
                                                                );
                                                            })),
                                                    )
                                                    .child(
                                                        Button::new(SharedString::from(format!("del-key-{}", k.id)))
                                                            .hd_outline()
                                                            .hd_compact()
                                                            .label("Delete")
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                if let Err(e) = this.core.db.delete_ssh_key(&del_id) {
                                                                    this.banner_error = Some(e.to_string());
                                                                } else {
                                                                    this.refresh_vault(cx);
                                                                }
                                                            })),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_family(theme::mono_font())
                                            .text_color(theme::c(MUTED))
                                            .child(format!("Fingerprint: {}", k.fingerprint)),
                                    )
                            })),
                    )
                    // Known Hosts (TOFU) section
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(MUTED))
                                    .child(format!("TRUSTED SSH HOST KEYS / KNOWN HOSTS ({})", self.known_hosts.len())),
                            )
                            .when(self.known_hosts.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::c(MUTED))
                                        .child("No trusted server fingerprints recorded yet. Termivex verifies every server key on first connect (TOFU)."),
                                )
                            })
                            .children(self.known_hosts.iter().map(|kh| {
                                let host = kh.host.clone();
                                let port = kh.port;
                                let alg = kh.algorithm.clone();
                                div()
                                    .p_3()
                                    .rounded_lg()
                                    .bg(theme::c(SURFACE))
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
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(OK))
                                                    .child(format!("{}:{} ({})", kh.host, kh.port, kh.algorithm)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_family(theme::mono_font())
                                                    .text_color(theme::c(SOFT))
                                                    .child(kh.fingerprint.clone()),
                                            ),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!("rm-kh-{}-{}-{}", kh.host, kh.port, kh.algorithm)))
                                            .hd_outline()
                                            .hd_compact()
                                            .label("Revoke")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let _ = this.core.db.delete_known_host(&host, port, &alg);
                                                this.refresh_vault(cx);
                                            })),
                                    )
                            })),
                    ),
            )
    }
}
