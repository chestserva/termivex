use crate::TermivexApp;
use crate::app_models::ActiveModal;
use crate::theme::{
    self, ACCENT, ACCENT_SOFT, CANVAS, CHROME, FG, HdButtonExt as _, INFO_SOFT, LINE, MUTED, OK,
    RAISED, SOFT, SURFACE, WARN,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use termivex_core::sftp_manager;

impl TermivexApp {
    pub fn refresh_sftp_local(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        match sftp_manager::list_local_dir(path) {
            Ok(resp) => {
                self.sftp_ui.local_path = resp.current_path;
                self.sftp_ui.local_entries = resp.entries;
                self.sftp_ui.selected_local = None;
            }
            Err(e) => self.banner_error = Some(e.to_string()),
        }
        cx.notify();
    }

    pub fn connect_sftp_selected(&mut self, cx: &mut Context<Self>) {
        let Some(host_id) = self
            .sftp_ui
            .selected_host_id
            .clone()
            .or_else(|| self.hosts.first().map(|h| h.id.clone()))
        else {
            self.banner_error = Some("Add an SSH host first to connect SFTP.".into());
            cx.notify();
            return;
        };
        self.sftp_ui.selected_host_id = Some(host_id.clone());
        self.sftp_ui.busy = true;
        self.sftp_ui.status = Some("Connecting SFTP...".into());
        cx.notify();

        let core = self.core.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    let conn = core
                        .sftp
                        .connect_sftp(core.db.clone(), core.host_key_verifier(), &host_id)
                        .await?;
                    let listing = core
                        .sftp
                        .list_remote_dir(&conn.sftp_id, &conn.remote_home)
                        .await?;
                    Ok::<_, termivex_core::error::AppError>((conn.sftp_id, listing))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.sftp_ui.busy = false;
                match res {
                    Ok(Ok((sftp_id, listing))) => {
                        this.sftp_ui.sftp_id = Some(sftp_id);
                        this.sftp_ui.remote_path = listing.current_path;
                        this.sftp_ui.remote_entries = listing.entries;
                        this.sftp_ui.selected_remote = None;
                        this.sftp_ui.status = Some("SFTP Connected".into());
                    }
                    Ok(Err(e)) => {
                        this.sftp_ui.status = None;
                        this.banner_error = Some(e.to_string());
                    }
                    Err(e) => {
                        this.sftp_ui.status = None;
                        this.banner_error = Some(e.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn load_sftp_remote(&mut self, remote_path: String, cx: &mut Context<Self>) {
        let Some(sftp_id) = self.sftp_ui.sftp_id.clone() else {
            return;
        };
        self.sftp_ui.busy = true;
        cx.notify();
        let core = self.core.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { core.sftp.list_remote_dir(&sftp_id, &remote_path).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.sftp_ui.busy = false;
                match res {
                    Ok(Ok(listing)) => {
                        this.sftp_ui.remote_path = listing.current_path;
                        this.sftp_ui.remote_entries = listing.entries;
                        this.sftp_ui.selected_remote = None;
                    }
                    Ok(Err(e)) => this.banner_error = Some(e.to_string()),
                    Err(e) => this.banner_error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn upload_selected_local(&mut self, cx: &mut Context<Self>) {
        let (Some(sftp_id), Some(entry)) = (
            self.sftp_ui.sftp_id.clone(),
            self.sftp_ui.selected_local.clone(),
        ) else {
            return;
        };
        if entry.is_dir {
            self.banner_error = Some("Select a file to upload.".into());
            cx.notify();
            return;
        }
        let remote_dir = self.sftp_ui.remote_path.trim_end_matches('/').to_string();
        let remote_target = format!("{remote_dir}/{}", entry.name);
        let local_src = entry.path.clone();
        self.sftp_ui.busy = true;
        self.sftp_ui.status = Some(format!("Uploading {}...", entry.name));
        cx.notify();

        let core = self.core.clone();
        let rt = self.rt.clone();
        let refresh_dir = self.sftp_ui.remote_path.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    core.sftp
                        .upload_file(&sftp_id, &local_src, &remote_target)
                        .await
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.sftp_ui.busy = false;
                match res {
                    Ok(Ok(bytes)) => {
                        this.sftp_ui.status = Some(format!("Uploaded {} bytes", bytes));
                        this.load_sftp_remote(refresh_dir, cx);
                    }
                    Ok(Err(e)) => this.banner_error = Some(e.to_string()),
                    Err(e) => this.banner_error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn download_selected_remote(&mut self, cx: &mut Context<Self>) {
        let (Some(sftp_id), Some(entry)) = (
            self.sftp_ui.sftp_id.clone(),
            self.sftp_ui.selected_remote.clone(),
        ) else {
            return;
        };
        if entry.is_dir {
            self.banner_error = Some("Select a file to download.".into());
            cx.notify();
            return;
        }
        let local_target = std::path::PathBuf::from(&self.sftp_ui.local_path)
            .join(&entry.name)
            .to_string_lossy()
            .to_string();
        let remote_src = entry.path.clone();
        let local_dir = self.sftp_ui.local_path.clone();
        self.sftp_ui.busy = true;
        self.sftp_ui.status = Some(format!("Downloading {}...", entry.name));
        cx.notify();

        let core = self.core.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    core.sftp
                        .download_file(&sftp_id, &remote_src, &local_target)
                        .await
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.sftp_ui.busy = false;
                match res {
                    Ok(Ok(bytes)) => {
                        this.sftp_ui.status = Some(format!("Downloaded {} bytes", bytes));
                        this.refresh_sftp_local(Some(local_dir), cx);
                    }
                    Ok(Err(e)) => this.banner_error = Some(e.to_string()),
                    Err(e) => this.banner_error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn disconnect_sftp(&mut self, cx: &mut Context<Self>) {
        if let Some(sid) = self.sftp_ui.sftp_id.take() {
            let core = self.core.clone();
            self.rt.spawn(async move {
                let _ = core.sftp.close_sftp(&sid).await;
            });
        }
        self.sftp_ui.remote_path = "/".into();
        self.sftp_ui.remote_entries.clear();
        self.sftp_ui.selected_remote = None;
        self.sftp_ui.busy = false;
        self.sftp_ui.status = None;
        cx.notify();
    }

    fn sftp_selected_host_info(&self) -> Option<(String, String, bool)> {
        let id = self.sftp_ui.selected_host_id.as_deref()?;
        if let Some(alias) = id.strip_prefix("sshcfg:") {
            let entry = self
                .ssh_config_hosts
                .iter()
                .find(|h| h.alias.eq_ignore_ascii_case(alias))?;
            let sub = format!(
                "{}@{}:{}",
                entry.user.as_deref().unwrap_or("root"),
                entry.hostname,
                entry.port
            );
            return Some((entry.alias.clone(), sub, entry.is_cloudflare));
        }
        let h = self.hosts.iter().find(|h| h.id == id)?;
        Some((
            h.label.clone(),
            format!("{}@{}:{}", h.username, h.address, h.port),
            false,
        ))
    }

    fn render_sftp_host_picker_rows(
        &self,
        id_prefix: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let query = self
            .sftp_ui
            .host_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();

        let vault_matches: Vec<_> = self
            .hosts
            .iter()
            .filter(|h| {
                query.is_empty()
                    || h.label.to_lowercase().contains(&query)
                    || h.address.to_lowercase().contains(&query)
                    || h.username.to_lowercase().contains(&query)
            })
            .collect();

        let sshcfg_matches: Vec<_> = self
            .ssh_config_hosts
            .iter()
            .filter(|h| {
                query.is_empty()
                    || h.alias.to_lowercase().contains(&query)
                    || h.hostname.to_lowercase().contains(&query)
                    || h.user
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&query)
                    || (h.is_cloudflare && "cloudflare".contains(&query))
            })
            .collect();

        let active_id = self.sftp_ui.selected_host_id.clone();
        let is_connected = self.sftp_ui.sftp_id.is_some();

        div()
            .flex()
            .flex_col()
            .gap_4()
            .when(vault_matches.is_empty() && sshcfg_matches.is_empty(), |d| {
                d.child(
                    div()
                        .py_8()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::c(FG))
                                .child("No matching hosts"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::c(MUTED))
                                .child("Try another search term or add a new host in SSH Hosts."),
                        ),
                )
            })
            .when(!vault_matches.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .px_1()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::c(MUTED))
                                .child(format!("SAVED VAULT HOSTS ({})", vault_matches.len())),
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
                                .children(vault_matches.into_iter().enumerate().map(|(idx, h)| {
                                    let hid = h.id.clone();
                                    let is_cur = is_connected && active_id.as_deref() == Some(&h.id);
                                    let is_key = h.auth_method == "key";
                                    div()
                                        .id(SharedString::from(format!("{id_prefix}-v-{}", h.id)))
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        .px_3p5()
                                        .py_2p5()
                                        .when(idx > 0, |d| {
                                            d.border_t_1().border_color(theme::c(theme::LINE_SUBTLE))
                                        })
                                        .cursor_pointer()
                                        .hover(|d| d.bg(theme::c(RAISED)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.sftp_ui.selected_host_id = Some(hid.clone());
                                            this.modal = None;
                                            this.connect_sftp_selected(cx);
                                        }))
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
                                                        .w(px(30.))
                                                        .h(px(30.))
                                                        .flex_shrink_0()
                                                        .rounded_lg()
                                                        .bg(theme::c(CHROME))
                                                        .border_1()
                                                        .border_color(theme::c(LINE))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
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
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .child(
                                                            div()
                                                                .text_sm()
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
                                                                    h.username, h.address, h.port
                                                                )),
                                                        ),
                                                ),
                                        )
                                        .child(if is_cur {
                                            div()
                                                .px_2()
                                                .py_0p5()
                                                .rounded_md()
                                                .bg(theme::c(CHROME))
                                                .text_xs()
                                                .text_color(theme::c(OK))
                                                .child("Connected")
                                                .into_any_element()
                                        } else {
                                            theme::icon(IconName::ChevronRight, 14.0, MUTED)
                                                .into_any_element()
                                        })
                                })),
                        ),
                )
            })
            .when(!sshcfg_matches.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .px_1()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::c(MUTED))
                                .child(format!("~/.SSH/CONFIG HOSTS ({})", sshcfg_matches.len())),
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
                                .children(sshcfg_matches.into_iter().enumerate().map(
                                    |(idx, entry)| {
                                        let hid = format!("sshcfg:{}", entry.alias);
                                        let is_cur = is_connected
                                            && active_id.as_deref() == Some(hid.as_str());
                                        let endpoint = format!(
                                            "{}@{}:{}",
                                            entry.user.as_deref().unwrap_or("root"),
                                            entry.hostname,
                                            entry.port
                                        );
                                        div()
                                            .id(SharedString::from(format!(
                                                "{id_prefix}-c-{}",
                                                entry.alias
                                            )))
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap_3()
                                            .px_3p5()
                                            .py_2p5()
                                            .when(idx > 0, |d| {
                                                d.border_t_1()
                                                    .border_color(theme::c(theme::LINE_SUBTLE))
                                            })
                                            .cursor_pointer()
                                            .hover(|d| d.bg(theme::c(RAISED)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.sftp_ui.selected_host_id = Some(hid.clone());
                                                this.modal = None;
                                                this.connect_sftp_selected(cx);
                                            }))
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
                                                            .w(px(30.))
                                                            .h(px(30.))
                                                            .flex_shrink_0()
                                                            .rounded_lg()
                                                            .bg(theme::c(CHROME))
                                                            .border_1()
                                                            .border_color(theme::c(LINE))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(theme::icon(
                                                                if entry.is_cloudflare {
                                                                    IconName::Cloud
                                                                } else {
                                                                    IconName::Server
                                                                },
                                                                14.0,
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
                                                                                FontWeight::MEDIUM,
                                                                            )
                                                                            .text_color(theme::c(
                                                                                FG,
                                                                            ))
                                                                            .truncate()
                                                                            .child(
                                                                                entry.alias.clone(),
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
                                                                    ),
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
                                            .child(if is_cur {
                                                div()
                                                    .px_2()
                                                    .py_0p5()
                                                    .rounded_md()
                                                    .bg(theme::c(CHROME))
                                                    .text_xs()
                                                    .text_color(theme::c(OK))
                                                    .child("Connected")
                                                    .into_any_element()
                                            } else {
                                                theme::icon(IconName::ChevronRight, 14.0, MUTED)
                                                    .into_any_element()
                                            })
                                    },
                                )),
                        ),
                )
            })
    }

    pub fn render_sftp_host_picker_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(540.))
            .h(px(560.))
            .max_h(px(620.))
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
                                    .child("Select SFTP Host"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child("Click any host to connect over SFTP immediately."),
                            ),
                    )
                    .child(
                        Button::new("sftp-picker-close")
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
                    .flex_shrink_0()
                    .px_5()
                    .py_3()
                    .border_b_1()
                    .border_color(theme::c(LINE))
                    .bg(theme::c(CANVAS))
                    .child(theme::search_input(&self.sftp_ui.host_search_input)),
            )
            .child(
                div()
                    .id("sftp-picker-modal-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .bg(theme::c(CANVAS))
                    .child(self.render_sftp_host_picker_rows("sp-modal", cx)),
            )
    }

    pub fn render_sftp_view(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let local_parent = std::path::Path::new(&self.sftp_ui.local_path)
            .parent()
            .map(|p| p.to_string_lossy().to_string());
        let remote_parent = {
            let p = self.sftp_ui.remote_path.trim_end_matches('/');
            match p.rfind('/') {
                Some(0) | None => "/".to_string(),
                Some(i) => p[..i].to_string(),
            }
        };
        let is_connected = self.sftp_ui.sftp_id.is_some();
        let selected_info = self.sftp_selected_host_info();
        let subtitle = if self.sftp_ui.busy {
            self.sftp_ui
                .status
                .clone()
                .unwrap_or_else(|| "Connecting SFTP...".into())
        } else if is_connected {
            if let Some((ref name, ref ep, _)) = selected_info {
                self.sftp_ui
                    .status
                    .clone()
                    .map(|s| format!("{s} · {name} ({ep})"))
                    .unwrap_or_else(|| format!("Connected to {name} ({ep})"))
            } else {
                "SFTP Connected".into()
            }
        } else {
            "Choose a remote host to browse & transfer files.".into()
        };

        div()
            .flex_1()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            // Top bar with clean searchable Host Selector trigger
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
                        IconName::ArrowLeftRight,
                        "SFTP File Transfer",
                        subtitle,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            // Sleek Host Selector dropdown trigger
                            .child(
                                div()
                                    .id("sftp-host-selector-btn")
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2p5()
                                    .h(px(34.))
                                    .px_3()
                                    .max_w(px(300.))
                                    .rounded_lg()
                                    .bg(theme::c(SURFACE))
                                    .border_1()
                                    .border_color(if is_connected {
                                        theme::c(LINE)
                                    } else {
                                        theme::c(ACCENT)
                                    })
                                    .cursor_pointer()
                                    .hover(|d| {
                                        d.bg(theme::c(RAISED)).border_color(theme::c(ACCENT))
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.modal = Some(ActiveModal::SftpHostPicker);
                                        this.sftp_ui
                                            .host_search_input
                                            .update(cx, |s, cx| s.focus(window, cx));
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .w(px(7.))
                                            .h(px(7.))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(theme::c(if self.sftp_ui.busy {
                                                WARN
                                            } else if is_connected {
                                                OK
                                            } else {
                                                MUTED
                                            })),
                                    )
                                    .child(theme::icon(
                                        if selected_info.as_ref().is_some_and(|x| x.2) {
                                            IconName::Cloud
                                        } else {
                                            IconName::Server
                                        },
                                        14.0,
                                        if is_connected { ACCENT_SOFT } else { MUTED },
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::c(FG))
                                            .truncate()
                                            .child(
                                                selected_info
                                                    .as_ref()
                                                    .map(|(lbl, _, _)| lbl.clone())
                                                    .unwrap_or_else(|| "Select Remote Host".into()),
                                            ),
                                    )
                                    .child(theme::icon(IconName::ChevronDown, 13.0, MUTED)),
                            )
                            .when(is_connected, |d| {
                                d.child(
                                    Button::new("sftp-reconnect-btn")
                                        .hd_surface()
                                        .hd_icon()
                                        .tooltip("Reconnect SFTP")
                                        .icon(Icon::new(IconName::RefreshCw))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.connect_sftp_selected(cx);
                                        })),
                                )
                                .child(
                                    Button::new("sftp-disconnect-btn")
                                        .hd_outline()
                                        .hd_compact()
                                        .icon(Icon::new(IconName::X))
                                        .label("Disconnect")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.disconnect_sftp(cx);
                                        })),
                                )
                            }),
                    ),
            )
            // Dual Pane
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_row()
                    .overflow_hidden()
                    // Local Pane
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .border_r_1()
                            .border_color(theme::c(LINE))
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .px_3()
                                    .py_2()
                                    .bg(theme::c(CHROME))
                                    .border_b_1()
                                    .border_color(theme::c(LINE))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .font_family(theme::mono_font())
                                            .text_color(theme::c(SOFT))
                                            .truncate()
                                            .child(format!("Local: {}", self.sftp_ui.local_path)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .flex_shrink_0()
                                            .gap_1p5()
                                            .when_some(local_parent, |d, parent| {
                                                d.child(
                                                    Button::new("sftp-local-up")
                                                        .hd_outline()
                                                        .hd_compact()
                                                        .icon(Icon::new(IconName::ArrowUp))
                                                        .label("Up")
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.refresh_sftp_local(Some(parent.clone()), cx);
                                                        })),
                                                )
                                            })
                                            .child(
                                                Button::new("sftp-upload-btn")
                                                    .primary()
                                                    .hd_compact()
                                                    .icon(Icon::new(IconName::Upload))
                                                    .label("Upload")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.upload_selected_local(cx);
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .id("sftp-local-list")
                                    .flex_1()
                                    .overflow_y_scroll()
                                    .p_2()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .children(self.sftp_ui.local_entries.iter().map(|entry| {
                                        let is_sel = self
                                            .sftp_ui
                                            .selected_local
                                            .as_ref()
                                            .is_some_and(|s| s.path == entry.path);
                                        let e_click = entry.clone();
                                        div()
                                            .id(SharedString::from(format!("sl-{}", entry.path)))
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .cursor_pointer()
                                            .text_xs()
                                            .when(is_sel, |d| d.bg(theme::c(RAISED)))
                                            .hover(|d| d.bg(theme::c(RAISED)))
                                            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                                if ev.click_count() >= 2 && e_click.is_dir {
                                                    this.refresh_sftp_local(Some(e_click.path.clone()), cx);
                                                } else {
                                                    this.sftp_ui.selected_local = Some(e_click.clone());
                                                    cx.notify();
                                                }
                                            }))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_2()
                                                    .text_color(theme::c(FG))
                                                    .child(if entry.is_dir {
                                                        theme::icon(IconName::Folder, 13.0, ACCENT_SOFT)
                                                    } else {
                                                        theme::icon(IconName::File, 13.0, MUTED)
                                                    })
                                                    .child(entry.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_color(theme::c(MUTED))
                                                    .child(if entry.is_dir {
                                                        "DIR".into()
                                                    } else {
                                                        format_size(entry.size)
                                                    }),
                                            )
                                    })),
                            ),
                    )
                    // Remote Pane (shows inline searchable Host Picker when disconnected!)
                    .child(if !is_connected {
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .px_4()
                                    .py_2p5()
                                    .bg(theme::c(CHROME))
                                    .border_b_1()
                                    .border_color(theme::c(LINE))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::c(SOFT))
                                            .child("Select Remote Host to Connect"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .child(format!(
                                                "{} host(s) available",
                                                self.hosts.len() + self.ssh_config_hosts.len()
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .px_4()
                                    .py_3()
                                    .border_b_1()
                                    .border_color(theme::c(LINE))
                                    .child(theme::search_input(&self.sftp_ui.host_search_input)),
                            )
                            .child(
                                div()
                                    .id("sftp-inline-host-picker")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .p_4()
                                    .child(self.render_sftp_host_picker_rows("sp-inline", cx)),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .flex_1()
                            .min_w_0()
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
                                    .py_2()
                                    .bg(theme::c(CHROME))
                                    .border_b_1()
                                    .border_color(theme::c(LINE))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .font_family(theme::mono_font())
                                            .text_color(theme::c(SOFT))
                                            .truncate()
                                            .child(format!("Remote: {}", self.sftp_ui.remote_path)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .flex_shrink_0()
                                            .gap_1p5()
                                            .child(
                                                Button::new("sftp-remote-up")
                                                    .hd_outline()
                                                    .hd_compact()
                                                    .icon(Icon::new(IconName::ArrowUp))
                                                    .label("Up")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.load_sftp_remote(
                                                            remote_parent.clone(),
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                Button::new("sftp-download-btn")
                                                    .primary()
                                                    .hd_compact()
                                                    .icon(Icon::new(IconName::Download))
                                                    .label("Download")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.download_selected_remote(cx);
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .px_3()
                                    .py_1p5()
                                    .bg(theme::c(SURFACE))
                                    .border_b_1()
                                    .border_color(theme::c(LINE))
                                    .child(div().flex_1().child(
                                        Input::new(&self.sftp_ui.new_dir_input)
                                            .small()
                                            .focus_bordered(false),
                                    ))
                                    .child(
                                        Button::new("sftp-mkdir-remote")
                                            .hd_surface()
                                            .hd_compact()
                                            .icon(Icon::new(IconName::FolderPlus))
                                            .label("New Folder")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let name = this
                                                    .sftp_ui
                                                    .new_dir_input
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                if name.is_empty() {
                                                    return;
                                                }
                                                let Some(sftp_id) = this.sftp_ui.sftp_id.clone()
                                                else {
                                                    return;
                                                };
                                                let target = format!(
                                                    "{}/{}",
                                                    this.sftp_ui.remote_path.trim_end_matches('/'),
                                                    name
                                                );
                                                let refresh_dir = this.sftp_ui.remote_path.clone();
                                                this.sftp_ui.new_dir_input.update(cx, |s, cx| {
                                                    s.set_value("", window, cx)
                                                });
                                                let core = this.core.clone();
                                                let rt = this.rt.clone();
                                                cx.spawn(async move |this, cx| {
                                                    let res = rt
                                                        .spawn(async move {
                                                            core.sftp
                                                                .create_remote_dir(&sftp_id, &target)
                                                                .await
                                                        })
                                                        .await;
                                                    let _ = this.update(cx, |this, cx| {
                                                        match res {
                                                            Ok(Ok(())) => this
                                                                .load_sftp_remote(refresh_dir, cx),
                                                            Ok(Err(e)) => {
                                                                this.banner_error =
                                                                    Some(e.to_string())
                                                            }
                                                            Err(e) => {
                                                                this.banner_error =
                                                                    Some(e.to_string())
                                                            }
                                                        }
                                                        cx.notify();
                                                    });
                                                })
                                                .detach();
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .id("sftp-remote-list")
                                    .flex_1()
                                    .overflow_y_scroll()
                                    .p_2()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .children(self.sftp_ui.remote_entries.iter().map(|entry| {
                                        let is_sel = self
                                            .sftp_ui
                                            .selected_remote
                                            .as_ref()
                                            .is_some_and(|s| s.path == entry.path);
                                        let e_click = entry.clone();
                                        let e_del = entry.clone();
                                        div()
                                            .id(SharedString::from(format!("sr-{}", entry.path)))
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .cursor_pointer()
                                            .text_xs()
                                            .when(is_sel, |d| d.bg(theme::c(RAISED)))
                                            .hover(|d| d.bg(theme::c(RAISED)))
                                            .on_click(cx.listener(
                                                move |this, ev: &ClickEvent, _, cx| {
                                                    if ev.click_count() >= 2 && e_click.is_dir {
                                                        this.load_sftp_remote(
                                                            e_click.path.clone(),
                                                            cx,
                                                        );
                                                    } else {
                                                        this.sftp_ui.selected_remote =
                                                            Some(e_click.clone());
                                                        cx.notify();
                                                    }
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_2()
                                                    .text_color(theme::c(FG))
                                                    .child(if entry.is_dir {
                                                        theme::icon(
                                                            IconName::Folder,
                                                            13.0,
                                                            ACCENT_SOFT,
                                                        )
                                                    } else {
                                                        theme::icon(IconName::File, 13.0, MUTED)
                                                    })
                                                    .child(entry.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        div().text_color(theme::c(MUTED)).child(
                                                            if entry.is_dir {
                                                                "DIR".into()
                                                            } else {
                                                                format_size(entry.size)
                                                            },
                                                        ),
                                                    )
                                                    .child(
                                                        Button::new(SharedString::from(format!(
                                                            "sr-del-{}",
                                                            entry.path
                                                        )))
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(Icon::new(IconName::X))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let Some(sftp_id) =
                                                                    this.sftp_ui.sftp_id.clone()
                                                                else {
                                                                    return;
                                                                };
                                                                let p = e_del.path.clone();
                                                                let is_dir = e_del.is_dir;
                                                                let refresh_dir = this
                                                                    .sftp_ui
                                                                    .remote_path
                                                                    .clone();
                                                                let core = this.core.clone();
                                                                let rt = this.rt.clone();
                                                                cx.spawn(async move |this, cx| {
                                                                    let res = rt
                                                                        .spawn(async move {
                                                                            core.sftp
                                                                                .delete_remote_entry(
                                                                                    &sftp_id,
                                                                                    &p,
                                                                                    is_dir,
                                                                                )
                                                                                .await
                                                                        })
                                                                        .await;
                                                                    let _ = this.update(
                                                                        cx,
                                                                        |this, cx| {
                                                                            match res {
                                                                                Ok(Ok(())) => this
                                                                                    .load_sftp_remote(
                                                                                        refresh_dir,
                                                                                        cx,
                                                                                    ),
                                                                                Ok(Err(e)) => {
                                                                                    this.banner_error =
                                                                                        Some(
                                                                                            e.to_string(),
                                                                                        )
                                                                                }
                                                                                Err(e) => {
                                                                                    this.banner_error =
                                                                                        Some(
                                                                                            e.to_string(),
                                                                                        )
                                                                                }
                                                                            }
                                                                            cx.notify();
                                                                        },
                                                                    );
                                                                })
                                                                .detach();
                                                            },
                                                        )),
                                                    ),
                                            )
                                    })),
                            )
                            .into_any_element()
                    }),
            )
    }
}

fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}
