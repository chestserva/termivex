use crate::TermivexApp;
use crate::app_models::{ActiveModal, GroupFormModal, HostFormModal, NavSection};
use crate::theme::{
    self, ACCENT, ACCENT_SOFT, CHROME, FAINT, FG, HdButtonExt as _, INFO_SOFT, LINE, LINE_STRONG,
    MUTED, RAISED, SURFACE,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use termivex_core::db::HostSummary;

impl TermivexApp {
    pub fn open_host_form(
        &mut self,
        existing: Option<&HostSummary>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label_val = existing.map(|h| h.label.clone()).unwrap_or_default();
        let addr_val = existing.map(|h| h.address.clone()).unwrap_or_default();
        let port_val = existing
            .map(|h| h.port.to_string())
            .unwrap_or_else(|| "22".into());
        let user_val = existing
            .map(|h| h.username.clone())
            .unwrap_or_else(|| "root".into());
        let tags_val = existing.map(|h| h.tags.join(", ")).unwrap_or_default();
        let cmd_val = existing
            .and_then(|h| h.startup_command.clone())
            .unwrap_or_default();
        let auto_reconnect = existing.map(|h| h.auto_reconnect).unwrap_or(true);
        let keepalive_val = existing
            .and_then(|h| h.keepalive_interval_secs)
            .map(|s| s.to_string())
            .unwrap_or_else(|| "15".into());
        let multiplexer = existing.and_then(|h| h.multiplexer.clone());
        let mux_session_val = existing
            .and_then(|h| h.multiplexer_session.clone())
            .unwrap_or_else(|| "main".into());
        let status_bar_enabled = existing.map(|h| h.status_bar_enabled).unwrap_or(true);
        let status_poll_val = existing
            .and_then(|h| h.status_poll_secs)
            .map(|s| s.to_string())
            .unwrap_or_else(|| "3".into());
        let forward_agent = existing.map(|h| h.forward_agent).unwrap_or(false);
        let agent_access = existing
            .map(|h| h.agent_access.clone())
            .unwrap_or_else(|| "none".into());
        self.refresh_agent_status(cx);

        let modal = HostFormModal {
            editing_id: existing.map(|h| h.id.clone()),
            label: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("e.g. Prod API")
                    .default_value(label_val)
            }),
            address: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("e.g. 192.168.1.10 or server.example.com")
                    .default_value(addr_val)
            }),
            port: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("22")
                    .default_value(port_val)
            }),
            username: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("root")
                    .default_value(user_val)
            }),
            auth_method: existing
                .map(|h| h.auth_method.clone())
                .unwrap_or_else(|| "password".into()),
            password: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(if existing.is_some_and(|h| h.has_password) {
                        "Leave empty to keep existing password"
                    } else {
                        "SSH password"
                    })
                    .masked(true)
            }),
            ssh_key_id: existing.and_then(|h| h.ssh_key_id.clone()),
            key_picker_open: false,
            identity_file_path: existing.and_then(|h| h.identity_file_path.clone()),
            jump_host_id: existing.and_then(|h| h.jump_host_id.clone()),
            proxy_command: existing.and_then(|h| h.proxy_command.clone()),
            group_id: existing.and_then(|h| h.group_id.clone()),
            group_picker_open: false,
            tags: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("web, prod, docker")
                    .default_value(tags_val)
            }),
            startup_command: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Optional startup command (e.g. cd /srv/app)")
                    .default_value(cmd_val)
            }),
            auto_reconnect,
            keepalive_secs: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("15")
                    .default_value(keepalive_val)
            }),
            multiplexer,
            multiplexer_session: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("main")
                    .default_value(mux_session_val)
            }),
            status_bar_enabled,
            status_poll_secs: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("3")
                    .default_value(status_poll_val)
            }),
            forward_agent,
            agent_access,
        };
        self.modal = Some(ActiveModal::HostForm(Box::new(modal)));
        cx.notify();
    }

    pub fn open_group_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = Some(ActiveModal::GroupForm(GroupFormModal {
            name: cx
                .new(|cx| InputState::new(window, cx).placeholder("Group name (e.g. Production)")),
            color: "#d97757".into(),
        }));
        cx.notify();
    }

    pub fn handle_omnibar_quick_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.host_search_input.read(cx).value().trim().to_string();
        if !raw.to_lowercase().starts_with("ssh ") {
            return;
        }
        let target = raw[4..].trim();
        if target.is_empty() {
            return;
        }
        // Check if target matches an ~/.ssh/config alias
        if self
            .ssh_config_hosts
            .iter()
            .any(|h| h.alias.eq_ignore_ascii_case(target))
        {
            self.connect_ssh_config_tab(target.to_string(), window, cx);
            return;
        }
        // Parse user@host[:port]
        let (user, host_port) = match target.split_once('@') {
            Some((u, hp)) => (u.to_string(), hp),
            None => ("root".to_string(), target),
        };
        let (addr, port) = match host_port.rsplit_once(':') {
            Some((a, p)) if p.parse::<u16>().is_ok() => (a.to_string(), p.parse::<u16>().unwrap()),
            _ => (host_port.to_string(), 22),
        };
        let input = termivex_core::db::HostInput {
            id: None,
            label: format!("{user}@{addr}"),
            address: addr,
            port,
            username: user,
            auth_method: "key".into(),
            password: None,
            ssh_key_id: self.ssh_keys.first().map(|k| k.id.clone()),
            identity_file_path: None,
            jump_host_id: None,
            proxy_command: None,
            group_id: None,
            tags: vec!["quick".into()],
            startup_command: None,
            auto_reconnect: true,
            keepalive_interval_secs: None,
            multiplexer: None,
            multiplexer_session: None,
            status_bar_enabled: true,
            status_poll_secs: None,
            forward_agent: false,
            agent_access: "none".into(),
        };
        match self.core.db.save_host(input) {
            Ok(saved) => {
                self.refresh_vault(cx);
                self.connect_ssh_host_tab(
                    saved.id,
                    saved.label,
                    format!("{}@{}:{}", saved.username, saved.address, saved.port),
                    window,
                    cx,
                );
            }
            Err(e) => {
                self.banner_error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    pub fn render_hosts_view(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let query = self
            .host_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let is_quick_ssh = query.starts_with("ssh ");

        let filter_mode = self.selected_group_id.as_deref();
        let show_vault = filter_mode != Some("__sshcfg__");
        let show_sshcfg = filter_mode.is_none() || filter_mode == Some("__sshcfg__");

        let filtered: Vec<&HostSummary> = if show_vault {
            self.hosts
                .iter()
                .filter(|h| {
                    if let Some(gid) = filter_mode
                        && gid != "__vault__"
                        && h.group_id.as_deref() != Some(gid)
                    {
                        return false;
                    }
                    if query.is_empty() || is_quick_ssh {
                        return true;
                    }
                    h.label.to_lowercase().contains(&query)
                        || h.address.to_lowercase().contains(&query)
                        || h.username.to_lowercase().contains(&query)
                        || h.tags.iter().any(|t| t.to_lowercase().contains(&query))
                })
                .collect()
        } else {
            Vec::new()
        };

        let filtered_sshcfg: Vec<&termivex_core::pty_manager::SshConfigHost> = if show_sshcfg {
            self.ssh_config_hosts
                .iter()
                .filter(|h| {
                    if query.is_empty() || is_quick_ssh {
                        return true;
                    }
                    h.alias.to_lowercase().contains(&query)
                        || h.hostname.to_lowercase().contains(&query)
                        || h.user
                            .as_deref()
                            .unwrap_or("")
                            .to_lowercase()
                            .contains(&query)
                        || (h.is_cloudflare && "cloudflare".contains(&query))
                })
                .collect()
        } else {
            Vec::new()
        };

        let total_visible = filtered.len() + filtered_sshcfg.len();

        div()
            .flex_1()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            // Header toolbar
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
                        IconName::Server,
                        "SSH Hosts",
                        format!(
                            "{} saved · {} ~/.ssh/config",
                            self.hosts.len(),
                            self.ssh_config_hosts.len()
                        ),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("quick-local-shell-btn")
                                    .hd()
                                    .hd_surface()
                                    .icon(Icon::new(IconName::Terminal))
                                    .label("Local Shell")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_local_shell_tab(None, None, None, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("import-clients-btn")
                                    .hd()
                                    .hd_surface()
                                    .icon(Icon::new(IconName::Download))
                                    .label("Import Hosts")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_import_hosts_wizard(cx);
                                    })),
                            )
                            .child(
                                Button::new("new-group-btn")
                                    .hd()
                                    .hd_outline()
                                    .icon(Icon::new(IconName::Plus))
                                    .label("Group")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_group_form(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("new-host-btn")
                                    .primary()
                                    .hd()
                                    .icon(Icon::new(IconName::Plus))
                                    .label("New Host")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_host_form(None, window, cx);
                                    })),
                            ),
                    ),
            )
            // Search & Group filter bar
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2p5()
                    .px_5()
                    .py_3()
                    .border_b_1()
                    .border_color(theme::c(LINE))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.))
                            .max_w(px(380.))
                            .child(theme::search_input(&self.host_search_input)),
                    )
                    .when(is_quick_ssh, |d| {
                        d.child(
                            Button::new("omnibar-ssh-go")
                                .primary()
                                .hd()
                                .label("Quick Connect")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.handle_omnibar_quick_connect(window, cx);
                                })),
                        )
                    })
                    .child({
                        let all_selected = self.selected_group_id.is_none();
                        let vault_selected = self.selected_group_id.as_deref() == Some("__vault__");
                        let sshcfg_selected =
                            self.selected_group_id.as_deref() == Some("__sshcfg__");
                        let total_all = self.hosts.len() + self.ssh_config_hosts.len();

                        let segment = |id: SharedString,
                                       label: String,
                                       count: Option<usize>,
                                       dot_color: Option<u32>,
                                       selected: bool| {
                            div()
                                .id(id)
                                .h(px(28.))
                                .px_2p5()
                                .rounded_md()
                                .border_1()
                                .border_color(if selected {
                                    theme::c(LINE)
                                } else {
                                    theme::c(CHROME)
                                })
                                .bg(if selected {
                                    theme::c(SURFACE)
                                } else {
                                    theme::c(CHROME)
                                })
                                .cursor_pointer()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1p5()
                                .text_xs()
                                .font_weight(if selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if selected {
                                    theme::c(FG)
                                } else {
                                    theme::c(MUTED)
                                })
                                .hover(|s| s.bg(theme::c(SURFACE)).text_color(theme::c(FG)))
                                .when_some(dot_color, |d, color| {
                                    d.child(
                                        div()
                                            .w(px(6.))
                                            .h(px(6.))
                                            .rounded_full()
                                            .flex_shrink_0()
                                            .bg(theme::c(color)),
                                    )
                                })
                                .child(label)
                                .when_some(count, |d, c| {
                                    d.child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(if selected {
                                                theme::hsla(ACCENT).opacity(0.20)
                                            } else {
                                                theme::hsla(SURFACE)
                                            })
                                            .text_xs()
                                            .font_family(theme::mono_font())
                                            .text_color(theme::c(if selected {
                                                ACCENT_SOFT
                                            } else {
                                                FAINT
                                            }))
                                            .child(c.to_string()),
                                    )
                                })
                        };

                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                // Standard segmented control matching 34px search bar height
                                div()
                                    .min_h(px(34.))
                                    .p_0p5()
                                    .rounded_lg()
                                    .bg(theme::c(CHROME))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_0p5()
                                    .child(
                                        segment(
                                            "grp-all".into(),
                                            "All".into(),
                                            Some(total_all),
                                            None,
                                            all_selected,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.selected_group_id = None;
                                            cx.notify();
                                        })),
                                    )
                                    .when(!self.hosts.is_empty(), |d| {
                                        d.child(
                                            segment(
                                                "grp-vault".into(),
                                                "Vault".into(),
                                                Some(self.hosts.len()),
                                                None,
                                                vault_selected,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.selected_group_id = Some("__vault__".into());
                                                cx.notify();
                                            })),
                                        )
                                    })
                                    .when(!self.ssh_config_hosts.is_empty(), |d| {
                                        d.child(
                                            segment(
                                                "grp-sshcfg".into(),
                                                "~/.ssh/config".into(),
                                                Some(self.ssh_config_hosts.len()),
                                                None,
                                                sshcfg_selected,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.selected_group_id = Some("__sshcfg__".into());
                                                cx.notify();
                                            })),
                                        )
                                    }),
                            )
                            .when(!self.groups.is_empty(), |d| {
                                d.child(
                                    div()
                                        .min_h(px(34.))
                                        .p_0p5()
                                        .rounded_lg()
                                        .bg(theme::c(CHROME))
                                        .border_1()
                                        .border_color(theme::c(LINE))
                                        .flex()
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_0p5()
                                        .children(self.groups.iter().map(|g| {
                                            let gid = g.id.clone();
                                            let selected =
                                                self.selected_group_id.as_deref() == Some(&g.id);
                                            let grp_count = self
                                                .hosts
                                                .iter()
                                                .filter(|h| h.group_id.as_deref() == Some(&g.id))
                                                .count();
                                            let dot_hex = u32::from_str_radix(
                                                g.color.trim_start_matches('#'),
                                                16,
                                            )
                                            .unwrap_or(ACCENT);
                                            segment(
                                                SharedString::from(format!("grp-{}", g.id)),
                                                g.name.clone(),
                                                Some(grp_count),
                                                Some(dot_hex),
                                                selected,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.selected_group_id = Some(gid.clone());
                                                cx.notify();
                                            }))
                                        })),
                                )
                            })
                    }),
            )
            // Main Hosts List (Saved Vault Cards + ~/.ssh/config Structured List)
            .child(
                div()
                    .id("hosts-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .p_5()
                    .child(if total_visible == 0 {
                        theme::empty_state(
                            IconName::Server,
                            if query.is_empty() {
                                "No SSH hosts yet"
                            } else {
                                "No matching hosts"
                            },
                            if query.is_empty() {
                                "Add your first SSH host, import an encrypted .tvex vault, or open a local terminal."
                            } else {
                                "Try a different search term or type `ssh user@host` for quick connect."
                            },
                        )
                        .child(
                            div()
                                .mt_2()
                                .flex()
                                .flex_row()
                                .gap_2()
                                .child(
                                    Button::new("empty-add-host")
                                        .primary()
                                        .hd()
                                        .icon(Icon::new(IconName::Plus))
                                        .label("Add SSH Host")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_host_form(None, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("empty-local-shell")
                                        .hd()
                                        .hd_surface()
                                        .icon(Icon::new(IconName::Terminal))
                                        .label("Local Terminal")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_local_shell_tab(None, None, None, window, cx);
                                        })),
                                ),
                        )
                        .into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_col()
                            .gap_6()
                            // Section 1: Saved Vault Hosts
                            .when(!filtered.is_empty(), |d| {
                                d.child(
                                    div()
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
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme::c(MUTED))
                                                        .child(format!(
                                                            "SAVED VAULT HOSTS ({})",
                                                            filtered.len()
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .grid()
                                                .grid_cols(2)
                                                .gap_3()
                                                .w_full()
                                                .children(filtered.into_iter().map(|h| {
                                                    let host_clone = h.clone();
                                                    let id_conn = h.id.clone();
                                                    let label_conn = h.label.clone();
                                                    let sub_conn = format!(
                                                        "{}@{}:{}",
                                                        h.username, h.address, h.port
                                                    );
                                                    let id_sftp = h.id.clone();
                                                    let id_del = h.id.clone();
                                                    let is_key = h.auth_method == "key";
                                                    let group_name =
                                                        h.group_id.as_ref().and_then(|gid| {
                                                            self.groups
                                                                .iter()
                                                                .find(|g| &g.id == gid)
                                                                .map(|g| g.name.clone())
                                                        });

                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "host-card-{}",
                                                            h.id
                                                        )))
                                                        .w_full()
                                                        .min_w_0()
                                                        .px_4()
                                                        .py_3p5()
                                                        .rounded_xl()
                                                        .bg(theme::c(SURFACE))
                                                        .border_1()
                                                        .border_color(theme::c(LINE))
                                                        .cursor_pointer()
                                                        .hover(|d| {
                                                            d.bg(theme::c(RAISED))
                                                                .border_color(theme::c(ACCENT))
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.connect_ssh_host_tab(
                                                                    id_conn.clone(),
                                                                    label_conn.clone(),
                                                                    sub_conn.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .flex()
                                                        .flex_col()
                                                        .gap_2()
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_row()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap_2p5()
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .flex()
                                                                        .flex_row()
                                                                        .items_center()
                                                                        .gap_3()
                                                                        .child(
                                                                            div()
                                                                                 .w(px(36.))
                                                                                .h(px(36.))
                                                                                .flex_shrink_0()
                                                                                .rounded_lg()
                                                                                .bg(theme::c(CHROME))
                                                                                .border_1()
                                                                                .border_color(
                                                                                    theme::c(
                                                                                        LINE_STRONG,
                                                                                    ),
                                                                                )
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .child(theme::icon(
                                                                                    if is_key {
                                                                                        IconName::KeyRound
                                                                                    } else {
                                                                                        IconName::Server
                                                                                    },
                                                                                    15.0,
                                                                                    if is_key {
                                                                                        INFO_SOFT
                                                                                    } else {
                                                                                        ACCENT_SOFT
                                                                                    },
                                                                                )),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .flex_1()
                                                                                .min_w_0()
                                                                                .flex()
                                                                                .flex_col()
                                                                                .gap_0p5()
                                                                                .child(
                                                                                    div()
                                                                                        .text_sm()
                                                                                        .font_weight(
                                                                                            FontWeight::SEMIBOLD,
                                                                                        )
                                                                                        .text_color(
                                                                                            theme::c(
                                                                                                FG,
                                                                                            ),
                                                                                        )
                                                                                        .truncate()
                                                                                        .child(
                                                                                            h.label
                                                                                                .clone(),
                                                                                        ),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .text_xs()
                                                                                        .font_family(
                                                                                            theme::mono_font(),
                                                                                        )
                                                                                        .text_color(
                                                                                            theme::c(
                                                                                                MUTED,
                                                                                            ),
                                                                                        )
                                                                                        .truncate()
                                                                                        .child(
                                                                                            format!(
                                                                                                "{}@{}:{}",
                                                                                                h.username,
                                                                                                h.address,
                                                                                                h.port
                                                                                            ),
                                                                                        ),
                                                                                ),
                                                                        ),
                                                                )
                                                                // Compact icon-only secondary actions (click card to connect)
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .flex_row()
                                                                        .items_center()
                                                                        .flex_shrink_0()
                                                                        .gap_0p5()
                                                                        .child(
                                                                            Button::new(
                                                                                SharedString::from(
                                                                                    format!(
                                                                                        "sftp-{}",
                                                                                        h.id
                                                                                    ),
                                                                                ),
                                                                            )
                                                                            .ghost()
                                                                            .hd_icon()
                                                                            .tooltip("Open SFTP")
                                                                            .icon(Icon::new(
                                                                                IconName::ArrowLeftRight,
                                                                            ))
                                                                            .on_click(cx.listener(
                                                                                move |this,
                                                                                      _,
                                                                                      _,
                                                                                      cx| {
                                                                                    cx.stop_propagation();
                                                                                    this.sftp_ui
                                                                                        .selected_host_id =
                                                                                        Some(
                                                                                            id_sftp
                                                                                                .clone(),
                                                                                        );
                                                                                    this.active_section =
                                                                                        NavSection::Sftp;
                                                                                    this.active_tab_id =
                                                                                        None;
                                                                                    this.connect_sftp_selected(
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            )),
                                                                        )
                                                                        .child(
                                                                            Button::new(
                                                                                SharedString::from(
                                                                                    format!(
                                                                                        "edit-{}",
                                                                                        h.id
                                                                                    ),
                                                                                ),
                                                                            )
                                                                            .ghost()
                                                                            .hd_icon()
                                                                            .tooltip("Edit Host")
                                                                            .icon(Icon::new(
                                                                                IconName::Pencil,
                                                                            ))
                                                                            .on_click(cx.listener(
                                                                                move |this,
                                                                                      _,
                                                                                      window,
                                                                                      cx| {
                                                                                    cx.stop_propagation();
                                                                                    this.open_host_form(
                                                                                        Some(
                                                                                            &host_clone,
                                                                                        ),
                                                                                        window,
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            )),
                                                                        )
                                                                        .child(
                                                                            Button::new(
                                                                                SharedString::from(
                                                                                    format!(
                                                                                        "del-{}",
                                                                                        h.id
                                                                                    ),
                                                                                ),
                                                                            )
                                                                            .ghost()
                                                                            .hd_icon()
                                                                            .tooltip("Delete Host")
                                                                            .icon(Icon::new(
                                                                                IconName::Trash,
                                                                            ))
                                                                            .on_click(cx.listener(
                                                                                move |this,
                                                                                      _,
                                                                                      _,
                                                                                      cx| {
                                                                                    cx.stop_propagation();
                                                                                    if let Err(e) =
                                                                                        this.core
                                                                                            .db
                                                                                            .delete_host(
                                                                                                &id_del,
                                                                                            )
                                                                                    {
                                                                                        this.banner_error =
                                                                                            Some(
                                                                                                e.to_string(),
                                                                                            );
                                                                                    } else {
                                                                                        this.refresh_vault(
                                                                                            cx,
                                                                                        );
                                                                                    }
                                                                                },
                                                                            )),
                                                                        ),
                                                                ),
                                                        )
                                                        .when(
                                                            group_name.is_some()
                                                                || !h.tags.is_empty()
                                                                || h.jump_host_id.is_some(),
                                                            |d| {
                                                                d.child(
                                                                    div()
                                                                        .flex()
                                                                        .flex_row()
                                                                        .flex_wrap()
                                                                        .gap_1()
                                                                        .pl(px(46.))
                                                                        .when_some(
                                                                            group_name,
                                                                            |d, gn| {
                                                                                d.child(
                                                                                    div()
                                                                                        .px_1p5()
                                                                                        .py_0p5()
                                                                                        .rounded_sm()
                                                                                        .bg(theme::c(
                                                                                            CHROME,
                                                                                        ))
                                                                                        .text_xs()
                                                                                        .text_color(
                                                                                            theme::c(
                                                                                                ACCENT_SOFT,
                                                                                            ),
                                                                                        )
                                                                                        .child(gn),
                                                                                )
                                                                            },
                                                                        )
                                                                        .when(
                                                                            h.jump_host_id.is_some(),
                                                                            |d| {
                                                                                d.child(
                                                                                    div()
                                                                                        .px_1p5()
                                                                                        .py_0p5()
                                                                                        .rounded_sm()
                                                                                        .bg(theme::c(
                                                                                            CHROME,
                                                                                        ))
                                                                                        .text_xs()
                                                                                        .text_color(
                                                                                            theme::c(
                                                                                                INFO_SOFT,
                                                                                            ),
                                                                                        )
                                                                                        .child(
                                                                                            "ProxyJump",
                                                                                        ),
                                                                                )
                                                                            },
                                                                        )
                                                                        .children(h.tags.iter().map(
                                                                            |t| {
                                                                                div()
                                                                                    .px_1p5()
                                                                                    .py_0p5()
                                                                                    .rounded_sm()
                                                                                    .bg(theme::c(
                                                                                        CHROME,
                                                                                    ))
                                                                                    .text_xs()
                                                                                    .text_color(
                                                                                        theme::c(
                                                                                            MUTED,
                                                                                        ),
                                                                                    )
                                                                                    .child(format!(
                                                                                        "#{t}"
                                                                                    ))
                                                                            },
                                                                        )),
                                                                )
                                                            },
                                                        )
                                                })),
                                        ),
                                )
                            })
                            // Section 2: ~/.ssh/config Hosts (clean structured list)
                            .when(!filtered_sshcfg.is_empty(), |d| {
                                let count = filtered_sshcfg.len();
                                d.child(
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
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme::c(MUTED))
                                                        .child(format!(
                                                            "~/.SSH/CONFIG HOSTS ({count})"
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(theme::c(theme::FAINT))
                                                        .child("Loaded automatically from ~/.ssh/config"),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .rounded_xl()
                                                .bg(theme::c(SURFACE))
                                                .border_1()
                                                .border_color(theme::c(LINE))
                                                .overflow_hidden()
                                                .flex()
                                                .flex_col()
                                                .children(filtered_sshcfg.into_iter().enumerate().map(
                                                    |(idx, entry)| {
                                                        let alias = entry.alias.clone();
                                                        let endpoint = format!(
                                                            "{}@{}:{}",
                                                            entry.user.as_deref().unwrap_or("root"),
                                                            entry.hostname,
                                                            entry.port
                                                        );
                                                        let key_name = entry
                                                            .identity_file
                                                            .as_deref()
                                                            .and_then(|p| {
                                                                p.rsplit(['/', '\\']).next()
                                                            })
                                                            .map(|s| s.to_string());

                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "sshcfg-row-{}",
                                                                entry.alias
                                                            )))
                                                            .flex()
                                                            .flex_row()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap_3()
                                                            .px_4()
                                                            .py_3()
                                                            .when(idx > 0, |d| {
                                                                d.border_t_1()
                                                                    .border_color(theme::c(
                                                                        theme::LINE_SUBTLE,
                                                                    ))
                                                            })
                                                            .hover(|d| d.bg(theme::c(RAISED)))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.connect_ssh_config_tab(
                                                                        alias.clone(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .flex()
                                                                    .flex_row()
                                                                    .items_center()
                                                                    .gap_3()
                                                                    .child(
                                                                        div()
                                                                            .w(px(32.))
                                                                            .h(px(32.))
                                                                            .flex_shrink_0()
                                                                            .rounded_lg()
                                                                            .bg(theme::c(CHROME))
                                                                            .border_1()
                                                                            .border_color(theme::c(
                                                                                LINE,
                                                                            ))
                                                                            .flex()
                                                                            .items_center()
                                                                            .justify_center()
                                                                            .child(theme::icon(
                                                                                if entry.is_cloudflare {
                                                                                    IconName::Cloud
                                                                                } else {
                                                                                    IconName::Server
                                                                                },
                                                                                15.0,
                                                                                if entry.is_cloudflare {
                                                                                    ACCENT_SOFT
                                                                                } else {
                                                                                    INFO_SOFT
                                                                                },
                                                                            )),
                                                                    )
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
                                                                                            .font_weight(
                                                                                                FontWeight::SEMIBOLD,
                                                                                            )
                                                                                            .text_color(
                                                                                                theme::c(
                                                                                                    FG,
                                                                                                ),
                                                                                            )
                                                                                            .truncate()
                                                                                            .child(
                                                                                                entry
                                                                                                    .alias
                                                                                                    .clone(),
                                                                                            ),
                                                                                    )
                                                                                    .when(
                                                                                        entry.is_cloudflare,
                                                                                        |d| {
                                                                                            d.child(
                                                                                                div()
                                                                                                    .px_1p5()
                                                                                                    .py_0p5()
                                                                                                    .rounded_sm()
                                                                                                    .bg(theme::c(
                                                                                                        CHROME,
                                                                                                    ))
                                                                                                    .text_xs()
                                                                                                    .text_color(
                                                                                                        theme::c(
                                                                                                            ACCENT_SOFT,
                                                                                                        ),
                                                                                                    )
                                                                                                    .child(
                                                                                                        "Cloudflare",
                                                                                                    ),
                                                                                            )
                                                                                        },
                                                                                    )
                                                                                    .when_some(
                                                                                        key_name,
                                                                                        |d, kn| {
                                                                                            d.child(
                                                                                                div()
                                                                                                    .px_1p5()
                                                                                                    .py_0p5()
                                                                                                    .rounded_sm()
                                                                                                    .bg(theme::c(
                                                                                                        CHROME,
                                                                                                    ))
                                                                                                    .text_xs()
                                                                                                    .font_family(
                                                                                                        theme::mono_font(),
                                                                                                    )
                                                                                                    .text_color(
                                                                                                        theme::c(
                                                                                                            MUTED,
                                                                                                        ),
                                                                                                    )
                                                                                                    .child(kn),
                                                                                            )
                                                                                        },
                                                                                    ),
                                                                            )
                                                                            .child(
                                                                                div()
                                                                                    .text_xs()
                                                                                    .font_family(
                                                                                        theme::mono_font(),
                                                                                    )
                                                                                    .text_color(
                                                                                        theme::c(
                                                                                            MUTED,
                                                                                        ),
                                                                                    )
                                                                                    .truncate()
                                                                                    .child(endpoint),
                                                                            ),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_shrink_0()
                                                                    .flex()
                                                                    .items_center()
                                                                    .child(theme::icon(
                                                                        IconName::ChevronRight,
                                                                        15.0,
                                                                        MUTED,
                                                                    )),
                                                            )
                                                    },
                                                )),
                                        ),
                                )
                            })
                            .into_any_element()
                    }),
            )
    }
}
