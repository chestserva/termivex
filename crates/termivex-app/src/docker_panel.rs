//! Integrated Docker & Podman side panel beside any connected SSH terminal tab.
//! Lists containers over an independent SSH exec channel, streams live logs,
//! confirms start/stop/restart actions, and emits `DockerExecRequest` to open
//! container shells in a new terminal tab.

use crate::theme::{
    self, ACCENT, ACCENT_SOFT, CANVAS, CHROME, DANGER, DANGER_SOFT, FAINT, FG, HdButtonExt as _,
    INFO_SOFT, LINE, LINE_SUBTLE, MUTED, OK, OK_SOFT, SOFT, SURFACE, WARN, WARN_SOFT,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::InputState;
use gpui_kit::component::{Disableable as _, Icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;
use termivex_core::CoreState;
use termivex_core::clipboard_manager::write_clipboard_text;
use termivex_core::docker::{
    ContainerInfo, ContainerRuntime, DETECT_CONTAINER_RUNTIME_CMD, DockerAction, DockerPanelError,
    build_action_cmd, build_logs_cmd, classify_docker_error, parse_containers_json,
    parse_runtime_detection, strip_ansi_codes,
};

const MAX_LOG_LINES: usize = 800;

#[derive(Debug, Clone)]
pub struct DockerExecRequest {
    pub source_session_id: String,
    pub host_label: String,
    pub runtime: ContainerRuntime,
    pub container_id: String,
    pub container_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContainerFilter {
    All,
    Running,
    Stopped,
}

struct LiveLogState {
    container_id: String,
    container_name: String,
    lines: VecDeque<String>,
    partial_line: String,
    streaming: bool,
    stop_tx: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Drop for LiveLogState {
    fn drop(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
    }
}

pub struct DockerPanelView {
    core: Arc<CoreState>,
    rt: tokio::runtime::Handle,
    session_id: String,
    host_label: String,
    runtime: Option<ContainerRuntime>,
    containers: Vec<ContainerInfo>,
    filter: ContainerFilter,
    search_input: Entity<InputState>,
    loading: bool,
    busy_action: bool,
    error: Option<DockerPanelError>,
    notice: Option<String>,
    /// Inline confirmation: `(container_id, container_name, action)`
    pending_confirm: Option<(String, String, DockerAction)>,
    live_logs: Option<LiveLogState>,
}

impl EventEmitter<DockerExecRequest> for DockerPanelView {}

impl DockerPanelView {
    pub fn new(
        core: Arc<CoreState>,
        rt: tokio::runtime::Handle,
        session_id: String,
        host_label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter containers or images..."));
        Self {
            core,
            rt,
            session_id,
            host_label,
            runtime: None,
            containers: Vec::new(),
            filter: ContainerFilter::All,
            search_input,
            loading: false,
            busy_action: false,
            error: None,
            notice: None,
            pending_confirm: None,
            live_logs: None,
        }
    }

    pub fn set_session(&mut self, session_id: String, host_label: String) {
        if self.session_id != session_id {
            self.stop_logs_internal();
            self.session_id = session_id;
            self.host_label = host_label;
            self.runtime = None;
            self.containers.clear();
            self.error = None;
            self.pending_confirm = None;
        }
    }

    pub fn stop_logs(&mut self, cx: &mut Context<Self>) {
        self.stop_logs_internal();
        cx.notify();
    }

    fn stop_logs_internal(&mut self) {
        if let Some(mut logs) = self.live_logs.take()
            && let Some(tx) = logs.stop_tx.take()
        {
            let _ = tx.send(());
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.session_id.is_empty() {
            self.error = Some(DockerPanelError::CommandFailed(
                "Connect to an SSH session first to inspect containers.".into(),
            ));
            cx.notify();
            return;
        }

        self.loading = true;
        self.error = None;
        self.notice = None;
        cx.notify();

        let core = self.core.clone();
        let rt = self.rt.clone();
        let sid = self.session_id.clone();
        let cached_runtime = self.runtime;

        cx.spawn(async move |this, cx| {
            let outcome = rt
                .spawn(async move {
                    let runtime = match cached_runtime {
                        Some(r) => r,
                        None => {
                            let det = core
                                .ssh
                                .exec_on_session(
                                    &sid,
                                    DETECT_CONTAINER_RUNTIME_CMD,
                                    Duration::from_secs(6),
                                )
                                .await
                                .map_err(|e| DockerPanelError::CommandFailed(e.to_string()))?;
                            parse_runtime_detection(&det.stdout)
                                .ok_or(DockerPanelError::NotInstalled)?
                        }
                    };

                    let ps = core
                        .ssh
                        .exec_on_session(
                            &sid,
                            runtime.list_containers_cmd(),
                            Duration::from_secs(10),
                        )
                        .await
                        .map_err(|e| DockerPanelError::CommandFailed(e.to_string()))?;

                    if ps.exit_code != Some(0) {
                        let err_text = if ps.stderr.trim().is_empty() {
                            &ps.stdout
                        } else {
                            &ps.stderr
                        };
                        return Err(classify_docker_error(runtime, err_text));
                    }

                    let containers = parse_containers_json(&ps.stdout)
                        .map_err(|e| DockerPanelError::CommandFailed(e.to_string()))?;
                    Ok::<(ContainerRuntime, Vec<ContainerInfo>), DockerPanelError>((
                        runtime, containers,
                    ))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match outcome {
                    Ok(Ok((rt_kind, list))) => {
                        this.runtime = Some(rt_kind);
                        this.containers = list;
                        this.error = None;
                    }
                    Ok(Err(err)) => {
                        this.error = Some(err);
                    }
                    Err(e) => {
                        this.error = Some(DockerPanelError::CommandFailed(e.to_string()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn run_confirmed_action(
        &mut self,
        container_id: String,
        container_name: String,
        action: DockerAction,
        cx: &mut Context<Self>,
    ) {
        let Some(runtime) = self.runtime else {
            return;
        };
        let cmd = match build_action_cmd(runtime, action, &container_id) {
            Ok(c) => c,
            Err(e) => {
                self.error = Some(DockerPanelError::CommandFailed(e.to_string()));
                cx.notify();
                return;
            }
        };

        self.pending_confirm = None;
        self.busy_action = true;
        self.notice = Some(format!("Running {} on {container_name}…", action.verb()));
        cx.notify();

        let core = self.core.clone();
        let rt = self.rt.clone();
        let sid = self.session_id.clone();

        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    core.ssh
                        .exec_on_session(&sid, &cmd, Duration::from_secs(20))
                        .await
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.busy_action = false;
                match res {
                    Ok(Ok(out)) if out.exit_code == Some(0) => {
                        this.notice =
                            Some(format!("{} succeeded on {container_name}.", action.label()));
                        this.refresh(cx);
                    }
                    Ok(Ok(out)) => {
                        let detail = if out.stderr.trim().is_empty() {
                            &out.stdout
                        } else {
                            &out.stderr
                        };
                        this.error = Some(classify_docker_error(runtime, detail));
                        this.notice = None;
                    }
                    Ok(Err(e)) => {
                        this.error = Some(DockerPanelError::CommandFailed(e.to_string()));
                        this.notice = None;
                    }
                    Err(e) => {
                        this.error = Some(DockerPanelError::CommandFailed(e.to_string()));
                        this.notice = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_log_stream(
        &mut self,
        container_id: String,
        container_name: String,
        cx: &mut Context<Self>,
    ) {
        let Some(runtime) = self.runtime else {
            return;
        };
        let cmd = match build_logs_cmd(runtime, &container_id, 200) {
            Ok(c) => c,
            Err(e) => {
                self.error = Some(DockerPanelError::CommandFailed(e.to_string()));
                cx.notify();
                return;
            }
        };

        self.stop_logs_internal();
        self.live_logs = Some(LiveLogState {
            container_id: container_id.clone(),
            container_name: container_name.clone(),
            lines: VecDeque::with_capacity(256),
            partial_line: String::new(),
            streaming: true,
            stop_tx: None,
        });
        cx.notify();

        let core = self.core.clone();
        let rt = self.rt.clone();
        let sid = self.session_id.clone();

        cx.spawn(async move |this, cx| {
            let open_res = rt
                .spawn(async move { core.ssh.spawn_streaming_exec(&sid, &cmd).await })
                .await;

            let (mut rx, stop_tx) = match open_res {
                Ok(Ok(pair)) => pair,
                Ok(Err(e)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.error = Some(DockerPanelError::CommandFailed(e.to_string()));
                        this.live_logs = None;
                        cx.notify();
                    });
                    return;
                }
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        this.error = Some(DockerPanelError::CommandFailed(e.to_string()));
                        this.live_logs = None;
                        cx.notify();
                    });
                    return;
                }
            };

            let registered = this
                .update(cx, |this, _| {
                    if let Some(ref mut logs) = this.live_logs
                        && logs.container_id == container_id
                    {
                        logs.stop_tx = Some(stop_tx);
                        true
                    } else {
                        let _ = stop_tx.send(());
                        false
                    }
                })
                .unwrap_or(false);

            if !registered {
                return;
            }

            while let Some(chunk) = rx.recv().await {
                let clean = strip_ansi_codes(&chunk);
                let keep_going = this
                    .update(cx, |this, cx| {
                        let Some(ref mut logs) = this.live_logs else {
                            return false;
                        };
                        if logs.container_id != container_id {
                            return false;
                        }
                        logs.partial_line.push_str(&clean);
                        while let Some(pos) = logs.partial_line.find('\n') {
                            let line = logs.partial_line[..pos].to_string();
                            logs.partial_line.drain(..=pos);
                            if logs.lines.len() >= MAX_LOG_LINES {
                                logs.lines.pop_front();
                            }
                            logs.lines.push_back(line);
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }

            let _ = this.update(cx, |this, cx| {
                if let Some(ref mut logs) = this.live_logs
                    && logs.container_id == container_id
                {
                    if !logs.partial_line.is_empty() {
                        let rem = std::mem::take(&mut logs.partial_line);
                        if logs.lines.len() >= MAX_LOG_LINES {
                            logs.lines.pop_front();
                        }
                        logs.lines.push_back(rem);
                    }
                    logs.streaming = false;
                    logs.stop_tx = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl Render for DockerPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search_input.read(cx).value().trim().to_lowercase();
        let running_count = self.containers.iter().filter(|c| c.is_running()).count();
        let total_count = self.containers.len();
        let filter = self.filter;
        let runtime_label = self
            .runtime
            .map(|r| r.display_name())
            .unwrap_or("Containers");
        let busy = self.loading || self.busy_action;

        let filtered: Vec<ContainerInfo> = self
            .containers
            .iter()
            .filter(|c| match filter {
                ContainerFilter::All => true,
                ContainerFilter::Running => c.is_running(),
                ContainerFilter::Stopped => !c.is_running(),
            })
            .filter(|c| {
                query.is_empty()
                    || c.name.to_lowercase().contains(&query)
                    || c.image.to_lowercase().contains(&query)
                    || c.short_id.to_lowercase().contains(&query)
                    || c.ports.to_lowercase().contains(&query)
            })
            .cloned()
            .collect();

        let active_log_cid = self.live_logs.as_ref().map(|l| l.container_id.clone());
        let radii = gpui_kit::component::window_corner_radii(window, cx);

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::c(CHROME))
            .rounded_br(radii.bottom_right)
            .border_l_1()
            .border_color(theme::c(LINE_SUBTLE))
            .overflow_hidden()
            // Panel Header
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3p5()
                    .py_2p5()
                    .border_b_1()
                    .border_color(theme::c(LINE))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(theme::icon(IconName::Box, 15.0, ACCENT_SOFT))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::c(FG))
                                            .child(runtime_label),
                                    )
                                    .child(div().text_xs().text_color(theme::c(MUTED)).child(
                                        format!("{running_count} running · {total_count} total"),
                                    )),
                            ),
                    )
                    .child(
                        Button::new("docker-refresh-btn")
                            .hd_outline()
                            .hd_compact()
                            .disabled(busy)
                            .icon(Icon::new(IconName::RefreshCw))
                            .label(if self.loading {
                                "Loading…"
                            } else {
                                "Refresh"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh(cx);
                            })),
                    ),
            )
            // Search & Standard Segmented Filter
            .child(
                div()
                    .px_3()
                    .py_2p5()
                    .border_b_1()
                    .border_color(theme::c(LINE_SUBTLE))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(theme::search_input(&self.search_input))
                    .child(
                        div()
                            .w_full()
                            .p_0p5()
                            .rounded_lg()
                            .bg(theme::c(CANVAS))
                            .border_1()
                            .border_color(theme::c(LINE))
                            .flex()
                            .flex_row()
                            .gap_0p5()
                            .children(
                                [
                                    (ContainerFilter::All, "All", "dock-f-all"),
                                    (ContainerFilter::Running, "Running", "dock-f-run"),
                                    (ContainerFilter::Stopped, "Stopped", "dock-f-stop"),
                                ]
                                .into_iter()
                                .map(|(f_val, lbl, id)| {
                                    let selected = filter == f_val;
                                    div().flex_1().child(
                                        Button::new(id)
                                            .with_variant(if selected {
                                                gpui_kit::component::button::ButtonVariant::Primary
                                            } else {
                                                gpui_kit::component::button::ButtonVariant::Ghost
                                            })
                                            .hd_compact()
                                            .w_full()
                                            .label(lbl)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.filter = f_val;
                                                cx.notify();
                                            })),
                                    )
                                }),
                            ),
                    ),
            )
            // Inline Confirmation Bar for Start / Stop / Restart
            .when_some(self.pending_confirm.clone(), |d, (cid, cname, action)| {
                let is_destructive = matches!(action, DockerAction::Stop | DockerAction::Restart);
                d.child(
                    div()
                        .mx_3()
                        .mt_2p5()
                        .p_2p5()
                        .rounded_lg()
                        .bg(theme::hsla(WARN).opacity(0.16))
                        .border_1()
                        .border_color(theme::c(WARN))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1p5()
                                .child(theme::icon(IconName::TriangleAlert, 13.0, WARN_SOFT))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::c(FG))
                                        .child(format!(
                                            "Confirm {} container \"{cname}\"?",
                                            action.label()
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .justify_end()
                                .gap_1p5()
                                .child(
                                    Button::new("dock-confirm-cancel")
                                        .hd_outline()
                                        .hd_compact()
                                        .label("Cancel")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.pending_confirm = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("dock-confirm-go")
                                        .with_variant(if is_destructive {
                                            gpui_kit::component::button::ButtonVariant::Danger
                                        } else {
                                            gpui_kit::component::button::ButtonVariant::Primary
                                        })
                                        .hd_compact()
                                        .label(action.label())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.run_confirmed_action(
                                                cid.clone(),
                                                cname.clone(),
                                                action,
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
            // Notice / Error banner
            .when_some(self.notice.clone(), |d, msg| {
                d.child(
                    div()
                        .mx_3()
                        .mt_2()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(theme::hsla(OK).opacity(0.14))
                        .border_1()
                        .border_color(theme::c(OK))
                        .text_xs()
                        .text_color(theme::c(OK_SOFT))
                        .child(msg),
                )
            })
            .when_some(self.error.clone(), |d, err| {
                let is_perm = matches!(err, DockerPanelError::PermissionDenied { .. });
                d.child(
                    div()
                        .mx_3()
                        .mt_2p5()
                        .p_3()
                        .rounded_lg()
                        .bg(theme::hsla(DANGER).opacity(0.14))
                        .border_1()
                        .border_color(theme::c(DANGER))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::c(DANGER_SOFT))
                                .child(err.user_message()),
                        )
                        .when(is_perm, |d| {
                            d.child(
                                Button::new("dock-copy-usermod")
                                    .hd_surface()
                                    .hd_compact()
                                    .icon(Icon::new(IconName::Copy))
                                    .label("Copy `sudo usermod -aG docker $USER`")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let cmd = "sudo usermod -aG docker $USER".to_string();
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            cmd.clone(),
                                        ));
                                        std::thread::spawn(move || {
                                            let _ = write_clipboard_text(cmd);
                                        });
                                        this.notice = Some("Copied command to clipboard.".into());
                                        cx.notify();
                                    })),
                            )
                        }),
                )
            })
            // Scrollable Container List
            .child(
                div()
                    .id("docker-container-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .on_scroll(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when(
                        filtered.is_empty() && !self.loading && self.error.is_none(),
                        |d| {
                            d.child(
                                div()
                                    .py_8()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_1p5()
                                    .child(theme::icon(IconName::Box, 22.0, FAINT))
                                    .child(div().text_xs().text_color(theme::c(MUTED)).child(
                                        if total_count == 0 {
                                            "No containers found on this host."
                                        } else {
                                            "No containers match your filter."
                                        },
                                    )),
                            )
                        },
                    )
                    .children(filtered.into_iter().map(|c| {
                        let running = c.is_running();
                        let dot_color = match c.state.as_str() {
                            "running" => OK,
                            "paused" | "restarting" => WARN,
                            _ => MUTED,
                        };
                        let logs_active = active_log_cid.as_deref() == Some(c.id.as_str());
                        let cid_logs = c.id.clone();
                        let cname_logs = c.name.clone();
                        let cid_exec = c.id.clone();
                        let cname_exec = c.name.clone();
                        let cid_act1 = c.id.clone();
                        let cname_act1 = c.name.clone();
                        let cid_act2 = c.id.clone();
                        let cname_act2 = c.name.clone();
                        let cid_start = c.id.clone();
                        let cname_start = c.name.clone();

                        div()
                            .p_2p5()
                            .rounded_lg()
                            .bg(theme::c(SURFACE))
                            .border_1()
                            .border_color(theme::c(if logs_active { ACCENT } else { LINE }))
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            // Name + state dot + short ID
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
                                            .gap_1p5()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .w(px(7.))
                                                    .h(px(7.))
                                                    .rounded_full()
                                                    .flex_shrink_0()
                                                    .bg(theme::c(dot_color)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(FG))
                                                    .truncate()
                                                    .child(c.name.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(theme::mono_font())
                                            .text_xs()
                                            .text_color(theme::c(FAINT))
                                            .flex_shrink_0()
                                            .child(c.short_id.clone()),
                                    ),
                            )
                            // Image + status
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(theme::mono_font())
                                    .text_color(theme::c(INFO_SOFT))
                                    .truncate()
                                    .child(c.image.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .truncate()
                                    .child(if c.ports.is_empty() {
                                        c.status.clone()
                                    } else {
                                        format!("{} · {}", c.status, c.ports)
                                    }),
                            )
                            // Action buttons
                            .child(
                                div()
                                    .pt_1()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "dock-logs-{}",
                                            c.short_id
                                        )))
                                        .with_variant(if logs_active {
                                            gpui_kit::component::button::ButtonVariant::Primary
                                        } else {
                                            gpui_kit::component::button::ButtonVariant::Secondary
                                        })
                                        .when(!logs_active, |b| {
                                            b.border_1().border_color(theme::c(theme::LINE_STRONG))
                                        })
                                        .hd_compact()
                                        .icon(Icon::new(IconName::ScrollText))
                                        .label("Logs")
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                if this
                                                    .live_logs
                                                    .as_ref()
                                                    .is_some_and(|l| l.container_id == cid_logs)
                                                {
                                                    this.stop_logs(cx);
                                                } else {
                                                    this.start_log_stream(
                                                        cid_logs.clone(),
                                                        cname_logs.clone(),
                                                        cx,
                                                    );
                                                }
                                            }),
                                        ),
                                    )
                                    .when(running, |d| {
                                        d.child(
                                            Button::new(SharedString::from(format!(
                                                "dock-exec-{}",
                                                c.short_id
                                            )))
                                            .hd_surface()
                                            .hd_compact()
                                            .icon(Icon::new(IconName::Terminal))
                                            .label("Exec")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(rt_kind) = this.runtime {
                                                    cx.emit(DockerExecRequest {
                                                        source_session_id: this.session_id.clone(),
                                                        host_label: this.host_label.clone(),
                                                        runtime: rt_kind,
                                                        container_id: cid_exec.clone(),
                                                        container_name: cname_exec.clone(),
                                                    });
                                                }
                                            })),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "dock-restart-{}",
                                                c.short_id
                                            )))
                                            .hd_outline()
                                            .hd_compact()
                                            .disabled(busy)
                                            .label("Restart")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.pending_confirm = Some((
                                                    cid_act1.clone(),
                                                    cname_act1.clone(),
                                                    DockerAction::Restart,
                                                ));
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "dock-stop-{}",
                                                c.short_id
                                            )))
                                            .hd_outline()
                                            .hd_compact()
                                            .disabled(busy)
                                            .label("Stop")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.pending_confirm = Some((
                                                    cid_act2.clone(),
                                                    cname_act2.clone(),
                                                    DockerAction::Stop,
                                                ));
                                                cx.notify();
                                            })),
                                        )
                                    })
                                    .when(!running, |d| {
                                        d.child(
                                            Button::new(SharedString::from(format!(
                                                "dock-start-{}",
                                                c.short_id
                                            )))
                                            .primary()
                                            .hd_compact()
                                            .disabled(busy)
                                            .label("Start")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.pending_confirm = Some((
                                                    cid_start.clone(),
                                                    cname_start.clone(),
                                                    DockerAction::Start,
                                                ));
                                                cx.notify();
                                            })),
                                        )
                                    }),
                            )
                    })),
            )
            // Live Container Log Drawer (when Logs clicked)
            .when_some(self.live_logs.as_ref(), |d, logs| {
                let title = logs.container_name.clone();
                let streaming = logs.streaming;
                let lines: Vec<String> = logs.lines.iter().cloned().collect();
                d.child(
                    div()
                        .h(px(260.))
                        .flex_shrink_0()
                        .border_t_1()
                        .border_color(theme::c(LINE))
                        .bg(theme::c(CANVAS))
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px_3()
                                .py_1p5()
                                .bg(theme::c(CHROME))
                                .border_b_1()
                                .border_color(theme::c(LINE_SUBTLE))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1p5()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .w(px(6.))
                                                .h(px(6.))
                                                .rounded_full()
                                                .bg(theme::c(if streaming { OK } else { MUTED })),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::c(FG))
                                                .truncate()
                                                .child(format!("Logs: {title}")),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            Button::new("dock-logs-clear")
                                                .hd_outline()
                                                .hd_compact()
                                                .label("Clear")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(ref mut l) = this.live_logs {
                                                        l.lines.clear();
                                                    }
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("dock-logs-close")
                                                .ghost()
                                                .hd_icon()
                                                .icon(Icon::new(IconName::X))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.stop_logs(cx);
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id("docker-logs-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .on_scroll(|_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .p_2p5()
                                .font_family(theme::mono_font())
                                .text_xs()
                                .text_color(theme::c(SOFT))
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .when(lines.is_empty(), |d| {
                                    d.child(div().text_color(theme::c(FAINT)).child(if streaming {
                                        "Streaming logs…"
                                    } else {
                                        "No log output."
                                    }))
                                })
                                .children(lines.into_iter().map(|line| div().child(line))),
                        ),
                )
            })
    }
}
