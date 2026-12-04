use crate::TermivexApp;
use crate::app_models::{ActiveModal, MultiHostSnippetResult, SnippetFormModal, SnippetRunModal};
use crate::theme::{
    self, ACCENT, ACCENT_SOFT, CANVAS, CHROME, DANGER, DANGER_SOFT, FAINT, FG, HdButtonExt as _,
    INFO_SOFT, LINE, MUTED, OK, OK_SOFT, SOFT, SURFACE,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::{Disableable as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use termivex_core::clipboard_manager::write_clipboard_text;
use termivex_core::snippet_vars::{extract_snippet_variables, render_snippet_template};
use termivex_core::ssh_manager::SshManager;

impl TermivexApp {
    pub fn open_snippet_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = Some(ActiveModal::SnippetForm(SnippetFormModal {
            label: cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Restart Nginx")),
            category: cx.new(|cx| InputState::new(window, cx).default_value("Diagnostics")),
            command: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("Shell command (supports {{var}} or {{var:default}})...")
            }),
        }));
        cx.notify();
    }

    pub fn run_snippet_in_active_terminal(&mut self, command: String, cx: &mut Context<Self>) {
        let target_tab = self
            .active_tab_id
            .as_ref()
            .and_then(|id| self.tabs.iter().find(|t| &t.id == id))
            .or_else(|| self.tabs.last());

        let Some(tab) = target_tab else {
            self.banner_error = Some("Open a terminal tab first to execute a snippet.".into());
            cx.notify();
            return;
        };

        let mut payload = command;
        payload.push('\n');
        if let Some(pane) = tab.focused_pane() {
            pane.terminal.read(cx).send_bytes(payload.into_bytes());
        }
        self.active_tab_id = Some(tab.id.clone());
        cx.notify();
    }

    /// Launch a snippet: runs immediately if it has no `{{var}}` placeholders and isn't in
    /// multi-host mode; otherwise opens the Variable & Multi-Host Runner modal.
    pub fn trigger_snippet_run(
        &mut self,
        label: String,
        command: String,
        force_multi_host: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let extracted = extract_snippet_variables(&command);
        if !force_multi_host && extracted.is_empty() && !self.tabs.is_empty() {
            self.run_snippet_in_active_terminal(command, cx);
            return;
        }

        let vars: Vec<(String, Entity<InputState>)> = extracted
            .into_iter()
            .map(|v| {
                let name = v.name.clone();
                let default_val = v.default_value.unwrap_or_default();
                let placeholder = format!("Value for {{{{{name}}}}}");
                let input = cx.new(|cx| {
                    let s = InputState::new(window, cx).placeholder(placeholder);
                    if default_val.is_empty() {
                        s
                    } else {
                        s.default_value(default_val)
                    }
                });
                (name, input)
            })
            .collect();

        let multi_host_mode = force_multi_host || self.tabs.is_empty();
        self.modal = Some(ActiveModal::SnippetRun(Box::new(SnippetRunModal {
            snippet_label: label,
            template: command,
            vars,
            multi_host_mode,
            selected_host_ids: HashSet::new(),
            running: false,
            results: Vec::new(),
        })));
        cx.notify();
    }

    fn render_snippet_modal_command(&self, m: &SnippetRunModal, cx: &App) -> String {
        let mut values: HashMap<String, String> = HashMap::new();
        for (name, entity) in &m.vars {
            let val = entity.read(cx).value().to_string();
            if !val.is_empty() {
                values.insert(name.clone(), val);
            }
        }
        render_snippet_template(&m.template, &values)
    }

    pub fn execute_snippet_modal_active_terminal(&mut self, cx: &mut Context<Self>) {
        let rendered = match self.modal.as_ref() {
            Some(ActiveModal::SnippetRun(m)) => self.render_snippet_modal_command(m, cx),
            _ => return,
        };
        self.modal = None;
        self.run_snippet_in_active_terminal(rendered, cx);
    }

    pub fn execute_snippet_modal_multi_host(&mut self, cx: &mut Context<Self>) {
        let (rendered, targets) = match self.modal.as_mut() {
            Some(ActiveModal::SnippetRun(m)) => {
                if m.running || m.selected_host_ids.is_empty() {
                    return;
                }
                let cmd = {
                    let mut values: HashMap<String, String> = HashMap::new();
                    for (name, entity) in &m.vars {
                        let val = entity.read(cx).value().to_string();
                        if !val.is_empty() {
                            values.insert(name.clone(), val);
                        }
                    }
                    render_snippet_template(&m.template, &values)
                };
                let mut list: Vec<(String, String)> = Vec::new();
                for h in &self.hosts {
                    if m.selected_host_ids.contains(&h.id) {
                        list.push((h.id.clone(), h.label.clone()));
                    }
                }
                for c in &self.ssh_config_hosts {
                    let key = format!("sshcfg:{}", c.alias);
                    if m.selected_host_ids.contains(&key) {
                        list.push((key, format!("{} (~/.ssh/config)", c.alias)));
                    }
                }
                if list.is_empty() {
                    return;
                }
                m.running = true;
                m.results.clear();
                (cmd, list)
            }
            _ => return,
        };
        cx.notify();

        let core = self.core.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let results = rt
                .spawn(async move {
                    let mut handles = Vec::with_capacity(targets.len());
                    for (host_id, host_label) in targets {
                        let db = core.db.clone();
                        let verifier = core.host_key_verifier();
                        let prompter = core.auth_prompter();
                        let cmd = rendered.clone();
                        handles.push(tokio::spawn(async move {
                            match SshManager::run_oneshot_exec(
                                db,
                                verifier,
                                prompter,
                                &host_id,
                                &cmd,
                                Duration::from_secs(30),
                            )
                            .await
                            {
                                Ok(out) => MultiHostSnippetResult {
                                    host_id,
                                    host_label,
                                    exit_code: out.exit_code,
                                    stdout: out.stdout,
                                    stderr: out.stderr,
                                    error: None,
                                },
                                Err(e) => MultiHostSnippetResult {
                                    host_id,
                                    host_label,
                                    exit_code: None,
                                    stdout: String::new(),
                                    stderr: String::new(),
                                    error: Some(e.to_string()),
                                },
                            }
                        }));
                    }
                    let mut collected = Vec::with_capacity(handles.len());
                    for h in handles {
                        if let Ok(r) = h.await {
                            collected.push(r);
                        }
                    }
                    collected
                })
                .await
                .unwrap_or_default();

            let _ = this.update(cx, |this, cx| {
                if let Some(ActiveModal::SnippetRun(ref mut m)) = this.modal {
                    m.running = false;
                    m.results = results;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn render_snippet_run_modal(
        &self,
        m: &SnippetRunModal,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let preview = self.render_snippet_modal_command(m, cx);
        let has_terminal = !self.tabs.is_empty();
        let selected_count = m.selected_host_ids.len();
        let multi = m.multi_host_mode;
        let running = m.running;

        div()
            .w(px(640.))
            .max_h(px(760.))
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
                    .px_6()
                    .py_4()
                    .border_b_1()
                    .border_color(theme::c(LINE))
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
                                    .truncate()
                                    .child(format!("Run Snippet · {}", m.snippet_label)),
                            )
                            .child(
                                div()
                                    .whitespace_normal()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child("Fill variables and execute in the active terminal or concurrently across multiple SSH hosts."),
                            ),
                    )
                    .child(
                        Button::new("sn-run-x")
                            .ghost()
                            .hd_icon()
                            .icon(Icon::new(IconName::X))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            })),
                    ),
            )
            // Body
            .child(
                div()
                    .id("snippet-run-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .px_6()
                    .py_4()
                    .flex()
                    .flex_col()
                    .gap_4()
                    // Mode switcher (standard segmented control)
                    .child(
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
                                    Button::new("sn-mode-active")
                                        .with_variant(if !multi {
                                            ButtonVariant::Primary
                                        } else {
                                            ButtonVariant::Ghost
                                        })
                                        .small()
                                        .w_full()
                                        .icon(Icon::new(IconName::Terminal))
                                        .label("Active Terminal")
                                        .disabled(!has_terminal)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(ActiveModal::SnippetRun(ref mut sr)) =
                                                this.modal
                                            {
                                                sr.multi_host_mode = false;
                                            }
                                            cx.notify();
                                        })),
                                ),
                            )
                            .child(
                                div().flex_1().child(
                                    Button::new("sn-mode-multi")
                                        .with_variant(if multi {
                                            ButtonVariant::Primary
                                        } else {
                                            ButtonVariant::Ghost
                                        })
                                        .small()
                                        .w_full()
                                        .icon(Icon::new(IconName::Server))
                                        .label("Multi-Host Exec")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(ActiveModal::SnippetRun(ref mut sr)) =
                                                this.modal
                                            {
                                                sr.multi_host_mode = true;
                                            }
                                            cx.notify();
                                        })),
                                ),
                            ),
                    )
                    // Template variables
                    .when(!m.vars.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::c(SOFT))
                                        .child("Template Variables"),
                                )
                                .children(m.vars.iter().map(|(name, input)| {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_family(theme::mono_font())
                                                .text_color(theme::c(ACCENT_SOFT))
                                                .child(format!("{{{{{name}}}}}")),
                                        )
                                        .child(theme::clean_input(input))
                                })),
                        )
                    })
                    // Live rendered preview
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::c(SOFT))
                                    .child("Command Preview"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .p_2p5()
                                    .rounded_lg()
                                    .bg(theme::c(CANVAS))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .whitespace_normal()
                                    .overflow_hidden()
                                    .font_family(theme::mono_font())
                                    .text_xs()
                                    .text_color(theme::c(FG))
                                    .child(preview),
                            ),
                    )
                    // Multi-host selector
                    .when(multi, |d| {
                        let mut all_targets: Vec<(String, String, String, bool)> = self
                            .hosts
                            .iter()
                            .map(|h| {
                                (
                                    h.id.clone(),
                                    h.label.clone(),
                                    format!("{}@{}:{}", h.username, h.address, h.port),
                                    false,
                                )
                            })
                            .collect();
                        for c in &self.ssh_config_hosts {
                            all_targets.push((
                                format!("sshcfg:{}", c.alias),
                                c.alias.clone(),
                                format!(
                                    "{}@{}:{}",
                                    c.user.as_deref().unwrap_or("root"),
                                    c.hostname,
                                    c.port
                                ),
                                true,
                            ));
                        }
                        let all_ids: Vec<String> =
                            all_targets.iter().map(|t| t.0.clone()).collect();
                        let all_selected = !all_ids.is_empty()
                            && all_ids.iter().all(|id| m.selected_host_ids.contains(id));

                        d.child(
                            div()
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
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::c(SOFT))
                                                .child(format!(
                                                    "Target SSH Hosts ({selected_count} selected)"
                                                )),
                                        )
                                        .when(!all_ids.is_empty(), |d| {
                                            let ids_toggle = all_ids.clone();
                                            d.child(
                                                Button::new("sn-toggle-all-hosts")
                                                    .hd_outline()
                                                    .hd_compact()
                                                    .label(if all_selected {
                                                        "Clear All"
                                                    } else {
                                                        "Select All"
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Some(ActiveModal::SnippetRun(
                                                            ref mut sr,
                                                        )) = this.modal
                                                        {
                                                            if all_selected {
                                                                sr.selected_host_ids.clear();
                                                            } else {
                                                                sr.selected_host_ids =
                                                                    ids_toggle.iter().cloned().collect();
                                                            }
                                                        }
                                                        cx.notify();
                                                    })),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .id("sn-hosts-pick-list")
                                        .max_h(px(170.))
                                        .min_h_0()
                                        .overflow_y_scroll()
                                        .on_scroll(|_, _, cx| cx.stop_propagation())
                                        .rounded_lg()
                                        .bg(theme::c(CANVAS))
                                        .border_1()
                                        .border_color(theme::c(LINE))
                                        .p_1p5()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .when(all_targets.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .px_3()
                                                    .py_3()
                                                    .text_xs()
                                                    .text_color(theme::c(MUTED))
                                                    .child("No SSH hosts found in Vault or ~/.ssh/config."),
                                            )
                                        })
                                        .children(all_targets.into_iter().map(
                                            |(id, label, endpoint, is_cfg)| {
                                                let checked = m.selected_host_ids.contains(&id);
                                                let id_click = id.clone();
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "sn-host-{id}"
                                                    )))
                                                    .px_2p5()
                                                    .py_1p5()
                                                    .rounded_md()
                                                    .cursor_pointer()
                                                    .bg(if checked {
                                                        theme::hsla(ACCENT).opacity(0.14)
                                                    } else {
                                                        theme::hsla(CANVAS)
                                                    })
                                                    .hover(|s| s.bg(theme::c(CHROME)))
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Some(ActiveModal::SnippetRun(
                                                            ref mut sr,
                                                        )) = this.modal
                                                            && !sr
                                                                .selected_host_ids
                                                                .remove(&id_click)
                                                        {
                                                            sr.selected_host_ids
                                                                .insert(id_click.clone());
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_row()
                                                            .items_center()
                                                            .gap_2()
                                                            .min_w_0()
                                                            .child(
                                                                div()
                                                                    .w(px(14.))
                                                                    .h(px(14.))
                                                                    .rounded_sm()
                                                                    .border_1()
                                                                    .border_color(theme::c(
                                                                        if checked {
                                                                            ACCENT
                                                                        } else {
                                                                            LINE
                                                                        },
                                                                    ))
                                                                    .bg(if checked {
                                                                        theme::c(ACCENT)
                                                                    } else {
                                                                        theme::c(CHROME)
                                                                    })
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .when(checked, |d| {
                                                                        d.child(theme::icon(
                                                                            IconName::Check,
                                                                            10.0,
                                                                            CANVAS,
                                                                        ))
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(theme::c(FG))
                                                                    .truncate()
                                                                    .child(label),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_family(theme::mono_font())
                                                                    .text_color(theme::c(
                                                                        if is_cfg {
                                                                            INFO_SOFT
                                                                        } else {
                                                                            MUTED
                                                                        },
                                                                    ))
                                                                    .truncate()
                                                                    .child(endpoint),
                                                            ),
                                                    )
                                            },
                                        )),
                                ),
                        )
                    })
                    // Multi-host results
                    .when(!m.results.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::c(SOFT))
                                        .child(format!("Execution Results ({})", m.results.len())),
                                )
                                .children(m.results.iter().map(|r| {
                                    let ok = r.error.is_none() && r.exit_code == Some(0);
                                    let badge = if let Some(ref e) = r.error {
                                        format!("ERR: {e}")
                                    } else {
                                        format!("exit {}", r.exit_code.unwrap_or(0))
                                    };
                                    let combined = if r.stderr.is_empty() {
                                        r.stdout.trim_end().to_string()
                                    } else if r.stdout.is_empty() {
                                        r.stderr.trim_end().to_string()
                                    } else {
                                        format!(
                                            "{}\n--- stderr ---\n{}",
                                            r.stdout.trim_end(),
                                            r.stderr.trim_end()
                                        )
                                    };
                                    let combined_empty = combined.is_empty();
                                    let copy_out = combined.clone();

                                    div()
                                        .p_2p5()
                                        .rounded_lg()
                                        .bg(theme::c(CANVAS))
                                        .border_1()
                                        .border_color(theme::c(if ok { OK } else { DANGER }))
                                        .flex()
                                        .flex_col()
                                        .gap_1p5()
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
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme::c(FG))
                                                        .truncate()
                                                        .child(r.host_label.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_row()
                                                        .items_center()
                                                        .flex_shrink_0()
                                                        .gap_1p5()
                                                        .child(
                                                            div()
                                                                .max_w(px(260.))
                                                                .px_1p5()
                                                                .py_0p5()
                                                                .rounded_sm()
                                                                .bg(theme::hsla(if ok {
                                                                    OK
                                                                } else {
                                                                    DANGER
                                                                })
                                                                .opacity(0.18))
                                                                .text_xs()
                                                                .font_family(theme::mono_font())
                                                                .text_color(theme::c(if ok {
                                                                    OK_SOFT
                                                                } else {
                                                                    DANGER_SOFT
                                                                }))
                                                                .truncate()
                                                                .child(badge),
                                                        )
                                                        .when(!copy_out.is_empty(), |d| {
                                                            d.child(
                                                                Button::new(SharedString::from(
                                                                    format!(
                                                                        "sn-res-cp-{}",
                                                                        r.host_id
                                                                    ),
                                                                ))
                                                                .ghost()
                                                                .hd_icon()
                                                                .icon(Icon::new(IconName::Copy))
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        let text = copy_out.clone();
                                                                        std::thread::spawn(move || {
                                                                            let _ = write_clipboard_text(text);
                                                                        });
                                                                        this.banner_info = Some(
                                                                            "Host output copied."
                                                                                .into(),
                                                                        );
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .when(!combined_empty, |d| {
                                            d.child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "sn-res-out-{}",
                                                        r.host_id
                                                    )))
                                                    .w_full()
                                                    .min_w_0()
                                                    .max_h(px(220.))
                                                    .overflow_y_scroll()
                                                    .on_scroll(|_, _, cx| cx.stop_propagation())
                                                    .p_2()
                                                    .rounded_md()
                                                    .bg(theme::c(CHROME))
                                                    .whitespace_normal()
                                                    .font_family(theme::mono_font())
                                                    .text_xs()
                                                    .text_color(theme::c(SOFT))
                                                    .child(combined),
                                            )
                                        })
                                        .when(combined_empty && r.error.is_none(), |d| {
                                            d.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::c(FAINT))
                                                    .child("(no output)"),
                                            )
                                        })
                                })),
                        )
                    }),
            )
            // Footer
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
                        Button::new("sn-run-cancel")
                            .hd_outline()
                            .hd()
                            .label("Close")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            })),
                    )
                    .child(if multi {
                        Button::new("sn-run-multi-go")
                            .primary()
                            .hd()
                            .icon(Icon::new(IconName::Play))
                            .label(if running {
                                "Running…".into()
                            } else {
                                format!("Run on {selected_count} Host(s)")
                            })
                            .disabled(running || selected_count == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.execute_snippet_modal_multi_host(cx);
                            }))
                    } else {
                        Button::new("sn-run-term-go")
                            .primary()
                            .hd()
                            .icon(Icon::new(IconName::Play))
                            .label("Run in Terminal")
                            .disabled(!has_terminal)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.execute_snippet_modal_active_terminal(cx);
                            }))
                    }),
            )
    }

    pub fn render_snippets_view(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let has_terminal = !self.tabs.is_empty();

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
                        IconName::Code,
                        "Command Snippets",
                        "Reusable shell templates with {{var:default}} prompts and multi-host execution.",
                    ))
                    .child(
                        Button::new("new-snippet-btn")
                            .primary()
                            .hd()
                            .icon(Icon::new(IconName::Plus))
                            .label("New Snippet")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_snippet_form(window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("snippets-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .p_6()
                    .child(if self.snippets.is_empty() {
                        theme::empty_state(
                            IconName::Code,
                            "No snippets saved yet",
                            "Store frequently used shell commands (with optional {{var}} placeholders) and run them in one click or across multiple hosts.",
                        )
                        .child(
                            div().mt_2().child(
                                Button::new("empty-new-snippet")
                                    .primary()
                                    .small()
                                    .icon(Icon::new(IconName::Plus))
                                    .label("New Snippet")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_snippet_form(window, cx);
                                    })),
                            ),
                        )
                        .into_any_element()
                    } else {
                        div()
                            .grid()
                            .grid_cols(2)
                            .gap_3()
                            .w_full()
                            .children(self.snippets.iter().map(|sn| {
                                let label_run = sn.label.clone();
                                let label_multi = sn.label.clone();
                                let cmd_run = sn.command.clone();
                                let cmd_multi = sn.command.clone();
                                let cmd_copy = sn.command.clone();
                                let del_id = sn.id.clone();
                                let var_count = extract_snippet_variables(&sn.command).len();

                                div()
                                    .w_full()
                                    .min_w_0()
                                    .p_4()
                                    .rounded_xl()
                                    .bg(theme::c(SURFACE))
                                    .border_1()
                                    .border_color(theme::c(LINE))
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
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_2()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(theme::c(FG))
                                                            .truncate()
                                                            .child(sn.label.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded_sm()
                                                            .bg(theme::c(CHROME))
                                                            .text_xs()
                                                            .text_color(theme::c(ACCENT_SOFT))
                                                            .flex_shrink_0()
                                                            .child(sn.category.clone()),
                                                    )
                                                    .when(var_count > 0, |d| {
                                                        d.child(
                                                            div()
                                                                .px_1p5()
                                                                .py_0p5()
                                                                .rounded_sm()
                                                                .bg(theme::hsla(ACCENT)
                                                                    .opacity(0.14))
                                                                .font_family(theme::mono_font())
                                                                .text_xs()
                                                                .text_color(theme::c(ACCENT_SOFT))
                                                                .flex_shrink_0()
                                                                .child(format!(
                                                                    "{{{{{var_count}}}}}"
                                                                )),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .flex_shrink_0()
                                                    .gap_1p5()
                                                    .when(has_terminal || var_count > 0, |d| {
                                                        d.child(
                                                            Button::new(SharedString::from(
                                                                format!("run-sn-{}", sn.id),
                                                            ))
                                                            .primary()
                                                            .hd_icon()
                                                            .icon(Icon::new(IconName::Play))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.trigger_snippet_run(
                                                                        label_run.clone(),
                                                                        cmd_run.clone(),
                                                                        false,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .child(
                                                        Button::new(SharedString::from(format!(
                                                            "multi-sn-{}",
                                                            sn.id
                                                        )))
                                                        .hd_surface()
                                                        .hd_compact()
                                                        .icon(Icon::new(IconName::Server))
                                                        .label("Multi")
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.trigger_snippet_run(
                                                                    label_multi.clone(),
                                                                    cmd_multi.clone(),
                                                                    true,
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                    )
                                                    .child(
                                                        Button::new(SharedString::from(format!(
                                                            "cp-sn-{}",
                                                            sn.id
                                                        )))
                                                        .hd_outline()
                                                        .hd_icon()
                                                        .icon(Icon::new(IconName::Copy))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let text = cmd_copy.clone();
                                                                std::thread::spawn(move || {
                                                                    let _ =
                                                                        write_clipboard_text(text);
                                                                });
                                                                this.banner_info =
                                                                    Some("Snippet copied.".into());
                                                                cx.notify();
                                                            },
                                                        )),
                                                    )
                                                    .child(
                                                        Button::new(SharedString::from(format!(
                                                            "del-sn-{}",
                                                            sn.id
                                                        )))
                                                        .hd_outline()
                                                        .hd_icon()
                                                        .icon(Icon::new(IconName::Trash))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let _ = this
                                                                    .core
                                                                    .db
                                                                    .delete_snippet(&del_id);
                                                                this.refresh_vault(cx);
                                                            },
                                                        )),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .px_2p5()
                                            .py_2()
                                            .rounded_md()
                                            .bg(theme::c(CHROME))
                                            .text_xs()
                                            .font_family(theme::mono_font())
                                            .text_color(theme::c(SOFT))
                                            .truncate()
                                            .child(sn.command.clone()),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
    }
}
