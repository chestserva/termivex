#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_models;
mod assets;
mod files_panel;
mod terminal_view;
mod theme;
mod views;

use app_models::{
    ActiveModal, AuthPromptModal, NavSection, ReconnectSignal, SftpUiState, TabKind, TabStatus,
    UnsavedCloseModal, UpdaterUiState, VaultTransferMode, WorkspaceTab,
};
use assets::TermivexAssets;
use files_panel::FilesPanelView;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::InputState;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::{Icon, Sizable as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::sync::Arc;
use std::time::Duration;
use terminal_view::TerminalView;
use termivex_core::db::{
    HostGroup, HostSummary, KnownHostRecord, PortForwardRule, ProjectRecord, SnippetRecord,
    SshKeyRecord,
};
use termivex_core::events::{AuthInputPrompt, CoreEvent};
use termivex_core::forward_manager::PortForwardStatus;
use termivex_core::pty_manager::{SshConfigHost, parse_user_ssh_config};
use termivex_core::reconnect::{BackoffSchedule, WakeDetector};
use termivex_core::{CoreState, sftp_manager};
use termivex_updater::{
    GitHubUpdater, InstallOutcome, ReleaseInfo, UpdateCheckResult, cleanup_stale_update_files,
    install_and_relaunch,
};
use uuid::Uuid;

pub struct TermivexApp {
    pub core: Arc<CoreState>,
    pub rt: tokio::runtime::Handle,

    // Navigation & tabs
    pub active_section: NavSection,
    pub sidebar_collapsed: bool,
    pub tabs: Vec<WorkspaceTab>,
    pub active_tab_id: Option<String>,

    // Vault data
    pub groups: Vec<HostGroup>,
    pub hosts: Vec<HostSummary>,
    pub ssh_config_hosts: Vec<SshConfigHost>,
    pub ssh_keys: Vec<SshKeyRecord>,
    pub known_hosts: Vec<KnownHostRecord>,
    pub port_forwards: Vec<PortForwardRule>,
    pub forward_statuses: Vec<PortForwardStatus>,
    pub snippets: Vec<SnippetRecord>,
    pub projects: Vec<ProjectRecord>,

    // View states
    pub selected_group_id: Option<String>,
    pub host_search_input: Entity<InputState>,
    pub sftp_ui: SftpUiState,
    pub modal: Option<ActiveModal>,
    pub pending_auth_prompt: Option<AuthInputPrompt>,
    pub updater_state: UpdaterUiState,
    pub banner_error: Option<String>,
    pub banner_info: Option<String>,
    _keystroke_sub: Subscription,
}

impl TermivexApp {
    fn new(
        core: Arc<CoreState>,
        rt: tokio::runtime::Handle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let host_search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search hosts, tags, or type `ssh user@host`...")
        });
        let sftp_new_dir =
            cx.new(|cx| InputState::new(window, cx).placeholder("New remote folder name..."));
        let sftp_host_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search saved & ~/.ssh/config hosts...")
        });
        let local_listing =
            sftp_manager::list_local_dir(None).unwrap_or(sftp_manager::DirListResponse {
                current_path: sftp_manager::get_default_local_dir(),
                entries: Vec::new(),
            });

        let app_weak = cx.entity().downgrade();
        let keystroke_sub = cx.intercept_keystrokes(move |event, window, cx| {
            let ks = &event.keystroke;
            let ctrl = ks.modifiers.control;
            let shift = ks.modifiers.shift;
            let cmd = ks.modifiers.platform;

            let Some(app) = app_weak.upgrade() else {
                return;
            };

            if ks.key.eq_ignore_ascii_case("escape") {
                let handled = app.update(cx, |this, cx| {
                    if this.modal.is_some() {
                        this.close_modal(cx);
                        return true;
                    }
                    if this.banner_error.is_some() || this.banner_info.is_some() {
                        this.banner_error = None;
                        this.banner_info = None;
                        cx.notify();
                        return true;
                    }
                    false
                });
                if handled {
                    cx.stop_propagation();
                }
                return;
            }

            // Global shortcuts (don't fire while a modal is open)
            let modal_open = app.read(cx).modal.is_some();
            if modal_open {
                return;
            }

            if (ctrl && shift && ks.key.eq_ignore_ascii_case("t"))
                || (cmd && !shift && ks.key.eq_ignore_ascii_case("t"))
            {
                app.update(cx, |this, cx| {
                    this.open_local_shell_tab(None, None, None, window, cx);
                });
                cx.stop_propagation();
            } else if (ctrl && shift && ks.key.eq_ignore_ascii_case("w"))
                || (cmd && !shift && ks.key.eq_ignore_ascii_case("w"))
            {
                let active_tid = app.read(cx).active_tab_id.clone();
                if let Some(tid) = active_tid {
                    app.update(cx, |this, cx| {
                        this.request_close_tab(tid, cx);
                    });
                    cx.stop_propagation();
                }
            } else if (ctrl && shift && ks.key.eq_ignore_ascii_case("b"))
                || (cmd && !shift && ks.key.eq_ignore_ascii_case("b"))
            {
                let in_vault = app.read(cx).active_tab_id.is_none();
                if in_vault {
                    app.update(cx, |this, cx| {
                        this.sidebar_collapsed = !this.sidebar_collapsed;
                        cx.notify();
                    });
                    cx.stop_propagation();
                }
            }
        });

        let mut app = Self {
            core,
            rt,
            active_section: NavSection::Hosts,
            sidebar_collapsed: false,
            tabs: Vec::new(),
            active_tab_id: None,
            groups: Vec::new(),
            hosts: Vec::new(),
            ssh_config_hosts: Vec::new(),
            ssh_keys: Vec::new(),
            known_hosts: Vec::new(),
            port_forwards: Vec::new(),
            forward_statuses: Vec::new(),
            snippets: Vec::new(),
            projects: Vec::new(),
            selected_group_id: None,
            host_search_input,
            sftp_ui: SftpUiState {
                local_path: local_listing.current_path,
                local_entries: local_listing.entries,
                selected_local: None,
                selected_host_id: None,
                sftp_id: None,
                remote_path: "/".into(),
                remote_entries: Vec::new(),
                selected_remote: None,
                busy: false,
                status: None,
                new_dir_input: sftp_new_dir,
                host_search_input: sftp_host_search,
            },
            modal: None,
            pending_auth_prompt: None,
            updater_state: UpdaterUiState::Idle,
            banner_error: None,
            banner_info: None,
            _keystroke_sub: keystroke_sub,
        };

        cleanup_stale_update_files();
        app.refresh_vault(cx);
        app.start_event_loop(cx);
        app.start_wake_monitor();
        app.start_status_poller(cx);
        app.check_github_updates(cx);
        app
    }

    /// Cross-platform system wake-from-sleep monitor (wall-clock jump detection).
    /// Immediately probes active SSH sessions upon wake so dead sockets trigger fast reconnect.
    fn start_wake_monitor(&self) {
        let core = self.core.clone();
        self.rt.spawn(async move {
            let mut detector = WakeDetector::default_monitor();
            let interval = detector.tick_interval();
            loop {
                tokio::time::sleep(interval).await;
                if detector.check_now() {
                    core.events.emit(CoreEvent::SystemWake);
                    core.ssh.probe_active_sessions().await;
                }
            }
        });
    }

    /// Safely close any active modal (also rejecting pending SSH host key / auth prompts so handshakes don't hang).
    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
        match self.modal.take() {
            Some(ActiveModal::HostKeyVerify(prompt)) => {
                self.core.host_keys.resolve(
                    &prompt.request_id,
                    termivex_core::events::HostKeyDecision::Reject,
                );
            }
            Some(ActiveModal::AuthPrompt(ap)) => {
                self.core.auth_prompts.resolve(&ap.prompt.request_id, None);
            }
            _ => {}
        }
        cx.notify();
    }

    pub fn refresh_vault(&mut self, cx: &mut Context<Self>) {
        match (
            self.core.db.list_groups(),
            self.core.db.list_host_summaries(),
            self.core.db.list_ssh_keys(),
            self.core.db.list_known_hosts(),
            self.core.db.list_port_forwards(),
            self.core.db.list_snippets(),
            self.core.db.list_projects(),
        ) {
            (Ok(g), Ok(h), Ok(k), Ok(kh), Ok(pf), Ok(sn), Ok(pr)) => {
                self.groups = g;
                self.hosts = h;
                self.ssh_keys = k;
                self.known_hosts = kh;
                self.port_forwards = pf;
                self.snippets = sn;
                self.projects = pr;
                self.ssh_config_hosts = parse_user_ssh_config().unwrap_or_default();
                self.forward_statuses = self.core.forward.list_statuses();
                if self.sftp_ui.selected_host_id.is_none() {
                    self.sftp_ui.selected_host_id = self.hosts.first().map(|x| x.id.clone());
                }
            }
            _ => {
                self.banner_error = Some("Failed to load Vault database.".into());
            }
        }
        cx.notify();
    }

    fn start_event_loop(&self, cx: &mut Context<Self>) {
        let mut rx = self.core.events.subscribe();
        cx.spawn(async move |this, cx| {
            loop {
                match rx.recv().await {
                    Ok(event) => {
                        let res = this.update(cx, |this, cx| {
                            this.handle_core_event(event, cx);
                        });
                        if res.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        })
        .detach();
    }

    fn start_status_poller(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let res = this.update(cx, |this, cx| {
                    let statuses = this.core.forward.list_statuses();
                    if statuses.len() != this.forward_statuses.len() || !statuses.is_empty() {
                        this.forward_statuses = statuses;
                        cx.notify();
                    }
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn check_github_updates(&mut self, cx: &mut Context<Self>) {
        self.updater_state = UpdaterUiState::Checking;
        cx.notify();
        let rt = self.rt.clone();
        let current = env!("CARGO_PKG_VERSION").to_string();

        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    let mut updater = GitHubUpdater::for_termivex();
                    updater.check_for_update(&current).await
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(UpdateCheckResult::UpdateAvailable(rel))) => {
                        this.updater_state = UpdaterUiState::Available(rel);
                    }
                    Ok(Ok(UpdateCheckResult::UpToDate)) => {
                        this.updater_state = UpdaterUiState::Idle;
                    }
                    _ => {
                        // Offline or no public release yet: stay quiet
                        this.updater_state = UpdaterUiState::Idle;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn install_release_update(&mut self, release: ReleaseInfo, cx: &mut Context<Self>) {
        self.updater_state = UpdaterUiState::Downloading {
            release: release.clone(),
            progress_pct: 0,
            downloaded_bytes: 0,
            total_bytes: 0,
        };
        cx.notify();
        let rt = self.rt.clone();
        let rel_clone = release.clone();
        let dest = termivex_core::default_app_data_dir().join("updates");
        let (prog_tx, mut prog_rx) = tokio::sync::watch::channel((0u64, 0u64));

        // Stream live download progress into GPUI state
        let rel_for_prog = release.clone();
        cx.spawn(async move |this, cx| {
            let mut last_pct: u8 = 0;
            while prog_rx.changed().await.is_ok() {
                let (done, total) = *prog_rx.borrow();
                let pct = done
                    .saturating_mul(100)
                    .checked_div(total)
                    .unwrap_or(0)
                    .min(100) as u8;
                if pct != last_pct || done == total {
                    last_pct = pct;
                    let rel = rel_for_prog.clone();
                    let still_downloading = this
                        .update(cx, |this, cx| {
                            if matches!(this.updater_state, UpdaterUiState::Downloading { .. }) {
                                this.updater_state = UpdaterUiState::Downloading {
                                    release: rel,
                                    progress_pct: pct,
                                    downloaded_bytes: done,
                                    total_bytes: total,
                                };
                                cx.notify();
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false);
                    if !still_downloading {
                        break;
                    }
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let dl_res = rt
                .spawn(async move {
                    let updater = GitHubUpdater::for_termivex();
                    updater
                        .download_and_verify(&rel_clone, &dest, move |done, total| {
                            let _ = prog_tx.send((done, total));
                        })
                        .await
                })
                .await;

            let archive_path = match dl_res {
                Ok(Ok(path)) => path,
                Ok(Err(e)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.updater_state = UpdaterUiState::Error(e.to_string());
                        cx.notify();
                    });
                    return;
                }
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        this.updater_state = UpdaterUiState::Error(e.to_string());
                        cx.notify();
                    });
                    return;
                }
            };

            let rel_for_install = release.clone();
            let _ = this.update(cx, |this, cx| {
                this.updater_state = UpdaterUiState::Installing {
                    release: rel_for_install,
                };
                cx.notify();
            });

            let install_res = rt
                .spawn_blocking(move || install_and_relaunch(&archive_path))
                .await;

            let _ = this.update(cx, |this, cx| match install_res {
                Ok(Ok(InstallOutcome::ReplacedAndRelaunched { .. })) => {
                    cx.quit();
                }
                Ok(Ok(InstallOutcome::ManualInstallRequired {
                    archive_path,
                    command_hint,
                })) => {
                    this.updater_state = UpdaterUiState::Downloaded {
                        release,
                        file_path: archive_path.to_string_lossy().to_string(),
                        command_hint,
                    };
                    cx.notify();
                }
                Ok(Err(e)) => {
                    this.updater_state = UpdaterUiState::Error(e.to_string());
                    cx.notify();
                }
                Err(e) => {
                    this.updater_state = UpdaterUiState::Error(e.to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn handle_core_event(&mut self, event: CoreEvent, cx: &mut Context<Self>) {
        match event {
            CoreEvent::TerminalOutput(payload) => {
                if let Some(tab) = self
                    .tabs
                    .iter_mut()
                    .find(|t| t.session_id.as_deref() == Some(&payload.session_id))
                {
                    let new_cwd = tab
                        .terminal
                        .update(cx, |term, cx| term.feed_bytes(&payload.raw_bytes, cx));
                    if let Some(cwd) = new_cwd {
                        tab.cwd = Some(cwd.clone());
                        if tab.files_open {
                            tab.files_panel
                                .update(cx, |fp, cx| fp.set_live_cwd(cwd, cx));
                        }
                    }
                }
            }
            CoreEvent::TerminalExit(payload) => {
                let matching_tab = self
                    .tabs
                    .iter()
                    .find(|t| t.session_id.as_deref() == Some(&payload.session_id))
                    .map(|t| (t.id.clone(), t.kind.clone()));

                if let Some((tid, kind)) = matching_tab {
                    let should_reconnect = payload.unexpected_disconnect
                        && match &kind {
                            TabKind::Ssh { host_id } => {
                                if host_id.starts_with("sshcfg:") {
                                    true
                                } else {
                                    self.core
                                        .db
                                        .get_host(host_id)
                                        .map(|h| h.auto_reconnect)
                                        .unwrap_or(true)
                                }
                            }
                            TabKind::SshConfig { .. } => true,
                            TabKind::Local { .. } => false,
                        };

                    if should_reconnect {
                        self.start_tab_reconnect(tid, cx);
                    } else {
                        self.request_close_tab(tid, cx);
                    }
                }
                cx.notify();
            }
            CoreEvent::SessionNotice(payload) => {
                if let Some(tab) = self
                    .tabs
                    .iter_mut()
                    .find(|t| t.session_id.as_deref() == Some(&payload.session_id))
                {
                    if !tab.mux_notice_shown {
                        tab.mux_notice_shown = true;
                        self.banner_info = Some(payload.message);
                    }
                } else {
                    self.banner_info = Some(payload.message);
                }
                cx.notify();
            }
            CoreEvent::FilesChanged(payload) => {
                if let Some(tab) = self
                    .tabs
                    .iter()
                    .find(|t| t.session_id.as_deref() == Some(&payload.session_id))
                    && tab.files_open
                {
                    tab.files_panel.update(cx, |fp, cx| fp.refresh_context(cx));
                }
            }
            CoreEvent::HostKeyPrompt(prompt) => {
                self.modal = Some(ActiveModal::HostKeyVerify(prompt));
                cx.notify();
            }
            CoreEvent::AuthInputPrompt(prompt) => {
                self.pending_auth_prompt = Some(prompt);
                cx.notify();
            }
            CoreEvent::SystemWake => {}
        }
    }

    pub fn open_local_shell_tab(
        &mut self,
        shell_type: Option<String>,
        cwd: Option<String>,
        title_override: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell_label = shell_type.clone().unwrap_or_else(|| {
            if cfg!(windows) {
                "powershell".into()
            } else {
                "system".into()
            }
        });
        let tab_id = Uuid::new_v4().to_string();
        let terminal =
            cx.new(|cx| TerminalView::new(self.core.clone(), self.rt.clone(), window, cx));
        let files_panel = cx.new(|cx| {
            FilesPanelView::new(
                self.core.clone(),
                self.rt.clone(),
                String::new(),
                None,
                window,
                cx,
            )
        });

        match self.core.pty.spawn_local_shell(
            self.core.events.clone(),
            shell_type,
            cwd.clone(),
            100,
            30,
        ) {
            Ok(session_id) => {
                terminal.update(cx, |t, cx| {
                    t.set_session_id(session_id.clone(), cx);
                    t.focus(window, cx);
                });
                files_panel.update(cx, |fp, _| fp.set_session(session_id.clone(), None));
                let title = title_override.unwrap_or_else(|| {
                    if cfg!(windows) {
                        shell_label.clone()
                    } else {
                        "Terminal".into()
                    }
                });
                let subtitle = cwd.clone().unwrap_or_else(|| shell_label.clone());
                self.tabs.push(WorkspaceTab {
                    id: tab_id.clone(),
                    session_id: Some(session_id),
                    title,
                    subtitle,
                    kind: TabKind::Local { shell: shell_label },
                    status: TabStatus::Connected,
                    cwd,
                    files_open: false,
                    mux_notice_shown: false,
                    reconnect_tx: None,
                    terminal,
                    files_panel,
                });
                self.active_tab_id = Some(tab_id);
                cx.notify();
            }
            Err(e) => {
                self.banner_error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    pub fn connect_ssh_host_tab(
        &mut self,
        host_id: String,
        title: String,
        subtitle: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab_id = Uuid::new_v4().to_string();
        let terminal =
            cx.new(|cx| TerminalView::new(self.core.clone(), self.rt.clone(), window, cx));
        let files_panel = cx.new(|cx| {
            FilesPanelView::new(
                self.core.clone(),
                self.rt.clone(),
                String::new(),
                Some(host_id.clone()),
                window,
                cx,
            )
        });

        terminal.update(cx, |t, cx| {
            t.feed_status_line(
                &format!("\x1b[38;5;209m● Connecting to {title} ({subtitle})...\x1b[0m\r\n"),
                cx,
            );
            t.focus(window, cx);
        });

        self.tabs.push(WorkspaceTab {
            id: tab_id.clone(),
            session_id: None,
            title,
            subtitle,
            kind: TabKind::Ssh {
                host_id: host_id.clone(),
            },
            status: TabStatus::Connecting,
            cwd: None,
            files_open: false,
            mux_notice_shown: false,
            reconnect_tx: None,
            terminal: terminal.clone(),
            files_panel: files_panel.clone(),
        });
        self.active_tab_id = Some(tab_id.clone());
        cx.notify();

        let core = self.core.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    core.ssh
                        .connect_ssh_session_with_prompter(
                            core.events.clone(),
                            core.db.clone(),
                            core.host_key_verifier(),
                            core.auth_prompter(),
                            &host_id,
                            100,
                            30,
                            None,
                        )
                        .await
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == tab_id) {
                    match res {
                        Ok(Ok(sid)) => {
                            tab.session_id = Some(sid.clone());
                            tab.status = TabStatus::Connected;
                            let hid = match &tab.kind {
                                TabKind::Ssh { host_id } => Some(host_id.clone()),
                                _ => None,
                            };
                            tab.terminal
                                .update(cx, |t, cx| t.set_session_id(sid.clone(), cx));
                            tab.files_panel.update(cx, |fp, _| fp.set_session(sid, hid));
                        }
                        Ok(Err(e)) => {
                            let msg = e.to_string();
                            tab.status = TabStatus::Error(msg.clone());
                            tab.terminal.update(cx, |t, cx| {
                                t.feed_status_line(
                                    &format!("\r\n\x1b[31m✗ Connection failed: {msg}\x1b[0m\r\n"),
                                    cx,
                                );
                            });
                        }
                        Err(e) => {
                            tab.status = TabStatus::Error(e.to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn connect_ssh_config_tab(
        &mut self,
        alias: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let host_id = format!("sshcfg:{alias}");
        self.connect_ssh_host_tab(host_id, alias.clone(), "~/.ssh/config".into(), window, cx);
    }

    pub fn cancel_tab_reconnect(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            if let Some(tx) = tab.reconnect_tx.take() {
                let _ = tx.send(Some(ReconnectSignal::Cancel));
            }
            tab.status = TabStatus::Disconnected;
            tab.terminal.update(cx, |t, cx| {
                t.feed_status_line(
                    "\r\n\x1b[38;5;245m● Auto-reconnect cancelled\x1b[0m\r\n",
                    cx,
                );
            });
            cx.notify();
        }
    }

    pub fn trigger_tab_retry_now(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            if let Some(ref tx) = tab.reconnect_tx {
                let _ = tx.send(Some(ReconnectSignal::RetryNow));
            } else {
                self.start_tab_reconnect(tab_id.to_string(), cx);
            }
        }
    }

    pub fn start_tab_reconnect(&mut self, tab_id: String, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
            return;
        };
        let host_id = match &tab.kind {
            TabKind::Ssh { host_id } => host_id.clone(),
            TabKind::SshConfig { alias } => format!("sshcfg:{alias}"),
            TabKind::Local { .. } => return,
        };

        if let Some(prev_tx) = tab.reconnect_tx.take() {
            let _ = prev_tx.send(Some(ReconnectSignal::Cancel));
        }

        let (ctrl_tx, mut ctrl_rx) = tokio::sync::watch::channel::<Option<ReconnectSignal>>(None);
        tab.reconnect_tx = Some(ctrl_tx);
        tab.session_id = None;
        tab.status = TabStatus::Reconnecting {
            attempt: 1,
            retry_in_secs: None,
            last_error: None,
        };
        tab.terminal.update(cx, |t, cx| {
            t.feed_status_line(
                "\r\n\x1b[38;5;209m● Connection lost — reconnecting (scrollback preserved)...\x1b[0m\r\n",
                cx,
            );
        });
        cx.notify();

        let core = self.core.clone();
        let rt = self.rt.clone();

        cx.spawn(async move |this, cx| {
            let mut backoff = BackoffSchedule::default();

            loop {
                let (attempt, delay) = backoff.next_delay();

                let grid_opt = this
                    .update(cx, |this, cx| {
                        let tab = this.tabs.iter_mut().find(|t| t.id == tab_id)?;
                        if matches!(tab.status, TabStatus::Disconnected) {
                            return None;
                        }
                        let last_err = match &tab.status {
                            TabStatus::Reconnecting { last_error, .. } => last_error.clone(),
                            _ => None,
                        };
                        tab.status = TabStatus::Reconnecting {
                            attempt,
                            retry_in_secs: None,
                            last_error: last_err,
                        };
                        cx.notify();
                        Some(tab.terminal.read(cx).current_grid_size())
                    })
                    .ok()
                    .flatten();

                let Some((cols, rows)) = grid_opt else {
                    break;
                };

                if matches!(*ctrl_rx.borrow(), Some(ReconnectSignal::Cancel)) {
                    break;
                }

                let core_c = core.clone();
                let host_c = host_id.clone();
                let attempt_res = rt
                    .spawn(async move {
                        core_c
                            .ssh
                            .connect_ssh_session_with_prompter(
                                core_c.events.clone(),
                                core_c.db.clone(),
                                core_c.host_key_verifier(),
                                core_c.auth_prompter(),
                                &host_c,
                                cols,
                                rows,
                                Some("\r\n\x1b[38;5;108m● Reconnected\x1b[0m\r\n".to_string()),
                            )
                            .await
                    })
                    .await;

                if matches!(*ctrl_rx.borrow(), Some(ReconnectSignal::Cancel)) {
                    if let Ok(Ok(sid)) = attempt_res {
                        let core_close = core.clone();
                        rt.spawn(async move {
                            let _ = core_close.close_terminal(&sid).await;
                        });
                    }
                    break;
                }

                match attempt_res {
                    Ok(Ok(new_sid)) => {
                        let _ = this.update(cx, |this, cx| {
                            if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == tab_id) {
                                tab.session_id = Some(new_sid.clone());
                                tab.status = TabStatus::Connected;
                                tab.reconnect_tx = None;
                                let hid = match &tab.kind {
                                    TabKind::Ssh { host_id } => Some(host_id.clone()),
                                    TabKind::SshConfig { alias } => Some(format!("sshcfg:{alias}")),
                                    TabKind::Local { .. } => None,
                                };
                                tab.terminal
                                    .update(cx, |t, cx| t.set_session_id(new_sid.clone(), cx));
                                tab.files_panel
                                    .update(cx, |fp, _| fp.set_session(new_sid, hid));
                                cx.notify();
                            }
                        });
                        break;
                    }
                    Ok(Err(e)) => {
                        let err_msg = e.to_string();
                        if err_msg.contains("Authentication cancelled by user") {
                            let _ = this.update(cx, |this, cx| {
                                if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == tab_id) {
                                    tab.status = TabStatus::Disconnected;
                                    tab.reconnect_tx = None;
                                    tab.terminal.update(cx, |t, cx| {
                                        t.feed_status_line(
                                            "\r\n\x1b[38;5;245m● Reconnect paused (authentication cancelled)\x1b[0m\r\n",
                                            cx,
                                        );
                                    });
                                    cx.notify();
                                }
                            });
                            break;
                        }

                        let total_secs = delay.as_secs().max(1);
                        let mut cancelled = false;
                        for rem in (1..=total_secs).rev() {
                            let still_alive = this
                                .update(cx, |this, cx| {
                                    if let Some(tab) =
                                        this.tabs.iter_mut().find(|t| t.id == tab_id)
                                    {
                                        tab.status = TabStatus::Reconnecting {
                                            attempt,
                                            retry_in_secs: Some(rem),
                                            last_error: Some(err_msg.clone()),
                                        };
                                        cx.notify();
                                        true
                                    } else {
                                        false
                                    }
                                })
                                .unwrap_or(false);
                            if !still_alive {
                                cancelled = true;
                                break;
                            }

                            let mut rx_tick = ctrl_rx.clone();
                            let wait_res = rt
                                .spawn(async move {
                                    tokio::select! {
                                        _ = tokio::time::sleep(Duration::from_secs(1)) => None,
                                        changed = rx_tick.changed() => {
                                            if changed.is_ok() {
                                                *rx_tick.borrow()
                                            } else {
                                                Some(ReconnectSignal::Cancel)
                                            }
                                        }
                                    }
                                })
                                .await
                                .ok()
                                .flatten();

                            match wait_res {
                                Some(ReconnectSignal::Cancel) => {
                                    cancelled = true;
                                    break;
                                }
                                Some(ReconnectSignal::RetryNow) => {
                                    let _ = ctrl_rx.borrow_and_update();
                                    break;
                                }
                                None => {}
                            }
                        }
                        if cancelled {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        })
        .detach();
    }

    pub fn request_close_tab(&mut self, tab_id: String, cx: &mut Context<Self>) {
        let dirty: Vec<String> = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .map(|t| t.files_panel.read(cx).dirty_file_paths(cx))
            .unwrap_or_default();

        if !dirty.is_empty() {
            self.modal = Some(ActiveModal::UnsavedClose(UnsavedCloseModal {
                target_tab_id: Some(tab_id),
                dirty_files: dirty,
            }));
            cx.notify();
            return;
        }
        self.force_close_tab(tab_id, cx);
    }

    pub fn force_close_tab(&mut self, tab_id: String, cx: &mut Context<Self>) {
        if let Some(pos) = self.tabs.iter().position(|t| t.id == tab_id) {
            let removed = self.tabs.remove(pos);
            if let Some(tx) = removed.reconnect_tx {
                let _ = tx.send(Some(ReconnectSignal::Cancel));
            }
            if let Some(sid) = removed.session_id {
                let core = self.core.clone();
                self.rt.spawn(async move {
                    let _ = core.close_terminal(&sid).await;
                });
            }
            if self.active_tab_id.as_deref() == Some(&tab_id) {
                self.active_tab_id = self
                    .tabs
                    .get(pos.saturating_sub(1))
                    .or_else(|| self.tabs.first())
                    .map(|t| t.id.clone());
            }
            cx.notify();
        }
    }

    pub fn save_all_dirty_files(
        &mut self,
        only_tab_id: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut all_ok = true;
        for tab in &self.tabs {
            if let Some(tid) = only_tab_id
                && tab.id != tid
            {
                continue;
            }
            let ok = tab
                .files_panel
                .update(cx, |fp, cx| fp.save_all_blocking(cx));
            if !ok {
                all_ok = false;
            }
        }
        all_ok
    }

    fn all_dirty_files(&self, cx: &App) -> Vec<String> {
        self.tabs
            .iter()
            .flat_map(|t| t.files_panel.read(cx).dirty_file_paths(cx))
            .collect()
    }

    fn render_sidebar(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let nav_items: [(NavSection, &str, IconName, Option<usize>); 6] = [
            (
                NavSection::Hosts,
                "Hosts",
                IconName::Server,
                Some(self.hosts.len() + self.ssh_config_hosts.len()),
            ),
            (
                NavSection::Projects,
                "Projects",
                IconName::FolderOpen,
                Some(self.projects.len()),
            ),
            (NavSection::Sftp, "SFTP", IconName::ArrowLeftRight, None),
            (
                NavSection::Keychain,
                "Keychain",
                IconName::KeyRound,
                Some(self.ssh_keys.len()),
            ),
            (
                NavSection::PortForward,
                "Tunnels",
                IconName::Network,
                Some(self.port_forwards.len()),
            ),
            (
                NavSection::Snippets,
                "Snippets",
                IconName::Code,
                Some(self.snippets.len()),
            ),
        ];

        let width = if self.sidebar_collapsed {
            px(54.)
        } else {
            px(204.)
        };

        let (upd_has_action, upd_is_idle, upd_status_text, upd_dot_color, upd_text_color) =
            match &self.updater_state {
                UpdaterUiState::Available(r) => (
                    true,
                    false,
                    format!("Update v{}", r.version),
                    theme::ACCENT,
                    theme::ACCENT_SOFT,
                ),
                UpdaterUiState::Downloading { progress_pct, .. } => (
                    true,
                    false,
                    format!("Downloading {progress_pct}%"),
                    theme::ACCENT,
                    theme::ACCENT_SOFT,
                ),
                UpdaterUiState::Installing { .. } => (
                    true,
                    false,
                    "Installing…".into(),
                    theme::ACCENT,
                    theme::ACCENT_SOFT,
                ),
                UpdaterUiState::Downloaded { release, .. } => (
                    true,
                    false,
                    format!("Install v{}", release.version),
                    theme::OK,
                    theme::OK_SOFT,
                ),
                UpdaterUiState::Checking => {
                    (false, false, "Checking…".into(), theme::MUTED, theme::MUTED)
                }
                UpdaterUiState::Error(_) => {
                    (false, true, "Retry".into(), theme::WARN, theme::WARN_SOFT)
                }
                UpdaterUiState::Idle => (false, true, "Check".into(), theme::OK, theme::MUTED),
            };

        div()
            .w(width)
            .flex_shrink_0()
            .h_full()
            .bg(theme::c(theme::CHROME))
            .border_r_1()
            .border_color(theme::c(theme::LINE_SUBTLE))
            .flex()
            .flex_col()
            .justify_between()
            .py_3()
            .px_2p5()
            // Top Nav items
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
                            .justify_between()
                            .px_2()
                            .pb_2()
                            .when(!self.sidebar_collapsed, |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::c(theme::FAINT))
                                        .child("WORKSPACE"),
                                )
                            })
                            .child(
                                Button::new("toggle-sidebar")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(if self.sidebar_collapsed {
                                        IconName::PanelLeftOpen
                                    } else {
                                        IconName::PanelLeftClose
                                    }))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sidebar_collapsed = !this.sidebar_collapsed;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .children(nav_items.into_iter().map(|(sec, label, icon_name, count)| {
                        let is_active = self.active_tab_id.is_none() && self.active_section == sec;
                        let icon_color = if is_active {
                            theme::ACCENT_SOFT
                        } else {
                            theme::MUTED
                        };
                        div()
                            .id(SharedString::from(format!("nav-{label}")))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px_2p5()
                            .py_2()
                            .rounded_lg()
                            .border_1()
                            .border_color(if is_active {
                                theme::c(theme::LINE)
                            } else {
                                theme::c(theme::CHROME)
                            })
                            .cursor_pointer()
                            .text_sm()
                            .font_weight(if is_active {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .bg(if is_active {
                                theme::c(theme::SURFACE)
                            } else {
                                theme::c(theme::CHROME)
                            })
                            .text_color(if is_active {
                                theme::c(theme::FG)
                            } else {
                                theme::c(theme::MUTED)
                            })
                            .hover(|d| {
                                d.bg(theme::c(theme::SURFACE))
                                    .text_color(theme::c(theme::FG))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.active_section = sec;
                                this.active_tab_id = None;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2p5()
                                    .child(theme::icon(icon_name, 15.0, icon_color))
                                    .when(!self.sidebar_collapsed, |d| d.child(label)),
                            )
                            .when(!self.sidebar_collapsed, |d| {
                                d.when_some(count.filter(|c| *c > 0), |d, c| {
                                    d.child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_md()
                                            .bg(theme::c(if is_active {
                                                theme::RAISED
                                            } else {
                                                theme::SURFACE
                                            }))
                                            .text_xs()
                                            .text_color(theme::c(if is_active {
                                                theme::SOFT
                                            } else {
                                                theme::FAINT
                                            }))
                                            .child(c.to_string()),
                                    )
                                })
                            })
                    })),
            )
            // Bottom Vault Backup/Restore + Sleek Version & Update Pill
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme::c(theme::LINE_SUBTLE))
                    .when(!self.sidebar_collapsed, |d| {
                        d.child(
                            div()
                                .px_2()
                                .pb_0p5()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::c(theme::FAINT))
                                .child("VAULT"),
                        )
                        .child(
                            div()
                                .id("vault-backup-row")
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px_2()
                                .py_1p5()
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::c(theme::SURFACE)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_vault_transfer_modal(
                                        VaultTransferMode::Export,
                                        window,
                                        cx,
                                    );
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(theme::icon(IconName::Upload, 13.0, theme::MUTED))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::c(theme::SOFT))
                                                .child("Backup Vault"),
                                        ),
                                )
                                .child(
                                    div()
                                        .font_family(theme::mono_font())
                                        .text_xs()
                                        .text_color(theme::c(theme::FAINT))
                                        .child(".tvex"),
                                ),
                        )
                        .child(
                            div()
                                .id("vault-restore-row")
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px_2()
                                .py_1p5()
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::c(theme::SURFACE)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_vault_transfer_modal(
                                        VaultTransferMode::Import,
                                        window,
                                        cx,
                                    );
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(theme::icon(IconName::Download, 13.0, theme::MUTED))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::c(theme::SOFT))
                                                .child("Restore Vault"),
                                        ),
                                )
                                .child(
                                    div()
                                        .font_family(theme::mono_font())
                                        .text_xs()
                                        .text_color(theme::c(theme::FAINT))
                                        .child(".tvex"),
                                ),
                        )
                        .child(
                            div()
                                .id("sidebar-version-update-pill")
                                .mt_1()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px_2p5()
                                .py_1p5()
                                .rounded_lg()
                                .cursor_pointer()
                                .bg(if upd_has_action {
                                    theme::hsla(theme::ACCENT).opacity(0.16)
                                } else {
                                    theme::hsla(theme::SURFACE)
                                })
                                .border_1()
                                .border_color(if upd_has_action {
                                    theme::c(theme::ACCENT)
                                } else {
                                    theme::c(theme::LINE_SUBTLE)
                                })
                                .hover(|s| {
                                    s.bg(if upd_has_action {
                                        theme::hsla(theme::ACCENT).opacity(0.24)
                                    } else {
                                        theme::hsla(theme::RAISED)
                                    })
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if upd_is_idle {
                                        this.check_github_updates(cx);
                                    }
                                    this.modal = Some(ActiveModal::UpdateDetails);
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .w(px(6.))
                                                .h(px(6.))
                                                .rounded_full()
                                                .bg(theme::c(upd_dot_color)),
                                        )
                                        .child(
                                            div()
                                                .font_family(theme::mono_font())
                                                .text_xs()
                                                .text_color(theme::c(theme::SOFT))
                                                .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .child(theme::icon(
                                            if upd_has_action {
                                                IconName::Download
                                            } else {
                                                IconName::RefreshCw
                                            },
                                            11.0,
                                            upd_text_color,
                                        ))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(if upd_has_action {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .text_color(theme::c(upd_text_color))
                                                .child(upd_status_text.clone()),
                                        ),
                                ),
                        )
                    })
                    .when(self.sidebar_collapsed, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new("collapsed-backup-btn")
                                        .ghost()
                                        .xsmall()
                                        .icon(Icon::new(IconName::Upload))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_vault_transfer_modal(
                                                VaultTransferMode::Export,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("collapsed-restore-btn")
                                        .ghost()
                                        .xsmall()
                                        .icon(Icon::new(IconName::Download))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_vault_transfer_modal(
                                                VaultTransferMode::Import,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    div()
                                        .id("collapsed-update-btn")
                                        .w(px(30.))
                                        .h(px(28.))
                                        .rounded_md()
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(if upd_has_action {
                                            theme::hsla(theme::ACCENT).opacity(0.20)
                                        } else {
                                            theme::hsla(theme::CHROME)
                                        })
                                        .border_1()
                                        .border_color(if upd_has_action {
                                            theme::c(theme::ACCENT)
                                        } else {
                                            theme::c(theme::LINE_SUBTLE)
                                        })
                                        .hover(|s| s.bg(theme::hsla(theme::RAISED)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if upd_is_idle {
                                                this.check_github_updates(cx);
                                            }
                                            this.modal = Some(ActiveModal::UpdateDetails);
                                            cx.notify();
                                        }))
                                        .child(theme::icon(
                                            if upd_has_action {
                                                IconName::Download
                                            } else {
                                                IconName::RefreshCw
                                            },
                                            13.0,
                                            upd_text_color,
                                        )),
                                ),
                        )
                    }),
            )
    }

    fn render_terminal_workspace(
        &self,
        tab_idx: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab = &self.tabs[tab_idx];
        let tab_id = tab.id.clone();
        let tab_id_files = tab.id.clone();
        let tab_id_proj = tab.id.clone();
        let files_open = tab.files_open;
        let term = tab.terminal.clone();
        let term_clear = tab.terminal.clone();
        let term_search = tab.terminal.clone();
        let term_paste = tab.terminal.clone();
        let files_panel = tab.files_panel.clone();
        let cwd_text = tab.cwd.clone();
        let status_color = match &tab.status {
            TabStatus::Connected => theme::OK,
            TabStatus::Connecting | TabStatus::Reconnecting { .. } => theme::WARN,
            TabStatus::Disconnected => theme::MUTED,
            TabStatus::Error(_) => theme::DANGER,
        };
        let is_ssh_tab = matches!(tab.kind, TabKind::Ssh { .. } | TabKind::SshConfig { .. });
        let can_manual_reconnect =
            is_ssh_tab && matches!(tab.status, TabStatus::Disconnected | TabStatus::Error(_));
        let reconnecting_info = match &tab.status {
            TabStatus::Reconnecting {
                attempt,
                retry_in_secs,
                last_error,
            } => Some((*attempt, *retry_in_secs, last_error.clone())),
            _ => None,
        };
        let tab_id_reconn = tab_id.clone();
        let tab_id_retry = tab_id.clone();
        let tab_id_cancel = tab_id.clone();

        div()
            .flex_1()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::c(theme::CANVAS))
            .overflow_hidden()
            // Terminal Workspace Action Bar
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .bg(theme::c(theme::CHROME))
                    .border_b_1()
                    .border_color(theme::c(theme::LINE_SUBTLE))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .w(px(8.))
                                    .h(px(8.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(theme::c(status_color)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(theme::FG))
                                    .flex_shrink_0()
                                    .child(tab.title.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(theme::mono_font())
                                    .text_color(theme::c(theme::MUTED))
                                    .truncate()
                                    .child(
                                        cwd_text.clone().unwrap_or_else(|| tab.subtitle.clone()),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .when(can_manual_reconnect, |d| {
                                d.child(
                                    Button::new(SharedString::from(format!(
                                        "ws-reconn-{tab_id_reconn}"
                                    )))
                                    .primary()
                                    .xsmall()
                                    .icon(Icon::new(IconName::RefreshCw))
                                    .label("Reconnect")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.start_tab_reconnect(tab_id_reconn.clone(), cx);
                                    })),
                                )
                            })
                            .child(
                                Button::new("ws-find")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::Search))
                                    .label("Find")
                                    .on_click(cx.listener(move |_, _, window, cx| {
                                        term_search.update(cx, |t, cx| t.toggle_search(window, cx));
                                    })),
                            )
                            .child(
                                Button::new("ws-paste")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::Clipboard))
                                    .label("Paste")
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        term_paste.update(cx, |t, cx| t.smart_paste(cx));
                                    })),
                            )
                            .child(
                                Button::new("ws-clear")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::Eraser))
                                    .label("Clear")
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        term_clear.update(cx, |t, cx| t.clear(cx));
                                    })),
                            )
                            .when(matches!(tab.kind, TabKind::Local { .. }), |d| {
                                d.child(
                                    Button::new("ws-save-project")
                                        .ghost()
                                        .xsmall()
                                        .icon(Icon::new(IconName::FolderPlus))
                                        .label("Save Project")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let cwd = this
                                                .tabs
                                                .iter()
                                                .find(|t| t.id == tab_id_proj)
                                                .and_then(|t| t.cwd.clone());
                                            this.open_project_form(None, cwd, window, cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new(SharedString::from(format!("ws-files-{tab_id}")))
                                    .with_variant(if files_open {
                                        gpui_kit::component::button::ButtonVariant::Primary
                                    } else {
                                        gpui_kit::component::button::ButtonVariant::Secondary
                                    })
                                    .xsmall()
                                    .icon(Icon::new(IconName::FolderOpen))
                                    .label("Files")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(t) =
                                            this.tabs.iter_mut().find(|t| t.id == tab_id_files)
                                        {
                                            t.files_open = !t.files_open;
                                            if t.files_open {
                                                t.files_panel
                                                    .update(cx, |fp, cx| fp.refresh_context(cx));
                                            }
                                            cx.notify();
                                        }
                                    })),
                            ),
                    ),
            )
            // Split Terminal + optional Files Panel, with non-blocking Reconnecting overlay
            .child(
                div()
                    .relative()
                    .flex_1()
                    .size_full()
                    .overflow_hidden()
                    .child(if files_open {
                        div()
                            .size_full()
                            .overflow_hidden()
                            .child(
                                h_resizable("term-files-split")
                                    .child(resizable_panel().child(term))
                                    .child(resizable_panel().size(px(420.)).child(files_panel)),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .size_full()
                            .overflow_hidden()
                            .child(term)
                            .into_any_element()
                    })
                    .when_some(reconnecting_info, |d, (attempt, retry_in, last_err)| {
                        let detail = match retry_in {
                            Some(secs) => format!("Retrying in {secs}s · scrollback preserved"),
                            None => "Connecting… · scrollback preserved".into(),
                        };
                        d.child(
                            div()
                                .id("reconnecting-overlay")
                                .absolute()
                                .top_3()
                                .right_4()
                                .w(px(340.))
                                .p_3()
                                .rounded_xl()
                                .bg(theme::c(theme::SURFACE))
                                .border_1()
                                .border_color(theme::c(theme::WARN))
                                .shadow_lg()
                                .flex()
                                .flex_col()
                                .gap_2()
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
                                                .child(
                                                    div()
                                                        .w(px(8.))
                                                        .h(px(8.))
                                                        .rounded_full()
                                                        .bg(theme::c(theme::WARN)),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme::c(theme::FG))
                                                        .child(format!(
                                                            "Reconnecting… (attempt {attempt})"
                                                        )),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::c(theme::MUTED))
                                        .child(detail),
                                )
                                .when_some(last_err, |d, err| {
                                    d.child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(theme::WARN_SOFT))
                                            .truncate()
                                            .child(err),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .justify_end()
                                        .gap_1p5()
                                        .child(
                                            Button::new("reconn-cancel-btn")
                                                .ghost()
                                                .xsmall()
                                                .label("Cancel")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.cancel_tab_reconnect(&tab_id_cancel, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("reconn-retry-btn")
                                                .primary()
                                                .xsmall()
                                                .icon(Icon::new(IconName::RefreshCw))
                                                .label("Retry Now")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.trigger_tab_retry_now(&tab_id_retry, cx);
                                                })),
                                        ),
                                ),
                        )
                    }),
            )
    }
}

impl Render for TermivexApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(prompt) = self.pending_auth_prompt.take() {
            let masked = prompt.masked;
            let input = cx.new(|cx| {
                let s = InputState::new(window, cx).placeholder(if masked {
                    "Enter passphrase or verification code..."
                } else {
                    "Enter response..."
                });
                if masked { s.masked(true) } else { s }
            });
            self.modal = Some(ActiveModal::AuthPrompt(AuthPromptModal { prompt, input }));
        }

        let active_tab_index = self
            .active_tab_id
            .as_ref()
            .and_then(|id| self.tabs.iter().position(|t| &t.id == id));

        let in_vault = active_tab_index.is_none();

        let title_bar = TitleBar::new()
            .h(px(44.))
            .px_3()
            .on_close_window(cx.listener(|this, _, window, cx| {
                let dirty = this.all_dirty_files(cx);
                if dirty.is_empty() {
                    window.remove_window();
                } else {
                    this.modal = Some(ActiveModal::UnsavedClose(UnsavedCloseModal {
                        target_tab_id: None,
                        dirty_files: dirty,
                    }));
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    // Home / Vault Tab
                    .child(
                        div()
                            .id("tab-vault-home")
                            .flex()
                            .flex_row()
                            .items_center()
                            .flex_shrink_0()
                            .h(px(28.))
                            .gap_2()
                            .px_3()
                            .rounded_lg()
                            .border_1()
                            .border_color(if in_vault {
                                theme::c(theme::LINE)
                            } else {
                                theme::c(theme::CHROME)
                            })
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .bg(if in_vault {
                                theme::c(theme::SURFACE)
                            } else {
                                theme::c(theme::CHROME)
                            })
                            .text_color(if in_vault {
                                theme::c(theme::FG)
                            } else {
                                theme::c(theme::MUTED)
                            })
                            .hover(|d| {
                                d.bg(theme::c(theme::SURFACE))
                                    .text_color(theme::c(theme::FG))
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_tab_id = None;
                                cx.notify();
                            }))
                            .child(
                                img("termivex/logo.png")
                                    .w(px(15.))
                                    .h(px(15.))
                                    .rounded(px(4.)),
                            )
                            .child("Termivex"),
                    )
                    // Open Terminal Tabs
                    .children(self.tabs.iter().map(|tab| {
                        let is_active = self.active_tab_id.as_deref() == Some(&tab.id);
                        let id_sel = tab.id.clone();
                        let id_close = tab.id.clone();
                        let dot_color = match &tab.status {
                            TabStatus::Connected => theme::OK,
                            TabStatus::Connecting | TabStatus::Reconnecting { .. } => theme::WARN,
                            TabStatus::Disconnected => theme::MUTED,
                            TabStatus::Error(_) => theme::DANGER,
                        };
                        let tab_icon = match tab.kind {
                            TabKind::Local { .. } => IconName::Terminal,
                            TabKind::Ssh { .. } | TabKind::SshConfig { .. } => IconName::Server,
                        };
                        div()
                            .id(SharedString::from(format!("top-tab-{}", tab.id)))
                            .flex()
                            .flex_row()
                            .items_center()
                            .flex_shrink_0()
                            .h(px(28.))
                            .max_w(px(190.))
                            .gap_1p5()
                            .px_2p5()
                            .rounded_lg()
                            .border_1()
                            .border_color(if is_active {
                                theme::c(theme::LINE)
                            } else {
                                theme::c(theme::CHROME)
                            })
                            .cursor_pointer()
                            .text_xs()
                            .bg(if is_active {
                                theme::c(theme::SURFACE)
                            } else {
                                theme::c(theme::CHROME)
                            })
                            .text_color(if is_active {
                                theme::c(theme::FG)
                            } else {
                                theme::c(theme::MUTED)
                            })
                            .hover(|d| d.bg(theme::c(theme::SURFACE)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.active_tab_id = Some(id_sel.clone());
                                if let Some(t) = this.tabs.iter().find(|x| x.id == id_sel) {
                                    let term = t.terminal.clone();
                                    term.update(cx, |tv, cx| tv.focus(window, cx));
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .w(px(6.))
                                    .h(px(6.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(theme::c(dot_color)),
                            )
                            .child(theme::icon(
                                tab_icon,
                                12.0,
                                if is_active { theme::SOFT } else { theme::MUTED },
                            ))
                            .child(div().truncate().child(tab.title.clone()))
                            .child(
                                div()
                                    .id(SharedString::from(format!("close-tab-{}", tab.id)))
                                    .pl_1()
                                    .flex()
                                    .items_center()
                                    .flex_shrink_0()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.request_close_tab(id_close.clone(), cx);
                                        cx.stop_propagation();
                                    }))
                                    .child(theme::icon(IconName::X, 11.0, theme::MUTED)),
                            )
                    }))
                    // Quick New Local Terminal "+" Button
                    .child(
                        Button::new("top-new-local-tab")
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(IconName::Plus))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_local_shell_tab(None, None, None, window, cx);
                            })),
                    ),
            );

        let main_body: AnyElement = if let Some(idx) = active_tab_index {
            self.render_terminal_workspace(idx, cx).into_any_element()
        } else {
            let content: AnyElement = match self.active_section {
                NavSection::Hosts => self.render_hosts_view(window, cx).into_any_element(),
                NavSection::Projects => self.render_projects_view(window, cx).into_any_element(),
                NavSection::Sftp => self.render_sftp_view(window, cx).into_any_element(),
                NavSection::Keychain => self.render_keychain_view(window, cx).into_any_element(),
                NavSection::PortForward => {
                    self.render_port_forward_view(window, cx).into_any_element()
                }
                NavSection::Snippets => self.render_snippets_view(window, cx).into_any_element(),
            };
            div()
                .flex_1()
                .flex()
                .flex_row()
                .size_full()
                .min_w_0()
                .overflow_hidden()
                .child(self.render_sidebar(window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_hidden()
                        .child(content),
                )
                .into_any_element()
        };

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .font_family(theme::ui_font())
            .bg(theme::c(theme::CHROME))
            .text_color(theme::c(theme::FG))
            .child(title_bar)
            // Global Error / Info Banner
            .when_some(self.banner_error.clone(), |d, err| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px_4()
                        .py_1p5()
                        .bg(theme::c(theme::DANGER_STRONG))
                        .text_xs()
                        .text_color(theme::c(theme::FG))
                        .child(err)
                        .child(
                            Button::new("dismiss-err")
                                .ghost()
                                .xsmall()
                                .label("Dismiss")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.banner_error = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when_some(self.banner_info.clone(), |d, info| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px_4()
                        .py_1p5()
                        .bg(theme::c(theme::SURFACE))
                        .border_b_1()
                        .border_color(theme::c(theme::OK))
                        .text_xs()
                        .text_color(theme::c(theme::OK_SOFT))
                        .child(info)
                        .child(
                            Button::new("dismiss-info")
                                .ghost()
                                .xsmall()
                                .label("Dismiss")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.banner_info = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(main_body)
            .children(self.render_active_modal(window, cx))
    }
}

fn main() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Failed to start Tokio runtime");
    let rt_handle = rt.handle().clone();

    let core = CoreState::open_default().expect("Failed to initialize Termivex Vault");

    gpui_kit::application()
        .with_assets(TermivexAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            theme::apply_termivex_theme(None, cx);

            let bounds = Bounds::centered(None, size(px(1360.), px(840.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: if cfg!(target_os = "linux") {
                    // Tiling WMs (Hyprland) may size windows narrower than 960px
                    None
                } else {
                    Some(size(px(960.), px(600.)))
                },
                ..TitleBar::window_options()
            };

            let core_clone = core.clone();
            let rt_clone = rt_handle.clone();
            gpui_kit::open_window(options, cx, |window, cx| {
                theme::apply_termivex_theme(Some(window), cx);
                cx.new(|cx| TermivexApp::new(core_clone, rt_clone, window, cx))
            })
            .expect("Failed to open Termivex window");
        });
}
