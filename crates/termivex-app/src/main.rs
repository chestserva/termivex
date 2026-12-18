#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_models;
mod assets;
mod docker_panel;
mod files_panel;
mod terminal_view;
mod theme;
mod views;

use app_models::{
    ActiveModal, AgentChatMessage, AgentChatThread, AgentDrawerState, AgentsSubTab,
    AuthPromptModal, ConfirmBroadcastModal, ConfirmRecordingModal, HostFormModal, NavSection,
    PaneServerStatus, ReconnectSignal, SftpUiState, SplitHostPickerModal, TabKind, TabStatus,
    TerminalPane, UnsavedCloseModal, UpdaterUiState, VaultTransferMode, WorkspaceTab,
};
use assets::TermivexAssets;
use docker_panel::{DockerExecRequest, DockerPanelView};
use files_panel::FilesPanelView;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::{Icon, Sizable as _, TitleBar, window_corner_radii};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use terminal_view::TerminalView;
use termivex_core::agent::chat::{AgentEffortLevel, AgentPermissionMode};
use termivex_core::agent::{
    AcpRegistryAgent, AgentAccessLevel, AgentApprovalDecision, AgentApprovalPrompt,
    AgentSessionInfo, ENV_AGENT_TOKEN, ENV_BROKER_ADDR, HubDetectionReport,
    start_broker_rpc_server,
};
use termivex_core::cli_ipc::{
    CLI_USAGE, CliCommand, IpcAction, SshUriTarget, parse_cli_args, register_ssh_url_handler,
    start_ipc_server, try_send_ipc_to_running_instance,
};
use termivex_core::db::{
    AgentAuditRecord, CustomAgentRecord, HostGroup, HostSummary, KnownHostRecord, PortForwardRule,
    ProjectRecord, SnippetRecord, SshKeyRecord,
};
use termivex_core::events::{AuthInputPrompt, CoreEvent};
use termivex_core::forward_manager::PortForwardStatus;
use termivex_core::pane_tree::{
    BroadcastState, FocusStep, PaneNode, RemoveLeafOutcome, SplitAxis, has_production_tag,
};
use termivex_core::pty_manager::{SshConfigHost, parse_user_ssh_config};
use termivex_core::reconnect::{BackoffSchedule, WakeDetector};
use termivex_core::recording::{
    RecordingMeta, SessionRecorder, detect_asciinema_cli, format_recording_timer, list_recordings,
    parse_cast_events,
};
use termivex_core::server_status::{
    DEFAULT_STATUS_POLL_SECS, LINUX_STATUS_PROBE_CMD, StatusProbeResult, clamp_poll_secs,
    format_bytes_compact, format_uptime_compact, parse_linux_status_output,
};
use termivex_core::ssh_agent::{AgentStatus, probe_agent_status};
use termivex_core::sync::SyncBackendKind;
use termivex_core::{CoreState, sftp_manager};
use termivex_updater::{
    GitHubUpdater, InstallOutcome, ReleaseInfo, UpdateCheckResult, cleanup_stale_update_files,
    install_and_relaunch,
};
use theme::HdButtonExt as _;
use uuid::Uuid;
use views::agent_drawer::{
    DEFAULT_AGENT_DRAWER_WIDTH, MAX_AGENT_DRAWER_WIDTH, MIN_AGENT_DRAWER_WIDTH,
    SETTING_AGENT_DRAWER_WIDTH, SETTING_DEFAULT_AGENT_HARNESS, SETTING_DEFAULT_AGENT_PERMISSION,
};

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
    pub recordings: Vec<RecordingMeta>,
    pub asciinema_version: Option<String>,

    // View states
    pub selected_group_id: Option<String>,
    pub host_search_input: Entity<InputState>,
    pub sftp_ui: SftpUiState,
    pub modal: Option<ActiveModal>,
    pub pending_auth_prompt: Option<AuthInputPrompt>,
    pub pending_agent_approvals: VecDeque<AgentApprovalPrompt>,
    pub pending_ipc_actions: Vec<IpcAction>,
    pub broker_endpoint: Option<PathBuf>,
    pub agent_sessions: Vec<AgentSessionInfo>,
    pub agent_audit_entries: Vec<AgentAuditRecord>,
    pub custom_agents: Vec<CustomAgentRecord>,
    pub agents_sub_tab: AgentsSubTab,
    pub agent_hub_report: HubDetectionReport,
    pub agent_hub_scanning: bool,
    pub acp_registry_agents: Vec<AcpRegistryAgent>,
    pub acp_registry_loading: bool,
    pub acp_registry_error: Option<String>,
    pub acp_registry_search: Entity<InputState>,
    pub install_watch_tabs: HashSet<String>,
    pub agent_bulk_tag_input: Entity<InputState>,
    pub agent_bulk_level: AgentAccessLevel,
    pub tab_agent_sessions: HashMap<String, String>,
    pub agent_drawer: AgentDrawerState,
    pub updater_state: UpdaterUiState,
    pub agent_status: AgentStatus,
    pub sync_session_passphrase: Option<String>,
    pub sync_status: Option<(SyncBackendKind, Option<String>)>,
    pub banner_error: Option<String>,
    pub banner_info: Option<String>,
    last_seen_banner_error: Option<String>,
    last_seen_banner_info: Option<String>,
    banner_error_gen: u64,
    banner_info_gen: u64,
    _keystroke_sub: Subscription,
    _window_active_sub: Subscription,
}

impl TermivexApp {
    fn new(
        core: Arc<CoreState>,
        rt: tokio::runtime::Handle,
        startup_action: Option<IpcAction>,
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
        let agent_bulk_tag_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. staging, web"));
        let agent_drawer_composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Ask anything, @ to mention files, / for commands")
        });
        let agent_model_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search models..."));
        let acp_registry_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search ACP Registry agents..."));
        let saved_default_harness = core
            .db
            .get_app_setting(SETTING_DEFAULT_AGENT_HARNESS)
            .ok()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "claude-code".to_string());
        let saved_default_permission = core
            .db
            .get_app_setting(SETTING_DEFAULT_AGENT_PERMISSION)
            .ok()
            .flatten()
            .map(|s| AgentPermissionMode::from_str_lossy(&s))
            .unwrap_or(AgentPermissionMode::Ask);
        let saved_threads: Vec<AgentChatThread> = core
            .db
            .list_agent_chat_threads()
            .unwrap_or_default()
            .into_iter()
            .map(|r| {
                let mut messages: Vec<AgentChatMessage> =
                    serde_json::from_str(&r.messages_json).unwrap_or_default();
                for m in &mut messages {
                    m.streaming = false;
                    for tc in &mut m.tools {
                        tc.running = false;
                    }
                }
                AgentChatThread {
                    id: r.id,
                    harness_id: r.harness_id,
                    title: r.title,
                    resume_session_id: r.resume_session_id,
                    model: r.model,
                    input_tokens: r.input_tokens,
                    output_tokens: r.output_tokens,
                    context_window: r.context_window,
                    messages,
                    streaming: false,
                }
            })
            .collect();
        let initial_thread_id = saved_threads.last().map(|t| t.id.clone());
        let saved_drawer_width: f32 = core
            .db
            .get_app_setting(SETTING_AGENT_DRAWER_WIDTH)
            .ok()
            .flatten()
            .and_then(|s| s.parse::<f32>().ok())
            .map(|w| w.clamp(MIN_AGENT_DRAWER_WIDTH, MAX_AGENT_DRAWER_WIDTH))
            .unwrap_or(DEFAULT_AGENT_DRAWER_WIDTH);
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
                    if this.dismiss_slash_picker_if_open(cx) {
                        return true;
                    }
                    if this.dismiss_mention_picker_if_open(cx) {
                        return true;
                    }
                    if this.agent_drawer.mcp_panel_open {
                        this.agent_drawer.mcp_panel_open = false;
                        cx.notify();
                        return true;
                    }
                    if this.agent_drawer.open_popover.is_some() {
                        this.agent_drawer.open_popover = None;
                        cx.notify();
                        return true;
                    }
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

            // Global AI Agent Kill Switch (Ctrl+Shift+K / Cmd+Shift+K) — works from anywhere, even over modals!
            if (ctrl && shift && ks.key.eq_ignore_ascii_case("k"))
                || (cmd && shift && ks.key.eq_ignore_ascii_case("k"))
            {
                app.update(cx, |this, cx| {
                    this.trigger_agent_kill_switch(cx);
                });
                cx.stop_propagation();
                return;
            }

            // Toggle Right Agent Sidebar (Ctrl+Shift+A / Cmd+Shift+A)
            if (ctrl && shift && ks.key.eq_ignore_ascii_case("a"))
                || (cmd && shift && ks.key.eq_ignore_ascii_case("a"))
            {
                app.update(cx, |this, cx| {
                    this.toggle_agent_drawer(cx);
                });
                cx.stop_propagation();
                return;
            }

            // Agent Chat Composer: Slash Command Picker navigation (Up/Down/Tab/Enter) & Enter to send
            {
                let drawer_composer_focused = {
                    let st = app.read(cx);
                    (st.agent_drawer.open || st.agent_drawer.full_screen)
                        && st.modal.is_none()
                        && st.agent_drawer.open_popover.is_none()
                        && st.agent_drawer.composer.focus_handle(cx).is_focused(window)
                };
                if drawer_composer_focused && !ctrl && !cmd && !ks.modifiers.alt {
                    let slash_open = app.read(cx).is_slash_picker_open(cx);
                    let mention_open = !slash_open && app.read(cx).is_mention_picker_open(cx);
                    if (slash_open || mention_open) && !shift && ks.key.eq_ignore_ascii_case("up") {
                        app.update(cx, |this, cx| {
                            if slash_open {
                                this.move_slash_picker_selection(-1, cx);
                            } else {
                                this.move_mention_picker_selection(-1, cx);
                            }
                        });
                        cx.stop_propagation();
                        return;
                    } else if (slash_open || mention_open)
                        && !shift
                        && ks.key.eq_ignore_ascii_case("down")
                    {
                        app.update(cx, |this, cx| {
                            if slash_open {
                                this.move_slash_picker_selection(1, cx);
                            } else {
                                this.move_mention_picker_selection(1, cx);
                            }
                        });
                        cx.stop_propagation();
                        return;
                    } else if (slash_open || mention_open)
                        && !shift
                        && ks.key.eq_ignore_ascii_case("tab")
                    {
                        app.update(cx, |this, cx| {
                            if slash_open {
                                this.complete_slash_picker_selection(window, cx);
                            } else {
                                this.accept_mention_picker_selection(window, cx);
                            }
                        });
                        cx.stop_propagation();
                        return;
                    } else if ks.key.eq_ignore_ascii_case("enter") && !shift {
                        app.update(cx, |this, cx| {
                            if this.is_slash_picker_open(cx) {
                                this.accept_slash_picker_selection(window, cx);
                            } else if this.is_mention_picker_open(cx) {
                                this.accept_mention_picker_selection(window, cx);
                            } else {
                                this.submit_agent_drawer_composer(window, cx);
                            }
                        });
                        cx.stop_propagation();
                        return;
                    }
                }
            }

            // Agent Chat Composer: Ctrl+V / Cmd+V pastes clipboard screenshots or files as attachments!
            if ((ctrl && !shift) || (cmd && !shift)) && ks.key.eq_ignore_ascii_case("v") {
                let drawer_composer_focused = {
                    let st = app.read(cx);
                    (st.agent_drawer.open || st.agent_drawer.full_screen)
                        && st.modal.is_none()
                        && st.agent_drawer.composer.focus_handle(cx).is_focused(window)
                };
                if drawer_composer_focused
                    && let Ok(payload) =
                        termivex_core::clipboard_manager::read_clipboard_with_timeout(
                            Duration::from_millis(350),
                        )
                    && matches!(payload.kind.as_str(), "image" | "files")
                    && let Some(path_str) = payload.saved_path
                {
                    let path = PathBuf::from(path_str);
                    app.update(cx, |this, cx| {
                        if !this.agent_drawer.attachments.iter().any(|p| p == &path) {
                            this.agent_drawer.attachments.push(path);
                        }
                        cx.notify();
                    });
                    cx.stop_propagation();
                    return;
                }
            }

            // Command Palette toggle (Ctrl+K / Cmd+K) — works from anywhere unless another modal is open
            if (ctrl && !shift && ks.key.eq_ignore_ascii_case("k"))
                || (cmd && !shift && ks.key.eq_ignore_ascii_case("k"))
            {
                let can_toggle = matches!(
                    app.read(cx).modal,
                    None | Some(ActiveModal::CommandPalette(_))
                );
                if can_toggle {
                    app.update(cx, |this, cx| {
                        this.toggle_command_palette(window, cx);
                    });
                    cx.stop_propagation();
                    return;
                }
            }

            // Command Palette keyboard navigation (Up / Down / Enter)
            if matches!(app.read(cx).modal, Some(ActiveModal::CommandPalette(_))) {
                if ks.key.eq_ignore_ascii_case("up") {
                    app.update(cx, |this, cx| this.move_palette_selection(-1, cx));
                    cx.stop_propagation();
                    return;
                } else if ks.key.eq_ignore_ascii_case("down") {
                    app.update(cx, |this, cx| this.move_palette_selection(1, cx));
                    cx.stop_propagation();
                    return;
                } else if ks.key.eq_ignore_ascii_case("enter") {
                    app.update(cx, |this, cx| this.execute_palette_selection(window, cx));
                    cx.stop_propagation();
                    return;
                }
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
                        let focused_pid = this
                            .tabs
                            .iter()
                            .find(|t| t.id == tid)
                            .filter(|t| t.panes.len() > 1)
                            .map(|t| t.focused_pane_id.clone());
                        if let Some(pid) = focused_pid {
                            this.close_pane(&tid, &pid, Some(window), cx);
                        } else {
                            this.request_close_tab(tid, cx);
                        }
                    });
                    cx.stop_propagation();
                }
            } else if (ctrl && shift && ks.key.eq_ignore_ascii_case("e"))
                || (cmd && !shift && ks.key.eq_ignore_ascii_case("d"))
            {
                let active_tid = app.read(cx).active_tab_id.clone();
                if let Some(tid) = active_tid {
                    app.update(cx, |this, cx| {
                        this.split_focused_pane(&tid, SplitAxis::Horizontal, window, cx);
                    });
                    cx.stop_propagation();
                }
            } else if (ctrl && shift && ks.key.eq_ignore_ascii_case("o"))
                || (cmd && shift && ks.key.eq_ignore_ascii_case("d"))
            {
                let active_tid = app.read(cx).active_tab_id.clone();
                if let Some(tid) = active_tid {
                    app.update(cx, |this, cx| {
                        this.split_focused_pane(&tid, SplitAxis::Vertical, window, cx);
                    });
                    cx.stop_propagation();
                }
            } else if ((ctrl && shift) || cmd) && matches!(ks.key.as_str(), "]" | "}") {
                let active_tid = app.read(cx).active_tab_id.clone();
                if let Some(tid) = active_tid {
                    app.update(cx, |this, cx| {
                        this.cycle_pane_focus(&tid, FocusStep::Next, window, cx);
                    });
                    cx.stop_propagation();
                }
            } else if ((ctrl && shift) || cmd) && matches!(ks.key.as_str(), "[" | "{") {
                let active_tid = app.read(cx).active_tab_id.clone();
                if let Some(tid) = active_tid {
                    app.update(cx, |this, cx| {
                        this.cycle_pane_focus(&tid, FocusStep::Prev, window, cx);
                    });
                    cx.stop_propagation();
                }
            } else if (ctrl && shift && ks.key.eq_ignore_ascii_case("i"))
                || (cmd && shift && ks.key.eq_ignore_ascii_case("i"))
            {
                let active_tid = app.read(cx).active_tab_id.clone();
                if let Some(tid) = active_tid {
                    app.update(cx, |this, cx| {
                        this.toggle_broadcast(&tid, cx);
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

        let window_active_sub = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active()
                && (this.agent_drawer.open || this.agent_drawer.full_screen)
            {
                let hid = this.resolve_active_drawer_harness_id();
                this.ensure_harness_commands_loaded(&hid, cx);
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
            recordings: Vec::new(),
            asciinema_version: None,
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
            pending_agent_approvals: VecDeque::new(),
            pending_ipc_actions: startup_action.into_iter().collect(),
            broker_endpoint: None,
            agent_sessions: Vec::new(),
            agent_audit_entries: Vec::new(),
            custom_agents: Vec::new(),
            agents_sub_tab: AgentsSubTab::Hub,
            agent_hub_report: HubDetectionReport::default(),
            agent_hub_scanning: false,
            acp_registry_agents: Vec::new(),
            acp_registry_loading: false,
            acp_registry_error: None,
            acp_registry_search,
            install_watch_tabs: HashSet::new(),
            agent_bulk_tag_input,
            agent_bulk_level: AgentAccessLevel::ReadOnly,
            tab_agent_sessions: HashMap::new(),
            agent_drawer: AgentDrawerState {
                open: false,
                full_screen: false,
                drawer_width: saved_drawer_width,
                resizing_drawer: false,
                default_harness_id: saved_default_harness.clone(),
                active_harness_id: saved_default_harness,
                permission_mode: saved_default_permission,
                effort: AgentEffortLevel::High,
                share_screen_context: true,
                selected_models: HashMap::new(),
                model_catalogs: HashMap::new(),
                model_loading: HashSet::new(),
                model_search: agent_model_search,
                command_catalogs: HashMap::new(),
                command_loading: HashSet::new(),
                command_cache: termivex_core::agent::commands::probe::CatalogCache::new(),
                slash_picker_dismissed_for: None,
                slash_picker_selected: 0,
                slash_picker_scroll: ScrollHandle::new(),
                mention_picker_dismissed_for: None,
                mention_picker_selected: 0,
                mention_picker_scroll: ScrollHandle::new(),
                mention_files_cache_cwd: None,
                mention_files_cache: Vec::new(),
                mcp_panel_open: false,
                mcp_servers: Vec::new(),
                mcp_loading: false,
                mcp_scroll: ScrollHandle::new(),
                attachments: Vec::new(),
                open_popover: None,
                threads: saved_threads,
                active_thread_id: initial_thread_id,
                chat_scroll_handle: ScrollHandle::new(),
                copied_message_id: None,
                copied_code_key: None,
                expanded_activity_msgs: HashSet::new(),
                composer: agent_drawer_composer,
                broker_session_id: None,
                broker_token: None,
                active_cancel_tx: None,
                pending_permissions: Vec::new(),
                active_permission_tx: None,
            },
            updater_state: UpdaterUiState::Idle,
            agent_status: AgentStatus::default(),
            sync_session_passphrase: None,
            sync_status: None,
            banner_error: None,
            banner_info: None,
            last_seen_banner_error: None,
            last_seen_banner_info: None,
            banner_error_gen: 0,
            banner_info_gen: 0,
            _keystroke_sub: keystroke_sub,
            _window_active_sub: window_active_sub,
        };

        cleanup_stale_update_files();
        app.refresh_vault(cx);
        app.refresh_recordings(cx);
        app.refresh_sync_status();
        app.refresh_agent_status(cx);
        app.broker_endpoint = start_broker_rpc_server(&app.rt, app.core.broker.clone(), None).ok();
        app.refresh_agent_broker_state(cx);
        app.refresh_agent_hub(cx);
        app.start_event_loop(cx);
        app.start_ipc_listener(cx);
        app.start_wake_monitor();
        app.start_status_poller(cx);
        app.start_server_status_poller(cx);
        app.check_github_updates(cx);
        app
    }

    fn start_ipc_listener(&self, cx: &mut Context<Self>) {
        let Some(mut rx) = start_ipc_server(&self.rt) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            while let Some(action) = rx.recv().await {
                let res = this.update(cx, |this, cx| {
                    this.pending_ipc_actions.push(action);
                    cx.notify();
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn handle_ipc_action(
        &mut self,
        action: IpcAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            IpcAction::Connect { target } => {
                let needle = target.trim().to_ascii_lowercase();
                if let Some(h) = self.hosts.iter().find(|h| {
                    h.label.to_ascii_lowercase() == needle
                        || h.id.to_ascii_lowercase() == needle
                        || h.address.to_ascii_lowercase() == needle
                }) {
                    let id = h.id.clone();
                    let label = h.label.clone();
                    let endpoint = format!("{}@{}:{}", h.username, h.address, h.port);
                    self.connect_ssh_host_tab(id, label, endpoint, window, cx);
                    return;
                }
                if let Some(c) = self.ssh_config_hosts.iter().find(|c| {
                    c.alias.to_ascii_lowercase() == needle
                        || c.hostname.to_ascii_lowercase() == needle
                }) {
                    let alias = c.alias.clone();
                    self.connect_ssh_config_tab(alias, window, cx);
                    return;
                }
                // Try parsing as user@host[:port]
                let uri_candidate = if target.contains("://") {
                    target.clone()
                } else {
                    format!("ssh://{target}")
                };
                if let Ok(uri) = termivex_core::cli_ipc::parse_ssh_uri(&uri_candidate) {
                    self.open_ssh_uri_target(uri, window, cx);
                } else {
                    self.banner_error = Some(format!(
                        "Host '{target}' not found in Vault or ~/.ssh/config."
                    ));
                    cx.notify();
                }
            }
            IpcAction::OpenSftp { target } => {
                let needle = target.trim().to_ascii_lowercase();
                let resolved_id = self
                    .hosts
                    .iter()
                    .find(|h| {
                        h.label.to_ascii_lowercase() == needle
                            || h.id.to_ascii_lowercase() == needle
                            || h.address.to_ascii_lowercase() == needle
                    })
                    .map(|h| h.id.clone())
                    .or_else(|| {
                        self.ssh_config_hosts
                            .iter()
                            .find(|c| {
                                c.alias.to_ascii_lowercase() == needle
                                    || c.hostname.to_ascii_lowercase() == needle
                            })
                            .map(|c| format!("sshcfg:{}", c.alias))
                    });

                self.active_tab_id = None;
                self.active_section = NavSection::Sftp;
                if let Some(host_id) = resolved_id {
                    self.sftp_ui.selected_host_id = Some(host_id);
                    self.connect_sftp_selected(cx);
                } else {
                    self.banner_error = Some(format!(
                        "SFTP target '{target}' not found in Vault or ~/.ssh/config."
                    ));
                    cx.notify();
                }
            }
            IpcAction::OpenSshUri(uri) => {
                self.open_ssh_uri_target(uri, window, cx);
            }
        }
    }

    fn open_ssh_uri_target(
        &mut self,
        uri: SshUriTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let host_lower = uri.host.to_ascii_lowercase();
        if let Some(h) = self.hosts.iter().find(|h| {
            (h.address.to_ascii_lowercase() == host_lower
                || h.label.to_ascii_lowercase() == host_lower)
                && h.port == uri.port
                && uri
                    .username
                    .as_deref()
                    .is_none_or(|u| h.username.eq_ignore_ascii_case(u))
        }) {
            let id = h.id.clone();
            let label = h.label.clone();
            let endpoint = format!("{}@{}:{}", h.username, h.address, h.port);
            self.connect_ssh_host_tab(id, label, endpoint, window, cx);
            return;
        }

        if let Some(c) = self.ssh_config_hosts.iter().find(|c| {
            (c.alias.to_ascii_lowercase() == host_lower
                || c.hostname.to_ascii_lowercase() == host_lower)
                && c.port == uri.port
        }) {
            let alias = c.alias.clone();
            self.connect_ssh_config_tab(alias, window, cx);
            return;
        }

        // Unsaved ssh:// target: open pre-filled New SSH Host modal so user can pick auth safely
        let default_user = uri.username.clone().unwrap_or_else(|| "root".into());
        let default_auth = if self.agent_status.available {
            "agent"
        } else {
            "password"
        };
        self.active_tab_id = None;
        self.active_section = NavSection::Hosts;
        self.modal = Some(ActiveModal::HostForm(Box::new(HostFormModal {
            editing_id: None,
            label: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("e.g. Prod API")
                    .default_value(uri.host.clone())
            }),
            address: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Address")
                    .default_value(uri.host.clone())
            }),
            port: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("22")
                    .default_value(uri.port.to_string())
            }),
            username: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("root")
                    .default_value(default_user)
            }),
            auth_method: default_auth.into(),
            password: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("SSH password")
                    .masked(true)
            }),
            ssh_key_id: None,
            key_picker_open: false,
            identity_file_path: None,
            jump_host_id: None,
            proxy_command: None,
            group_id: None,
            group_picker_open: false,
            tags: cx.new(|cx| InputState::new(window, cx).placeholder("web, prod, docker")),
            startup_command: cx
                .new(|cx| InputState::new(window, cx).placeholder("Optional command")),
            auto_reconnect: true,
            keepalive_secs: cx.new(|cx| InputState::new(window, cx).default_value("15")),
            multiplexer: None,
            multiplexer_session: cx.new(|cx| InputState::new(window, cx).default_value("main")),
            status_bar_enabled: true,
            status_poll_secs: cx.new(|cx| InputState::new(window, cx).default_value("3")),
            forward_agent: false,
            agent_access: "none".into(),
        })));
        self.banner_info = Some(format!(
            "Opened ssh://{}:{} — choose authentication and save to connect.",
            uri.host, uri.port
        ));
        cx.notify();
    }

    pub fn refresh_recordings(&mut self, cx: &mut Context<Self>) {
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn_blocking(|| (list_recordings(), detect_asciinema_cli()))
                .await;
            if let Ok((recs, asc_ver)) = res {
                let _ = this.update(cx, |this, cx| {
                    this.recordings = recs;
                    this.asciinema_version = asc_ver;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn play_recording_native(
        &mut self,
        meta: RecordingMeta,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = meta.path.clone();
        let events = match parse_cast_events(&path) {
            Ok(ev) => ev,
            Err(e) => {
                self.banner_error = Some(format!("Failed to read recording: {e}"));
                cx.notify();
                return;
            }
        };

        let tab_id = Uuid::new_v4().to_string();
        let pane_id = Uuid::new_v4().to_string();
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
        let title = format!(
            "Replay: {}",
            meta.title.clone().unwrap_or_else(|| meta.filename.clone())
        );
        let subtitle = format!(
            "{} · {}",
            meta.filename,
            format_recording_timer(meta.duration_secs.round() as u64)
        );
        let (docker_panel, docker_sub) =
            self.make_docker_panel(String::new(), title.clone(), window, cx);

        terminal.update(cx, |t, cx| {
            t.feed_status_line(
                &format!(
                    "\x1b[38;5;209m▶ Replaying {} ({} events, max gap 1.5s)...\x1b[0m\r\n\r\n",
                    meta.filename,
                    events.len()
                ),
                cx,
            );
            t.focus(window, cx);
        });

        let pane = TerminalPane {
            id: pane_id.clone(),
            session_id: None,
            title: title.clone(),
            subtitle: subtitle.clone(),
            kind: TabKind::Replay {
                filename: meta.filename.clone(),
            },
            status: TabStatus::Connected,
            cwd: None,
            is_production: false,
            mux_notice_shown: false,
            server_status: PaneServerStatus::disabled(),
            reconnect_tx: None,
            recorder: None,
            terminal: terminal.clone(),
        };

        self.tabs.push(WorkspaceTab {
            id: tab_id.clone(),
            title,
            subtitle,
            layout: PaneNode::leaf(pane_id.clone()),
            panes: vec![pane],
            focused_pane_id: pane_id,
            broadcast: BroadcastState::default(),
            files_open: false,
            files_panel,
            docker_open: false,
            docker_panel,
            _docker_sub: docker_sub,
        });
        self.active_tab_id = Some(tab_id.clone());
        cx.notify();

        let term_weak = terminal.downgrade();
        cx.spawn(async move |_this, cx| {
            let mut prev_ts = 0.0f64;
            for (ts, bytes) in events {
                let delta = (ts - prev_ts).clamp(0.0, 1.5);
                prev_ts = ts;
                if delta >= 0.005 {
                    cx.background_executor()
                        .timer(Duration::from_secs_f64(delta))
                        .await;
                }
                let ok = term_weak
                    .update(cx, |tv, cx| {
                        let _ = tv.feed_bytes(&bytes, cx);
                    })
                    .is_ok();
                if !ok {
                    return;
                }
            }
            let _ = term_weak.update(cx, |tv, cx| {
                tv.feed_status_line(
                    "\r\n\x1b[38;5;108m■ Replay finished. Close this tab when done.\x1b[0m\r\n",
                    cx,
                );
            });
        })
        .detach();
    }

    pub fn play_recording_with_asciinema(
        &mut self,
        path: PathBuf,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.asciinema_version.is_none() {
            self.banner_error = Some(
                "`asciinema` command is not installed on PATH. Use built-in Replay or install asciinema first.".into(),
            );
            cx.notify();
            return;
        }
        self.open_local_shell_tab(None, None, Some(format!("asciinema: {title}")), window, cx);
        let escaped = path.to_string_lossy().replace('\'', "'\\''");
        let cmd = if cfg!(windows) {
            format!("asciinema play \"{}\"\r\n", path.display())
        } else {
            format!("asciinema play '{escaped}'\n")
        };
        if let Some(tab) = self.tabs.last()
            && let Some(pane) = tab.focused_pane()
        {
            pane.terminal.read(cx).send_bytes(cmd.into_bytes());
        }
    }

    pub fn toggle_focused_pane_recording(
        &mut self,
        tab_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
            return;
        };
        let Some(pane) = tab.focused_pane_mut() else {
            return;
        };
        if let Some(rec) = pane.recorder.take() {
            match rec.stop() {
                Ok(summary) => {
                    self.banner_info = Some(format!(
                        "Saved session recording to {} ({} events) — view in Recordings tab.",
                        summary.path.display(),
                        summary.event_count
                    ));
                    self.refresh_recordings(cx);
                }
                Err(e) => {
                    self.banner_error = Some(format!("Failed to finalize recording: {e}"));
                }
            }
            cx.notify();
            return;
        }

        let pane_id = pane.id.clone();
        let pane_title = pane.title.clone();
        let default_path = SessionRecorder::default_cast_path(&pane_title)
            .to_string_lossy()
            .to_string();
        let output_path = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("/path/to/session.cast")
                .default_value(default_path)
        });
        self.modal = Some(ActiveModal::ConfirmRecording(ConfirmRecordingModal {
            tab_id: tab_id.to_string(),
            pane_id,
            pane_title,
            output_path,
        }));
        cx.notify();
    }

    pub fn confirm_start_recording(
        &mut self,
        tab_id: &str,
        pane_id: &str,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if path.as_os_str().is_empty() {
            self.banner_error = Some("Recording output path cannot be empty.".into());
            cx.notify();
            return;
        }
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
            self.modal = None;
            cx.notify();
            return;
        };
        let Some(pane) = tab.pane_mut(pane_id) else {
            self.modal = None;
            cx.notify();
            return;
        };
        let (cols, rows) = pane.terminal.read(cx).current_grid_size();
        match SessionRecorder::start(path, cols, rows, Some(&pane.title)) {
            Ok(rec) => {
                let p_display = rec.path().display().to_string();
                pane.recorder = Some(rec);
                self.modal = None;
                self.banner_info = Some(format!("Recording session to {p_display}"));
            }
            Err(e) => {
                self.banner_error = Some(format!("Could not start recording: {e}"));
            }
        }
        cx.notify();
    }

    pub fn toggle_tab_docker_panel(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            t.docker_open = !t.docker_open;
            if t.docker_open {
                t.files_open = false;
                if let Some(p) = t.focused_pane()
                    && let Some(sid) = p.session_id.clone()
                {
                    let lbl = p.title.clone();
                    t.docker_panel.update(cx, |dp, cx| {
                        dp.set_session(sid, lbl);
                        dp.refresh(cx);
                    });
                }
            } else {
                t.docker_panel.update(cx, |dp, cx| dp.stop_logs(cx));
            }
            cx.notify();
        }
    }

    pub fn toggle_tab_files_panel(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            t.files_open = !t.files_open;
            if t.files_open {
                if t.docker_open {
                    t.docker_open = false;
                    t.docker_panel.update(cx, |dp, cx| dp.stop_logs(cx));
                }
                t.files_panel.update(cx, |fp, cx| fp.refresh_context(cx));
            }
            cx.notify();
        }
    }

    pub fn resolve_agent_approval(
        &mut self,
        request_id: &str,
        decision: AgentApprovalDecision,
        cx: &mut Context<Self>,
    ) {
        self.core.agent_approvals.resolve(request_id, decision);
        if matches!(
            self.modal,
            Some(ActiveModal::AgentApproval(ref p)) if p.request_id == request_id
        ) {
            self.modal = self
                .pending_agent_approvals
                .pop_front()
                .map(ActiveModal::AgentApproval);
        }
        self.refresh_agent_broker_state(cx);
    }

    /// Opens a local terminal tab and types `command` WITHOUT pressing Enter so the user can
    /// review it first. Auto-rechecks Agent Hub when the tab closes.
    pub fn open_guided_install_terminal(
        &mut self,
        title: String,
        command: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_local_shell_tab(None, None, Some(title), window, cx);
        if let Some(tab) = self.tabs.last() {
            let tid = tab.id.clone();
            self.install_watch_tabs.insert(tid);
            if let Some(pane) = tab.focused_pane() {
                pane.terminal.update(cx, |t, cx| {
                    t.feed_status_line(
                        "\x1b[38;5;214m⚠ Review the command below, then press Enter to run. Termivex never runs installs silently.\x1b[0m\r\n\r\n",
                        cx,
                    );
                });
                // Type the exact command WITHOUT '\n' (user must review and press Enter!)
                let term = pane.terminal.clone();
                let cmd_bytes = command.into_bytes();
                cx.spawn(async move |_this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(350))
                        .await;
                    term.update(cx, |t, _| {
                        t.send_bytes(cmd_bytes);
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    pub fn open_agent_harness_shell_tab(
        &mut self,
        harness_name: String,
        binary: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (agent_sid, token) = self.core.broker.create_session(harness_name.clone());
        let mut extra_env = HashMap::new();
        extra_env.insert(ENV_AGENT_TOKEN.to_string(), token);
        if let Some(ep) = &self.broker_endpoint {
            extra_env.insert(
                ENV_BROKER_ADDR.to_string(),
                ep.to_string_lossy().to_string(),
            );
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            let sep = if cfg!(windows) { ";" } else { ":" };
            let existing = std::env::var("PATH").unwrap_or_default();
            let new_path = if existing.is_empty() {
                dir.to_string_lossy().to_string()
            } else {
                format!("{}{sep}{existing}", dir.display())
            };
            extra_env.insert("PATH".to_string(), new_path);
        }

        let tab_id = Uuid::new_v4().to_string();
        let pane_id = Uuid::new_v4().to_string();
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

        match self.core.pty.spawn_local_shell_with_env(
            self.core.events.clone(),
            None,
            None,
            100,
            30,
            extra_env,
        ) {
            Ok(session_id) => {
                terminal.update(cx, |t, cx| {
                    t.set_session_id(session_id.clone(), cx);
                    t.feed_status_line(
                        &format!(
                            "\x1b[38;5;209m● Agent Tab: {harness_name} (TERMIVEX_AGENT_TOKEN injected · tvx ready)\x1b[0m\r\n\
                             \x1b[38;5;245m  Press Enter to launch `{binary}` or run `tvx hosts`. Closing this tab or Ctrl+Shift+K revokes the token.\x1b[0m\r\n\r\n"
                        ),
                        cx,
                    );
                    t.focus(window, cx);
                });
                files_panel.update(cx, |fp, _| fp.set_session(session_id.clone(), None));
                let title = harness_name;
                let subtitle = format!("Broker token · {agent_sid}");
                let pane = TerminalPane {
                    id: pane_id.clone(),
                    session_id: Some(session_id),
                    title: title.clone(),
                    subtitle: subtitle.clone(),
                    kind: TabKind::Local {
                        shell: "agent-shell".into(),
                    },
                    status: TabStatus::Connected,
                    cwd: None,
                    is_production: false,
                    mux_notice_shown: false,
                    server_status: PaneServerStatus::disabled(),
                    reconnect_tx: None,
                    recorder: None,
                    terminal: terminal.clone(),
                };
                let (docker_panel, docker_sub) =
                    self.make_docker_panel(String::new(), title.clone(), window, cx);
                self.tabs.push(WorkspaceTab {
                    id: tab_id.clone(),
                    title,
                    subtitle,
                    layout: PaneNode::leaf(pane_id.clone()),
                    panes: vec![pane],
                    focused_pane_id: pane_id,
                    broadcast: BroadcastState::default(),
                    files_open: false,
                    files_panel,
                    docker_open: false,
                    docker_panel,
                    _docker_sub: docker_sub,
                });
                self.tab_agent_sessions.insert(tab_id.clone(), agent_sid);
                self.active_tab_id = Some(tab_id);
                // Pre-fill binary command without forcing Enter
                let bin_bytes = binary.into_bytes();
                cx.spawn(async move |_this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(350))
                        .await;
                    terminal.update(cx, |t, _| {
                        t.send_bytes(bin_bytes);
                    });
                })
                .detach();
                self.refresh_agent_broker_state(cx);
            }
            Err(e) => {
                self.core.broker.revoke_session(&agent_sid);
                self.banner_error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    pub fn open_agent_test_shell_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (agent_sid, token) = self.core.broker.create_session("Test Agent Shell (tvx)");
        let mut extra_env = HashMap::new();
        extra_env.insert(ENV_AGENT_TOKEN.to_string(), token);
        if let Some(ep) = &self.broker_endpoint {
            extra_env.insert(
                ENV_BROKER_ADDR.to_string(),
                ep.to_string_lossy().to_string(),
            );
        }
        // Prepend the directory containing `termivex` / `tvx` to PATH so `tvx` works immediately
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            let sep = if cfg!(windows) { ";" } else { ":" };
            let existing = std::env::var("PATH").unwrap_or_default();
            let new_path = if existing.is_empty() {
                dir.to_string_lossy().to_string()
            } else {
                format!("{}{sep}{existing}", dir.display())
            };
            extra_env.insert("PATH".to_string(), new_path);
        }

        let tab_id = Uuid::new_v4().to_string();
        let pane_id = Uuid::new_v4().to_string();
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

        match self.core.pty.spawn_local_shell_with_env(
            self.core.events.clone(),
            None,
            None,
            100,
            30,
            extra_env,
        ) {
            Ok(session_id) => {
                terminal.update(cx, |t, cx| {
                    t.set_session_id(session_id.clone(), cx);
                    t.feed_status_line(
                        "\x1b[38;5;209m● Termivex Agent Broker Shell active (TERMIVEX_AGENT_TOKEN injected · tvx in PATH)\x1b[0m\r\n\
                         \x1b[38;5;245m  Try: `tvx hosts`, `tvx check <host>`, `tvx status <host>`, `tvx run <host> -- uptime`, `tvx audit`\x1b[0m\r\n\
                         \x1b[38;5;245m  Closing this tab or pressing Ctrl+Shift+K immediately revokes this session's token.\x1b[0m\r\n\r\n",
                        cx,
                    );
                    t.focus(window, cx);
                });
                files_panel.update(cx, |fp, _| fp.set_session(session_id.clone(), None));
                let title = "Agent Shell (tvx)".to_string();
                let subtitle = format!("Broker token · {agent_sid}");
                let pane = TerminalPane {
                    id: pane_id.clone(),
                    session_id: Some(session_id),
                    title: title.clone(),
                    subtitle: subtitle.clone(),
                    kind: TabKind::Local {
                        shell: "agent-shell".into(),
                    },
                    status: TabStatus::Connected,
                    cwd: None,
                    is_production: false,
                    mux_notice_shown: false,
                    server_status: PaneServerStatus::disabled(),
                    reconnect_tx: None,
                    recorder: None,
                    terminal,
                };
                let (docker_panel, docker_sub) =
                    self.make_docker_panel(String::new(), title.clone(), window, cx);
                self.tabs.push(WorkspaceTab {
                    id: tab_id.clone(),
                    title,
                    subtitle,
                    layout: PaneNode::leaf(pane_id.clone()),
                    panes: vec![pane],
                    focused_pane_id: pane_id,
                    broadcast: BroadcastState::default(),
                    files_open: false,
                    files_panel,
                    docker_open: false,
                    docker_panel,
                    _docker_sub: docker_sub,
                });
                self.tab_agent_sessions.insert(tab_id.clone(), agent_sid);
                self.active_tab_id = Some(tab_id);
                self.refresh_agent_broker_state(cx);
            }
            Err(e) => {
                self.core.broker.revoke_session(&agent_sid);
                self.banner_error = Some(e.to_string());
                cx.notify();
            }
        }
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
            Some(ActiveModal::AgentApproval(prompt)) => {
                self.core
                    .agent_approvals
                    .resolve(&prompt.request_id, AgentApprovalDecision::Deny);
                if let Some(next) = self.pending_agent_approvals.pop_front() {
                    self.modal = Some(ActiveModal::AgentApproval(next));
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub fn refresh_agent_status(&mut self, cx: &mut Context<Self>) {
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let status = rt.spawn(async move { probe_agent_status().await }).await;
            if let Ok(status) = status {
                let _ = this.update(cx, |this, cx| {
                    this.agent_status = status;
                    cx.notify();
                });
            }
        })
        .detach();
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

    /// Visibility-aware Server Status Bar poller.
    /// Runs ONLY for the focused connected SSH pane of the currently visible tab,
    /// pausing automatically whenever the tab is hidden or the host is non-Linux / opted out.
    fn start_server_status_poller(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let next_probe = this
                    .update(cx, |this, cx| {
                        let active_tid = this.active_tab_id.clone()?;
                        let tab = this.tabs.iter_mut().find(|t| t.id == active_tid)?;
                        if tab.panes.iter().any(|p| p.recorder.is_some()) {
                            cx.notify();
                        }
                        let pane = tab.focused_pane_mut()?;
                        if !matches!(pane.kind, TabKind::Ssh { .. } | TabKind::SshConfig { .. }) {
                            return None;
                        }
                        if !matches!(pane.status, TabStatus::Connected) {
                            return None;
                        }
                        let sid = pane.session_id.clone()?;
                        if !pane.server_status.enabled
                            || pane.server_status.unsupported_os
                            || pane.server_status.in_flight
                        {
                            return None;
                        }
                        let due = match pane.server_status.last_polled {
                            None => true,
                            Some(last) => {
                                let warm_up = pane.server_status.last_cpu.is_some()
                                    && pane
                                        .server_status
                                        .snapshot
                                        .as_ref()
                                        .is_some_and(|s| s.cpu_pct.is_none());
                                let wait_secs = if warm_up {
                                    1
                                } else {
                                    pane.server_status.poll_secs.max(2) as u64
                                };
                                last.elapsed() >= Duration::from_secs(wait_secs)
                            }
                        };
                        if !due {
                            return None;
                        }
                        pane.server_status.in_flight = true;
                        let prev_cpu = pane.server_status.last_cpu;
                        Some((
                            active_tid,
                            pane.id.clone(),
                            sid,
                            prev_cpu,
                            this.core.clone(),
                            this.rt.clone(),
                        ))
                    })
                    .ok()
                    .flatten();

                let Some((tid, pid, sid, prev_cpu, core, rt)) = next_probe else {
                    continue;
                };

                let sid_exec = sid.clone();
                let probe_res = rt
                    .spawn(async move {
                        core.ssh
                            .exec_on_session(
                                &sid_exec,
                                LINUX_STATUS_PROBE_CMD,
                                Duration::from_secs(5),
                            )
                            .await
                    })
                    .await;

                let alive = this.update(cx, |this, cx| {
                    if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == tid)
                        && let Some(pane) = tab.pane_mut(&pid)
                        && pane.session_id.as_deref() == Some(sid.as_str())
                    {
                        pane.server_status.in_flight = false;
                        pane.server_status.last_polled = Some(Instant::now());
                        if let Ok(Ok(out)) = probe_res {
                            match parse_linux_status_output(&out.stdout, prev_cpu) {
                                StatusProbeResult::UnsupportedOs => {
                                    pane.server_status.unsupported_os = true;
                                    pane.server_status.snapshot = None;
                                }
                                StatusProbeResult::Metrics {
                                    snapshot,
                                    cpu_sample,
                                } => {
                                    pane.server_status.last_cpu = cpu_sample;
                                    pane.server_status.snapshot = Some(snapshot);
                                }
                                StatusProbeResult::ParseError(_) => {}
                            }
                        }
                        cx.notify();
                    }
                });
                if alive.is_err() {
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
                    let msg = e.user_friendly_message();
                    let _ = this.update(cx, |this, cx| {
                        this.updater_state = UpdaterUiState::Error(msg);
                        cx.notify();
                    });
                    return;
                }
                Err(_) => {
                    let _ = this.update(cx, |this, cx| {
                        this.updater_state = UpdaterUiState::Error(
                            "Something interrupted the update download. Please try again in a moment."
                                .to_string(),
                        );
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
                    this.updater_state = UpdaterUiState::Error(e.user_friendly_message());
                    cx.notify();
                }
                Err(_) => {
                    this.updater_state = UpdaterUiState::Error(
                        "We couldn't finish installing the update just now. Your current version is untouched — please try again in a moment."
                            .to_string(),
                    );
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn sync_banner_auto_dismiss(&mut self, cx: &mut Context<Self>) {
        if self.banner_info != self.last_seen_banner_info {
            self.last_seen_banner_info = self.banner_info.clone();
            self.banner_info_gen = self.banner_info_gen.wrapping_add(1);
            if self.banner_info.is_some() {
                let gen_id = self.banner_info_gen;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(5)).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.banner_info_gen == gen_id && this.banner_info.is_some() {
                            this.banner_info = None;
                            this.last_seen_banner_info = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
        if self.banner_error != self.last_seen_banner_error {
            self.last_seen_banner_error = self.banner_error.clone();
            self.banner_error_gen = self.banner_error_gen.wrapping_add(1);
            if self.banner_error.is_some() {
                let gen_id = self.banner_error_gen;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(5)).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.banner_error_gen == gen_id && this.banner_error.is_some() {
                            this.banner_error = None;
                            this.last_seen_banner_error = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
    }

    fn handle_core_event(&mut self, event: CoreEvent, cx: &mut Context<Self>) {
        match event {
            CoreEvent::TerminalOutput(payload) => {
                for tab in &mut self.tabs {
                    let focused_id = tab.focused_pane_id.clone();
                    let files_open = tab.files_open;
                    if let Some(pane) = tab.pane_by_session_mut(&payload.session_id) {
                        if let Some(ref mut rec) = pane.recorder {
                            let _ = rec.record_output_bytes(&payload.raw_bytes);
                        }
                        let pane_id = pane.id.clone();
                        let new_cwd = pane
                            .terminal
                            .update(cx, |term, cx| term.feed_bytes(&payload.raw_bytes, cx));
                        if let Some(cwd) = new_cwd {
                            pane.cwd = Some(cwd.clone());
                            if files_open && pane_id == focused_id {
                                tab.files_panel
                                    .update(cx, |fp, cx| fp.set_live_cwd(cwd, cx));
                            }
                        }
                        break;
                    }
                }
            }
            CoreEvent::TerminalExit(payload) => {
                let matching = self.tabs.iter().find_map(|t| {
                    t.panes
                        .iter()
                        .find(|p| p.session_id.as_deref() == Some(&payload.session_id))
                        .map(|p| (t.id.clone(), p.id.clone(), p.kind.clone()))
                });

                if let Some((tid, pid, kind)) = matching {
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
                            TabKind::Local { .. }
                            | TabKind::ContainerExec { .. }
                            | TabKind::Replay { .. } => false,
                        };

                    if should_reconnect {
                        self.start_pane_reconnect(tid, pid, cx);
                    } else {
                        self.close_pane(&tid, &pid, None, cx);
                    }
                }
                cx.notify();
            }
            CoreEvent::SessionNotice(payload) => {
                let mut found = false;
                for tab in &mut self.tabs {
                    if let Some(pane) = tab.pane_by_session_mut(&payload.session_id) {
                        found = true;
                        if !pane.mux_notice_shown {
                            pane.mux_notice_shown = true;
                            self.banner_info = Some(payload.message.clone());
                        }
                        break;
                    }
                }
                if !found {
                    self.banner_info = Some(payload.message);
                }
                cx.notify();
            }
            CoreEvent::FilesChanged(payload) => {
                if let Some(tab) = self.tabs.iter().find(|t| {
                    t.focused_pane().and_then(|p| p.session_id.as_deref())
                        == Some(payload.session_id.as_str())
                }) && tab.files_open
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
            CoreEvent::AgentApprovalPrompt(prompt) => {
                if self.modal.is_none() {
                    self.modal = Some(ActiveModal::AgentApproval(prompt));
                } else {
                    self.pending_agent_approvals.push_back(prompt);
                }
                self.refresh_agent_broker_state(cx);
            }
            CoreEvent::SystemWake => {}
        }
    }

    fn is_host_production(&self, host_id: &str) -> bool {
        if host_id.starts_with("sshcfg:") {
            return false;
        }
        self.hosts
            .iter()
            .find(|h| h.id == host_id)
            .is_some_and(|h| has_production_tag(&h.tags))
    }

    fn host_status_bar_config(&self, host_id: &str) -> (bool, u32) {
        if host_id.starts_with("sshcfg:") {
            return (true, DEFAULT_STATUS_POLL_SECS);
        }
        self.hosts
            .iter()
            .find(|h| h.id == host_id)
            .map(|h| (h.status_bar_enabled, clamp_poll_secs(h.status_poll_secs)))
            .unwrap_or((true, DEFAULT_STATUS_POLL_SECS))
    }

    pub fn focus_pane(
        &mut self,
        tab_id: &str,
        pane_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id)
            && tab.pane(pane_id).is_some()
        {
            tab.focused_pane_id = pane_id.to_string();
            if let Some(pane) = tab.pane(pane_id) {
                let term = pane.terminal.clone();
                let sid = pane.session_id.clone();
                let cwd = pane.cwd.clone();
                let hid = match &pane.kind {
                    TabKind::Ssh { host_id } => Some(host_id.clone()),
                    TabKind::SshConfig { alias } => Some(format!("sshcfg:{alias}")),
                    TabKind::Local { .. }
                    | TabKind::ContainerExec { .. }
                    | TabKind::Replay { .. } => None,
                };
                let title_for_docker = pane.title.clone();
                term.update(cx, |tv, cx| tv.focus(window, cx));
                if let Some(sid) = sid {
                    tab.files_panel.update(cx, |fp, cx| {
                        fp.set_session(sid.clone(), hid);
                        if let Some(c) = cwd {
                            fp.set_live_cwd(c, cx);
                        }
                    });
                    tab.docker_panel
                        .update(cx, |dp, _| dp.set_session(sid, title_for_docker));
                }
            }
            cx.notify();
        }
    }

    pub fn cycle_pane_focus(
        &mut self,
        tab_id: &str,
        step: FocusStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next_pid = self.tabs.iter().find(|t| t.id == tab_id).and_then(|t| {
            if t.panes.len() <= 1 {
                None
            } else {
                t.layout.cycle_focus(&t.focused_pane_id, step)
            }
        });
        if let Some(pid) = next_pid {
            self.focus_pane(tab_id, &pid, window, cx);
        }
    }

    pub fn open_split_host_picker(
        &mut self,
        tab_id: String,
        axis: SplitAxis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = cx.new(|cx| {
            let s =
                InputState::new(window, cx).placeholder("Search hosts, tags, or local shell...");
            s.focus(window, cx);
            s
        });
        self.modal = Some(ActiveModal::SplitHostPicker(SplitHostPickerModal {
            tab_id,
            axis,
            search,
        }));
        cx.notify();
    }

    pub fn split_focused_pane(
        &mut self,
        tab_id: &str,
        axis: SplitAxis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused_info = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .and_then(|t| t.focused_pane())
            .map(|p| {
                (
                    p.kind.clone(),
                    p.title.clone(),
                    p.subtitle.clone(),
                    p.cwd.clone(),
                )
            });

        let Some((kind, title, subtitle, cwd)) = focused_info else {
            return;
        };

        match kind {
            TabKind::Local { shell } => {
                let shell_opt = if shell == "system" { None } else { Some(shell) };
                self.split_pane_with_local(tab_id, axis, shell_opt, cwd, Some(title), window, cx);
            }
            TabKind::Ssh { host_id } => {
                self.split_pane_with_ssh(tab_id, axis, host_id, title, subtitle, window, cx);
            }
            TabKind::SshConfig { alias } => {
                let host_id = format!("sshcfg:{alias}");
                self.split_pane_with_ssh(
                    tab_id,
                    axis,
                    host_id,
                    alias,
                    "~/.ssh/config".into(),
                    window,
                    cx,
                );
            }
            TabKind::ContainerExec { .. } | TabKind::Replay { .. } => {
                self.split_pane_with_local(tab_id, axis, None, None, None, window, cx);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn split_pane_with_local(
        &mut self,
        tab_id: &str,
        axis: SplitAxis,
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
        let terminal =
            cx.new(|cx| TerminalView::new(self.core.clone(), self.rt.clone(), window, cx));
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
                let title = title_override.unwrap_or_else(|| {
                    if cfg!(windows) {
                        shell_label.clone()
                    } else {
                        "Terminal".into()
                    }
                });
                let subtitle = cwd.clone().unwrap_or_else(|| shell_label.clone());
                let new_pane_id = Uuid::new_v4().to_string();
                let pane = TerminalPane {
                    id: new_pane_id.clone(),
                    session_id: Some(session_id.clone()),
                    title,
                    subtitle,
                    kind: TabKind::Local { shell: shell_label },
                    status: TabStatus::Connected,
                    cwd: cwd.clone(),
                    is_production: false,
                    mux_notice_shown: false,
                    server_status: PaneServerStatus::disabled(),
                    reconnect_tx: None,
                    recorder: None,
                    terminal,
                };
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
                    let target_id = tab.focused_pane_id.clone();
                    let split_id = Uuid::new_v4().to_string();
                    if tab
                        .layout
                        .split_leaf(&target_id, axis, split_id, new_pane_id.clone())
                    {
                        tab.panes.push(pane);
                        tab.focused_pane_id = new_pane_id;
                        tab.files_panel.update(cx, |fp, cx| {
                            fp.set_session(session_id, None);
                            if let Some(c) = cwd {
                                fp.set_live_cwd(c, cx);
                            }
                        });
                        tab.sync_broadcast_sinks(cx);
                    }
                }
                cx.notify();
            }
            Err(e) => {
                self.banner_error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn split_pane_with_ssh(
        &mut self,
        tab_id: &str,
        axis: SplitAxis,
        host_id: String,
        title: String,
        subtitle: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_production = self.is_host_production(&host_id);
        let (status_enabled, status_poll) = self.host_status_bar_config(&host_id);
        let terminal =
            cx.new(|cx| TerminalView::new(self.core.clone(), self.rt.clone(), window, cx));
        terminal.update(cx, |t, cx| {
            t.feed_status_line(
                &format!("\x1b[38;5;209m● Connecting to {title} ({subtitle})...\x1b[0m\r\n"),
                cx,
            );
            t.focus(window, cx);
        });

        let new_pane_id = Uuid::new_v4().to_string();
        let pane = TerminalPane {
            id: new_pane_id.clone(),
            session_id: None,
            title,
            subtitle,
            kind: TabKind::Ssh {
                host_id: host_id.clone(),
            },
            status: TabStatus::Connecting,
            cwd: None,
            is_production,
            mux_notice_shown: false,
            server_status: PaneServerStatus::for_ssh(status_enabled, status_poll),
            reconnect_tx: None,
            recorder: None,
            terminal,
        };

        let inserted = if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            let target_id = tab.focused_pane_id.clone();
            let split_id = Uuid::new_v4().to_string();
            if tab
                .layout
                .split_leaf(&target_id, axis, split_id, new_pane_id.clone())
            {
                tab.panes.push(pane);
                tab.focused_pane_id = new_pane_id.clone();
                tab.sync_broadcast_sinks(cx);
                true
            } else {
                false
            }
        } else {
            false
        };

        if !inserted {
            return;
        }
        cx.notify();

        let tab_id_owned = tab_id.to_string();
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
                if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == tab_id_owned) {
                    let is_focused = tab.focused_pane_id == new_pane_id;
                    let mut connected_sid: Option<(String, Option<String>)> = None;
                    if let Some(pane) = tab.pane_mut(&new_pane_id) {
                        match res {
                            Ok(Ok(sid)) => {
                                pane.session_id = Some(sid.clone());
                                pane.status = TabStatus::Connected;
                                let hid = match &pane.kind {
                                    TabKind::Ssh { host_id } => Some(host_id.clone()),
                                    TabKind::SshConfig { alias } => Some(format!("sshcfg:{alias}")),
                                    TabKind::Local { .. }
                                    | TabKind::ContainerExec { .. }
                                    | TabKind::Replay { .. } => None,
                                };
                                pane.terminal
                                    .update(cx, |t, cx| t.set_session_id(sid.clone(), cx));
                                connected_sid = Some((sid, hid));
                            }
                            Ok(Err(e)) => {
                                let msg = e.to_string();
                                pane.status = TabStatus::Error(msg.clone());
                                pane.terminal.update(cx, |t, cx| {
                                    t.feed_status_line(
                                        &format!(
                                            "\r\n\x1b[31m✗ Connection failed: {msg}\x1b[0m\r\n"
                                        ),
                                        cx,
                                    );
                                });
                            }
                            Err(e) => {
                                pane.status = TabStatus::Error(e.to_string());
                            }
                        }
                    }
                    if is_focused && let Some((sid, hid)) = connected_sid {
                        let host_title = tab.title.clone();
                        tab.files_panel
                            .update(cx, |fp, _| fp.set_session(sid.clone(), hid));
                        tab.docker_panel
                            .update(cx, |dp, _| dp.set_session(sid, host_title));
                    }
                    tab.sync_broadcast_sinks(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn close_pane(
        &mut self,
        tab_id: &str,
        pane_id: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let pane_count = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .map(|t| t.panes.len())
            .unwrap_or(0);

        if pane_count <= 1 {
            self.request_close_tab(tab_id.to_string(), cx);
            return;
        }

        let mut next_focus_term: Option<Entity<TerminalView>> = None;
        let mut saved_recording = false;
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            if let Some(pos) = tab.panes.iter().position(|p| p.id == pane_id) {
                let removed = tab.panes.remove(pos);
                if let Some(rec) = removed.recorder
                    && let Ok(summary) = rec.stop()
                {
                    saved_recording = true;
                    self.banner_info = Some(format!(
                        "Saved session recording to {} ({} events) — view in Recordings tab.",
                        summary.path.display(),
                        summary.event_count
                    ));
                }
                if let Some(tx) = removed.reconnect_tx {
                    let _ = tx.send(Some(ReconnectSignal::Cancel));
                }
                if let Some(sid) = removed.session_id {
                    let core = self.core.clone();
                    self.rt.spawn(async move {
                        let _ = core.close_terminal(&sid).await;
                    });
                }
            }
            let suggested_next = match tab.layout.remove_leaf(pane_id) {
                RemoveLeafOutcome::Removed { next_focus } => Some(next_focus),
                RemoveLeafOutcome::LastLeafRemoved | RemoveLeafOutcome::NotFound => None,
            };
            let remaining = tab.layout.leaf_count();
            tab.broadcast.remove_pane(pane_id, remaining);
            if tab.focused_pane_id == pane_id
                && let Some(next_id) =
                    suggested_next.or_else(|| tab.layout.leaf_ids().into_iter().next())
            {
                tab.focused_pane_id = next_id.clone();
                if let Some(p) = tab.pane(&next_id) {
                    next_focus_term = Some(p.terminal.clone());
                    if let Some(sid) = p.session_id.clone() {
                        let hid = match &p.kind {
                            TabKind::Ssh { host_id } => Some(host_id.clone()),
                            TabKind::SshConfig { alias } => Some(format!("sshcfg:{alias}")),
                            TabKind::Local { .. }
                            | TabKind::ContainerExec { .. }
                            | TabKind::Replay { .. } => None,
                        };
                        tab.files_panel.update(cx, |fp, _| fp.set_session(sid, hid));
                    }
                }
            }
            tab.sync_broadcast_sinks(cx);
        }

        if saved_recording {
            self.refresh_recordings(cx);
        }

        if let (Some(win), Some(term)) = (window, next_focus_term) {
            term.update(cx, |tv, cx| tv.focus(win, cx));
        }
        cx.notify();
    }

    pub fn toggle_broadcast(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
            return;
        };

        if tab.broadcast.enabled {
            tab.broadcast.disable();
            tab.sync_broadcast_sinks(cx);
            cx.notify();
            return;
        }

        if tab.panes.len() < 2 {
            self.banner_info =
                Some("Split the terminal into 2 or more panes to broadcast input.".into());
            cx.notify();
            return;
        }

        let all_leaves = tab.layout.leaf_ids();
        let target_ids: Vec<String> = if tab.broadcast.selected_panes.is_empty() {
            all_leaves.clone()
        } else {
            all_leaves
                .iter()
                .filter(|id| tab.broadcast.selected_panes.contains(*id))
                .cloned()
                .collect()
        };
        let target_ids = if target_ids.is_empty() {
            all_leaves
        } else {
            target_ids
        };

        let prod_hosts: Vec<String> = target_ids
            .iter()
            .filter_map(|pid| tab.pane(pid))
            .filter(|p| p.is_production)
            .map(|p| format!("{} ({})", p.title, p.subtitle))
            .collect();

        if !prod_hosts.is_empty() {
            self.modal = Some(ActiveModal::ConfirmBroadcast(ConfirmBroadcastModal {
                tab_id: tab_id.to_string(),
                target_pane_ids: target_ids,
                production_hosts: prod_hosts,
            }));
            cx.notify();
            return;
        }

        tab.broadcast.selected_panes = target_ids.into_iter().collect();
        tab.broadcast.enabled = true;
        tab.sync_broadcast_sinks(cx);
        cx.notify();
    }

    pub fn confirm_enable_broadcast(
        &mut self,
        tab_id: &str,
        target_pane_ids: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.broadcast.selected_panes = target_pane_ids.into_iter().collect();
            tab.broadcast.enabled = !tab.broadcast.selected_panes.is_empty();
            tab.sync_broadcast_sinks(cx);
        }
        self.modal = None;
        cx.notify();
    }

    pub fn toggle_pane_in_broadcast(
        &mut self,
        tab_id: &str,
        pane_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
            return;
        };

        let adding = !tab.broadcast.is_pane_broadcasting(pane_id);
        let is_prod = tab.pane(pane_id).is_some_and(|p| p.is_production);

        if adding && is_prod {
            let mut next_targets: Vec<String> = if tab.broadcast.enabled {
                tab.broadcast.selected_panes.iter().cloned().collect()
            } else {
                Vec::new()
            };
            if !next_targets.iter().any(|id| id == pane_id) {
                next_targets.push(pane_id.to_string());
            }
            let prod_hosts: Vec<String> = next_targets
                .iter()
                .filter_map(|pid| tab.pane(pid))
                .filter(|p| p.is_production)
                .map(|p| format!("{} ({})", p.title, p.subtitle))
                .collect();
            self.modal = Some(ActiveModal::ConfirmBroadcast(ConfirmBroadcastModal {
                tab_id: tab_id.to_string(),
                target_pane_ids: next_targets,
                production_hosts: prod_hosts,
            }));
            cx.notify();
            return;
        }

        if !tab.broadcast.enabled {
            tab.broadcast.selected_panes.clear();
            tab.broadcast.selected_panes.insert(pane_id.to_string());
            tab.broadcast.enabled = true;
        } else {
            tab.broadcast.toggle_pane(pane_id);
        }
        tab.sync_broadcast_sinks(cx);
        cx.notify();
    }

    fn make_docker_panel(
        &self,
        session_id: String,
        host_label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<DockerPanelView>, Subscription) {
        let panel = cx.new(|cx| {
            DockerPanelView::new(
                self.core.clone(),
                self.rt.clone(),
                session_id,
                host_label,
                window,
                cx,
            )
        });
        let sub = cx.subscribe_in(
            &panel,
            window,
            |this, _, req: &DockerExecRequest, window, cx| {
                this.open_container_exec_tab(req.clone(), window, cx);
            },
        );
        (panel, sub)
    }

    pub fn open_container_exec_tab(
        &mut self,
        req: DockerExecRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cmd = match termivex_core::docker::build_exec_shell_cmd(req.runtime, &req.container_id)
        {
            Ok(c) => c,
            Err(e) => {
                self.banner_error = Some(e.to_string());
                cx.notify();
                return;
            }
        };

        let tab_id = Uuid::new_v4().to_string();
        let pane_id = Uuid::new_v4().to_string();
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
        let (docker_panel, docker_sub) =
            self.make_docker_panel(String::new(), req.host_label.clone(), window, cx);

        let title = req.container_name.clone();
        let subtitle = format!("{} exec @ {}", req.runtime.binary(), req.host_label);

        terminal.update(cx, |t, cx| {
            t.feed_status_line(
                &format!(
                    "\x1b[38;5;209m● Attaching shell to container {title} ({subtitle})...\x1b[0m\r\n"
                ),
                cx,
            );
            t.focus(window, cx);
        });

        let pane = TerminalPane {
            id: pane_id.clone(),
            session_id: None,
            title: title.clone(),
            subtitle: subtitle.clone(),
            kind: TabKind::ContainerExec {
                container_name: req.container_name.clone(),
            },
            status: TabStatus::Connecting,
            cwd: None,
            is_production: false,
            mux_notice_shown: false,
            server_status: PaneServerStatus::disabled(),
            reconnect_tx: None,
            recorder: None,
            terminal,
        };

        self.tabs.push(WorkspaceTab {
            id: tab_id.clone(),
            title,
            subtitle,
            layout: PaneNode::leaf(pane_id.clone()),
            panes: vec![pane],
            focused_pane_id: pane_id.clone(),
            broadcast: BroadcastState::default(),
            files_open: false,
            files_panel,
            docker_open: false,
            docker_panel,
            _docker_sub: docker_sub,
        });
        self.active_tab_id = Some(tab_id.clone());
        cx.notify();

        let core = self.core.clone();
        let rt = self.rt.clone();
        let source_sid = req.source_session_id;
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    core.ssh
                        .open_pty_command_on_session(
                            core.events.clone(),
                            &source_sid,
                            &cmd,
                            100,
                            30,
                            None,
                        )
                        .await
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == tab_id)
                    && let Some(pane) = tab.pane_mut(&pane_id)
                {
                    match res {
                        Ok(Ok(sid)) => {
                            pane.session_id = Some(sid.clone());
                            pane.status = TabStatus::Connected;
                            pane.terminal.update(cx, |t, cx| t.set_session_id(sid, cx));
                        }
                        Ok(Err(e)) => {
                            let msg = e.to_string();
                            pane.status = TabStatus::Error(msg.clone());
                            pane.terminal.update(cx, |t, cx| {
                                t.feed_status_line(
                                    &format!(
                                        "\r\n\x1b[31m✗ Container exec failed: {msg}\x1b[0m\r\n"
                                    ),
                                    cx,
                                );
                            });
                        }
                        Err(e) => {
                            pane.status = TabStatus::Error(e.to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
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
        let pane_id = Uuid::new_v4().to_string();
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
                let pane = TerminalPane {
                    id: pane_id.clone(),
                    session_id: Some(session_id),
                    title: title.clone(),
                    subtitle: subtitle.clone(),
                    kind: TabKind::Local { shell: shell_label },
                    status: TabStatus::Connected,
                    cwd,
                    is_production: false,
                    mux_notice_shown: false,
                    server_status: PaneServerStatus::disabled(),
                    reconnect_tx: None,
                    recorder: None,
                    terminal,
                };
                let (docker_panel, docker_sub) =
                    self.make_docker_panel(String::new(), title.clone(), window, cx);
                self.tabs.push(WorkspaceTab {
                    id: tab_id.clone(),
                    title,
                    subtitle,
                    layout: PaneNode::leaf(pane_id.clone()),
                    panes: vec![pane],
                    focused_pane_id: pane_id,
                    broadcast: BroadcastState::default(),
                    files_open: false,
                    files_panel,
                    docker_open: false,
                    docker_panel,
                    _docker_sub: docker_sub,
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
        let pane_id = Uuid::new_v4().to_string();
        let is_production = self.is_host_production(&host_id);
        let (status_enabled, status_poll) = self.host_status_bar_config(&host_id);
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

        let pane = TerminalPane {
            id: pane_id.clone(),
            session_id: None,
            title: title.clone(),
            subtitle: subtitle.clone(),
            kind: TabKind::Ssh {
                host_id: host_id.clone(),
            },
            status: TabStatus::Connecting,
            cwd: None,
            is_production,
            mux_notice_shown: false,
            server_status: PaneServerStatus::for_ssh(status_enabled, status_poll),
            reconnect_tx: None,
            recorder: None,
            terminal,
        };

        let (docker_panel, docker_sub) =
            self.make_docker_panel(String::new(), title.clone(), window, cx);
        self.tabs.push(WorkspaceTab {
            id: tab_id.clone(),
            title,
            subtitle,
            layout: PaneNode::leaf(pane_id.clone()),
            panes: vec![pane],
            focused_pane_id: pane_id.clone(),
            broadcast: BroadcastState::default(),
            files_open: false,
            files_panel,
            docker_open: false,
            docker_panel,
            _docker_sub: docker_sub,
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
                    let is_focused = tab.focused_pane_id == pane_id;
                    let mut connected_sid: Option<(String, Option<String>)> = None;
                    if let Some(pane) = tab.pane_mut(&pane_id) {
                        match res {
                            Ok(Ok(sid)) => {
                                pane.session_id = Some(sid.clone());
                                pane.status = TabStatus::Connected;
                                let hid = match &pane.kind {
                                    TabKind::Ssh { host_id } => Some(host_id.clone()),
                                    _ => None,
                                };
                                pane.terminal
                                    .update(cx, |t, cx| t.set_session_id(sid.clone(), cx));
                                connected_sid = Some((sid, hid));
                            }
                            Ok(Err(e)) => {
                                let msg = e.to_string();
                                pane.status = TabStatus::Error(msg.clone());
                                pane.terminal.update(cx, |t, cx| {
                                    t.feed_status_line(
                                        &format!(
                                            "\r\n\x1b[31m✗ Connection failed: {msg}\x1b[0m\r\n"
                                        ),
                                        cx,
                                    );
                                });
                            }
                            Err(e) => {
                                pane.status = TabStatus::Error(e.to_string());
                            }
                        }
                    }
                    if is_focused && let Some((sid, hid)) = connected_sid {
                        let host_title = tab.title.clone();
                        tab.files_panel
                            .update(cx, |fp, _| fp.set_session(sid.clone(), hid));
                        tab.docker_panel
                            .update(cx, |dp, _| dp.set_session(sid, host_title));
                    }
                    tab.sync_broadcast_sinks(cx);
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

    pub fn cancel_pane_reconnect(&mut self, tab_id: &str, pane_id: &str, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id)
            && let Some(pane) = tab.pane_mut(pane_id)
        {
            if let Some(tx) = pane.reconnect_tx.take() {
                let _ = tx.send(Some(ReconnectSignal::Cancel));
            }
            pane.status = TabStatus::Disconnected;
            pane.terminal.update(cx, |t, cx| {
                t.feed_status_line(
                    "\r\n\x1b[38;5;245m● Auto-reconnect cancelled\x1b[0m\r\n",
                    cx,
                );
            });
            cx.notify();
        }
    }

    pub fn trigger_pane_retry_now(&mut self, tab_id: &str, pane_id: &str, cx: &mut Context<Self>) {
        let existing_tx = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .and_then(|t| t.pane(pane_id))
            .and_then(|p| p.reconnect_tx.clone());
        if let Some(tx) = existing_tx {
            let _ = tx.send(Some(ReconnectSignal::RetryNow));
        } else {
            self.start_pane_reconnect(tab_id.to_string(), pane_id.to_string(), cx);
        }
    }

    pub fn start_pane_reconnect(
        &mut self,
        tab_id: String,
        pane_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
            return;
        };
        let Some(pane) = tab.pane_mut(&pane_id) else {
            return;
        };
        let host_id = match &pane.kind {
            TabKind::Ssh { host_id } => host_id.clone(),
            TabKind::SshConfig { alias } => format!("sshcfg:{alias}"),
            TabKind::Local { .. } | TabKind::ContainerExec { .. } | TabKind::Replay { .. } => {
                return;
            }
        };

        if let Some(prev_tx) = pane.reconnect_tx.take() {
            let _ = prev_tx.send(Some(ReconnectSignal::Cancel));
        }

        let (ctrl_tx, mut ctrl_rx) = tokio::sync::watch::channel::<Option<ReconnectSignal>>(None);
        pane.reconnect_tx = Some(ctrl_tx);
        pane.session_id = None;
        pane.status = TabStatus::Reconnecting {
            attempt: 1,
            retry_in_secs: None,
            last_error: None,
        };
        pane.terminal.update(cx, |t, cx| {
            t.feed_status_line(
                "\r\n\x1b[38;5;209m● Connection lost — reconnecting (scrollback preserved)...\x1b[0m\r\n",
                cx,
            );
        });
        tab.sync_broadcast_sinks(cx);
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
                        let pane = tab.pane_mut(&pane_id)?;
                        if matches!(pane.status, TabStatus::Disconnected) {
                            return None;
                        }
                        let last_err = match &pane.status {
                            TabStatus::Reconnecting { last_error, .. } => last_error.clone(),
                            _ => None,
                        };
                        pane.status = TabStatus::Reconnecting {
                            attempt,
                            retry_in_secs: None,
                            last_error: last_err,
                        };
                        cx.notify();
                        Some(pane.terminal.read(cx).current_grid_size())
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
                                let is_focused = tab.focused_pane_id == pane_id;
                                let mut hid_for_files: Option<String> = None;
                                if let Some(pane) = tab.pane_mut(&pane_id) {
                                    pane.session_id = Some(new_sid.clone());
                                    pane.status = TabStatus::Connected;
                                    pane.reconnect_tx = None;
                                    pane.server_status.in_flight = false;
                                    pane.server_status.last_cpu = None;
                                    pane.server_status.last_polled = None;
                                    hid_for_files = match &pane.kind {
                                        TabKind::Ssh { host_id } => Some(host_id.clone()),
                                        TabKind::SshConfig { alias } => {
                                            Some(format!("sshcfg:{alias}"))
                                        }
                                        TabKind::Local { .. }
                                        | TabKind::ContainerExec { .. }
                                        | TabKind::Replay { .. } => {
                                            None
                                        }
                                    };
                                    pane.terminal
                                        .update(cx, |t, cx| t.set_session_id(new_sid.clone(), cx));
                                }
                                if is_focused {
                                    let host_title = tab.title.clone();
                                    tab.files_panel.update(cx, |fp, _| {
                                        fp.set_session(new_sid.clone(), hid_for_files);
                                    });
                                    tab.docker_panel.update(cx, |dp, _| {
                                        dp.set_session(new_sid.clone(), host_title);
                                    });
                                }
                                tab.sync_broadcast_sinks(cx);
                                cx.notify();
                            }
                        });
                        break;
                    }
                    Ok(Err(e)) => {
                        let err_msg = e.to_string();
                        if err_msg.contains("Authentication cancelled by user") {
                            let _ = this.update(cx, |this, cx| {
                                if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == tab_id)
                                    && let Some(pane) = tab.pane_mut(&pane_id)
                                {
                                    pane.status = TabStatus::Disconnected;
                                    pane.reconnect_tx = None;
                                    pane.terminal.update(cx, |t, cx| {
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
                                        && let Some(pane) = tab.pane_mut(&pane_id)
                                    {
                                        pane.status = TabStatus::Reconnecting {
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
            if self.install_watch_tabs.remove(&tab_id) {
                self.refresh_agent_hub(cx);
            }
            if let Some(agent_sid) = self.tab_agent_sessions.remove(&tab_id) {
                self.core.broker.revoke_session(&agent_sid);
                self.refresh_agent_broker_state(cx);
            }
            let mut saved_any_recording = false;
            for pane in removed.panes {
                if let Some(rec) = pane.recorder
                    && let Ok(summary) = rec.stop()
                {
                    saved_any_recording = true;
                    self.banner_info = Some(format!(
                        "Saved session recording to {} ({} events) — view in Recordings tab.",
                        summary.path.display(),
                        summary.event_count
                    ));
                }
                if let Some(tx) = pane.reconnect_tx {
                    let _ = tx.send(Some(ReconnectSignal::Cancel));
                }
                if let Some(sid) = pane.session_id {
                    let core = self.core.clone();
                    self.rt.spawn(async move {
                        let _ = core.close_terminal(&sid).await;
                    });
                }
            }
            if saved_any_recording {
                self.refresh_recordings(cx);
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

    fn render_sidebar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let radii = window_corner_radii(window, cx);
        let active_agent_sessions = self.core.broker.active_session_count();
        let nav_items: [(NavSection, &str, IconName, Option<usize>); 8] = [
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
            (
                NavSection::Recordings,
                "Recordings",
                IconName::Video,
                Some(self.recordings.len()),
            ),
            (
                NavSection::Agents,
                "Agents",
                IconName::Bot,
                Some(active_agent_sessions),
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
            .rounded_bl(radii.bottom_left)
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
                                div()
                                    .id("toggle-sidebar")
                                    .w(px(26.))
                                    .h(px(26.))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|d| d.bg(theme::c(theme::RAISED)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sidebar_collapsed = !this.sidebar_collapsed;
                                        cx.notify();
                                    }))
                                    .child(theme::icon(
                                        if self.sidebar_collapsed {
                                            IconName::PanelLeftOpen
                                        } else {
                                            IconName::PanelLeftClose
                                        },
                                        15.0,
                                        theme::MUTED,
                                    )),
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
                            .relative()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px_2p5()
                            .py_2()
                            .rounded_lg()
                            .border_1()
                            .border_color(if is_active {
                                theme::c(theme::LINE_STRONG)
                            } else {
                                theme::c(theme::CHROME)
                            })
                            .cursor_pointer()
                            .text_sm()
                            .font_weight(if is_active {
                                FontWeight::SEMIBOLD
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
                                if sec == NavSection::Recordings {
                                    this.refresh_recordings(cx);
                                } else if sec == NavSection::Agents {
                                    this.refresh_agent_broker_state(cx);
                                    this.refresh_agent_hub(cx);
                                }
                                cx.notify();
                            }))
                            .when(is_active, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .left(px(0.))
                                        .w(px(3.))
                                        .h(px(16.))
                                        .rounded_r_full()
                                        .bg(theme::c(theme::ACCENT)),
                                )
                            })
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
                        .child({
                            let (sync_badge, sync_icon_color, sync_badge_color) =
                                match &self.sync_status {
                                    Some((kind, last_ts)) => {
                                        let tag = match kind {
                                            SyncBackendKind::S3 => "S3",
                                            SyncBackendKind::WebDav => "DAV",
                                            SyncBackendKind::Git => "Git",
                                        };
                                        if last_ts.is_some() {
                                            (tag, theme::OK_SOFT, theme::OK_SOFT)
                                        } else {
                                            (tag, theme::ACCENT_SOFT, theme::ACCENT_SOFT)
                                        }
                                    }
                                    None => ("E2EE", theme::MUTED, theme::FAINT),
                                };
                            div()
                                .id("vault-cloud-sync-row")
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
                                    this.open_cloud_sync_modal(window, cx);
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(theme::icon(IconName::Cloud, 13.0, sync_icon_color))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::c(theme::SOFT))
                                                .child("Cloud Sync"),
                                        ),
                                )
                                .child(
                                    div()
                                        .font_family(theme::mono_font())
                                        .text_xs()
                                        .text_color(theme::c(sync_badge_color))
                                        .child(sync_badge),
                                )
                        })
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
                                    Button::new("collapsed-sync-btn")
                                        .ghost()
                                        .xsmall()
                                        .icon(Icon::new(IconName::Cloud))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_cloud_sync_modal(window, cx);
                                        })),
                                )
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

    fn render_pane_node(
        &self,
        tab_idx: usize,
        node: &PaneNode,
        path_id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = &self.tabs[tab_idx];
        let tab_id = tab.id.clone();

        match node {
            PaneNode::Split {
                id,
                axis,
                first,
                second,
            } => {
                let first_el = self.render_pane_node(tab_idx, first, &format!("{path_id}L"), cx);
                let second_el = self.render_pane_node(tab_idx, second, &format!("{path_id}R"), cx);
                let resizer_id = SharedString::from(format!("split-{id}"));
                match axis {
                    SplitAxis::Horizontal => h_resizable(resizer_id)
                        .child(resizable_panel().child(first_el))
                        .child(resizable_panel().child(second_el))
                        .into_any_element(),
                    SplitAxis::Vertical => v_resizable(resizer_id)
                        .child(resizable_panel().child(first_el))
                        .child(resizable_panel().child(second_el))
                        .into_any_element(),
                }
            }
            PaneNode::Leaf(pane_id) => {
                let Some(pane) = tab.pane(pane_id) else {
                    return div().size_full().into_any_element();
                };
                let is_multi_pane = tab.panes.len() > 1;
                let is_focused = tab.focused_pane_id == pane.id;
                let is_broadcasting = tab.broadcast.is_pane_broadcasting(&pane.id);
                let pane_status_color = match &pane.status {
                    TabStatus::Connected => theme::OK,
                    TabStatus::Connecting | TabStatus::Reconnecting { .. } => theme::WARN,
                    TabStatus::Disconnected => theme::MUTED,
                    TabStatus::Error(_) => theme::DANGER,
                };
                let reconnecting_info = match &pane.status {
                    TabStatus::Reconnecting {
                        attempt,
                        retry_in_secs,
                        last_error,
                    } => Some((*attempt, *retry_in_secs, last_error.clone())),
                    _ => None,
                };

                let tid_focus = tab_id.clone();
                let pid_focus = pane.id.clone();
                let tid_bcast = tab_id.clone();
                let pid_bcast = pane.id.clone();
                let tid_close = tab_id.clone();
                let pid_close = pane.id.clone();
                let tid_retry = tab_id.clone();
                let pid_retry = pane.id.clone();
                let tid_cancel = tab_id.clone();
                let pid_cancel = pane.id.clone();

                let mut container = div()
                    .id(SharedString::from(format!("pane-{}", pane.id)))
                    .relative()
                    .flex()
                    .flex_col()
                    .size_full()
                    .overflow_hidden()
                    .bg(theme::c(theme::CANVAS))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            let already_focused = this
                                .tabs
                                .iter()
                                .find(|t| t.id == tid_focus)
                                .is_some_and(|t| t.focused_pane_id == pid_focus);
                            if !already_focused {
                                this.focus_pane(&tid_focus, &pid_focus, window, cx);
                            }
                        }),
                    );

                if is_multi_pane {
                    container = if is_broadcasting {
                        container.border_2().border_color(theme::c(theme::WARN))
                    } else if is_focused {
                        container.border_1().border_color(theme::c(theme::ACCENT))
                    } else {
                        container
                            .border_1()
                            .border_color(theme::c(theme::LINE_SUBTLE))
                    };
                }

                container
                    .when(is_multi_pane, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .h(px(28.))
                                .px_2p5()
                                .flex_shrink_0()
                                .bg(if is_broadcasting {
                                    theme::hsla(theme::WARN).opacity(0.14)
                                } else if is_focused {
                                    theme::hsla(theme::SURFACE)
                                } else {
                                    theme::hsla(theme::CHROME)
                                })
                                .border_b_1()
                                .border_color(if is_broadcasting {
                                    theme::c(theme::WARN)
                                } else {
                                    theme::c(theme::LINE_SUBTLE)
                                })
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
                                                .flex_shrink_0()
                                                .rounded_full()
                                                .bg(theme::c(pane_status_color)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(if is_focused {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(theme::c(if is_focused {
                                                    theme::FG
                                                } else {
                                                    theme::SOFT
                                                }))
                                                .truncate()
                                                .child(pane.title.clone()),
                                        )
                                        .when(pane.is_production, |d| {
                                            d.child(
                                                div()
                                                    .px_1()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .flex_shrink_0()
                                                    .bg(theme::hsla(theme::DANGER).opacity(0.20))
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(theme::DANGER_SOFT))
                                                    .child("PROD"),
                                            )
                                        })
                                        .when(pane.recorder.is_some(), |d| {
                                            let elapsed = pane
                                                .recorder
                                                .as_ref()
                                                .map(|r| format_recording_timer(r.elapsed_secs()))
                                                .unwrap_or_default();
                                            d.child(
                                                div()
                                                    .px_1()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .flex_shrink_0()
                                                    .bg(theme::hsla(theme::DANGER).opacity(0.28))
                                                    .font_family(theme::mono_font())
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(theme::DANGER_SOFT))
                                                    .child(format!("REC {elapsed}")),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1p5()
                                        .flex_shrink_0()
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "pane-bcast-{}",
                                                    pane.id
                                                )))
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .gap_1()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_md()
                                                .cursor_pointer()
                                                .bg(if is_broadcasting {
                                                    theme::hsla(theme::WARN).opacity(0.24)
                                                } else {
                                                    theme::hsla(theme::SURFACE)
                                                })
                                                .border_1()
                                                .border_color(if is_broadcasting {
                                                    theme::c(theme::WARN)
                                                } else {
                                                    theme::c(theme::LINE_SUBTLE)
                                                })
                                                .hover(|s| s.border_color(theme::c(theme::WARN)))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_pane_in_broadcast(
                                                        &tid_bcast, &pid_bcast, cx,
                                                    );
                                                    cx.stop_propagation();
                                                }))
                                                .child(theme::icon(
                                                    IconName::Radio,
                                                    10.0,
                                                    if is_broadcasting {
                                                        theme::WARN_SOFT
                                                    } else {
                                                        theme::MUTED
                                                    },
                                                ))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(if is_broadcasting {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::NORMAL
                                                        })
                                                        .text_color(theme::c(if is_broadcasting {
                                                            theme::WARN_SOFT
                                                        } else {
                                                            theme::MUTED
                                                        }))
                                                        .child("BCAST"),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "pane-close-{}",
                                                    pane.id
                                                )))
                                                .w(px(20.))
                                                .h(px(20.))
                                                .rounded_md()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::c(theme::RAISED)))
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.close_pane(
                                                            &tid_close,
                                                            &pid_close,
                                                            Some(window),
                                                            cx,
                                                        );
                                                        cx.stop_propagation();
                                                    },
                                                ))
                                                .child(theme::icon(
                                                    IconName::X,
                                                    11.0,
                                                    theme::MUTED,
                                                )),
                                        ),
                                ),
                        )
                    })
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .size_full()
                            .overflow_hidden()
                            .child(pane.terminal.clone())
                            .when_some(reconnecting_info, |d, (attempt, retry_in, last_err)| {
                                let detail = match retry_in {
                                    Some(secs) => {
                                        format!("Retrying in {secs}s · scrollback preserved")
                                    }
                                    None => "Connecting… · scrollback preserved".into(),
                                };
                                d.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "reconnecting-overlay-{}",
                                            pane.id
                                        )))
                                        .absolute()
                                        .top_3()
                                        .right_4()
                                        .w(px(320.))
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
                                                    Button::new(SharedString::from(format!(
                                                        "reconn-cancel-{}",
                                                        pane.id
                                                    )))
                                                    .hd_outline()
                                                    .hd_compact()
                                                    .label("Cancel")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.cancel_pane_reconnect(
                                                            &tid_cancel,
                                                            &pid_cancel,
                                                            cx,
                                                        );
                                                    })),
                                                )
                                                .child(
                                                    Button::new(SharedString::from(format!(
                                                        "reconn-retry-{}",
                                                        pane.id
                                                    )))
                                                    .primary()
                                                    .hd_compact()
                                                    .icon(Icon::new(IconName::RefreshCw))
                                                    .label("Retry Now")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.trigger_pane_retry_now(
                                                            &tid_retry, &pid_retry, cx,
                                                        );
                                                    })),
                                                ),
                                        ),
                                )
                            }),
                    )
                    .into_any_element()
            }
        }
    }

    fn render_terminal_workspace(
        &self,
        tab_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let radii = window_corner_radii(window, cx);
        let tab = &self.tabs[tab_idx];
        let tab_id = tab.id.clone();
        let tab_id_files = tab.id.clone();
        let tab_id_docker = tab.id.clone();
        let tab_id_proj = tab.id.clone();
        let tab_id_split_h = tab.id.clone();
        let tab_id_split_v = tab.id.clone();
        let tab_id_split_host = tab.id.clone();
        let tab_id_bcast = tab.id.clone();
        let tab_id_bcast_stop = tab.id.clone();
        let tab_id_rec = tab.id.clone();
        let files_open = tab.files_open;
        let files_panel = tab.files_panel.clone();
        let docker_open = tab.docker_open;
        let docker_panel = tab.docker_panel.clone();
        let all_leaves = tab.layout.leaf_ids();
        let pane_count = tab.panes.len();
        let bcast_enabled = tab.broadcast.enabled;
        let bcast_count = tab.broadcast.active_count(&all_leaves);
        let bcast_includes_prod = bcast_enabled
            && tab
                .panes
                .iter()
                .any(|p| p.is_production && tab.broadcast.is_pane_broadcasting(&p.id));

        let focused = tab.focused_pane();
        let focused_pane_id = focused.map(|p| p.id.clone()).unwrap_or_default();
        let focused_title = focused
            .map(|p| p.title.clone())
            .unwrap_or_else(|| tab.title.clone());
        let focused_subtitle = focused
            .and_then(|p| p.cwd.clone().or_else(|| Some(p.subtitle.clone())))
            .unwrap_or_else(|| tab.subtitle.clone());
        let focused_is_prod = focused.is_some_and(|p| p.is_production);
        let focused_is_local = focused.is_some_and(|p| matches!(p.kind, TabKind::Local { .. }));
        let focused_status = focused
            .map(|p| p.status.clone())
            .unwrap_or(TabStatus::Disconnected);
        let status_color = match &focused_status {
            TabStatus::Connected => theme::OK,
            TabStatus::Connecting | TabStatus::Reconnecting { .. } => theme::WARN,
            TabStatus::Disconnected => theme::MUTED,
            TabStatus::Error(_) => theme::DANGER,
        };
        let is_ssh_pane = focused
            .is_some_and(|p| matches!(p.kind, TabKind::Ssh { .. } | TabKind::SshConfig { .. }));
        let can_manual_reconnect = is_ssh_pane
            && matches!(
                focused_status,
                TabStatus::Disconnected | TabStatus::Error(_)
            );

        let term_clear = focused.map(|p| p.terminal.clone());
        let term_search = focused.map(|p| p.terminal.clone());
        let term_paste = focused.map(|p| p.terminal.clone());
        let focused_rec_elapsed =
            focused.and_then(|p| p.recorder.as_ref().map(|r| r.elapsed_secs()));
        let tab_id_reconn = tab_id.clone();
        let pane_id_reconn = focused_pane_id.clone();
        let status_bar_state = focused
            .filter(|p| {
                is_ssh_pane
                    && matches!(p.status, TabStatus::Connected)
                    && p.server_status.enabled
                    && !p.server_status.unsupported_os
            })
            .map(|p| (p.server_status.poll_secs, p.server_status.snapshot.clone()));
        let tab_id_poll = tab_id.clone();
        let pane_id_poll = focused_pane_id.clone();
        let tab_id_hide_sb = tab_id.clone();
        let pane_id_hide_sb = focused_pane_id.clone();

        let pane_tree_el = self.render_pane_node(tab_idx, &tab.layout, "root", cx);

        div()
            .flex_1()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::c(theme::CANVAS))
            .rounded_bl(radii.bottom_left)
            .when(!self.agent_drawer.open, |d| {
                d.rounded_br(radii.bottom_right)
            })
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
                                    .child(focused_title),
                            )
                            .when(focused_is_prod, |d| {
                                d.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_md()
                                        .flex_shrink_0()
                                        .bg(theme::hsla(theme::DANGER).opacity(0.20))
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::c(theme::DANGER_SOFT))
                                        .child("PROD"),
                                )
                            })
                            .when(pane_count > 1, |d| {
                                d.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_md()
                                        .flex_shrink_0()
                                        .bg(theme::c(theme::SURFACE))
                                        .border_1()
                                        .border_color(theme::c(theme::LINE_SUBTLE))
                                        .text_xs()
                                        .text_color(theme::c(theme::MUTED))
                                        .child(format!("{pane_count} panes")),
                                )
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(theme::mono_font())
                                    .text_color(theme::c(theme::MUTED))
                                    .truncate()
                                    .child(focused_subtitle),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .when(can_manual_reconnect, |d| {
                                d.child(
                                    Button::new(SharedString::from(format!(
                                        "ws-reconn-{pane_id_reconn}"
                                    )))
                                    .primary()
                                    .hd_compact()
                                    .icon(Icon::new(IconName::RefreshCw))
                                    .label("Reconnect")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.start_pane_reconnect(
                                            tab_id_reconn.clone(),
                                            pane_id_reconn.clone(),
                                            cx,
                                        );
                                    })),
                                )
                            })
                            .child(
                                Button::new("ws-split-h")
                                    .ghost()
                                    .hd_compact()
                                    .icon(Icon::new(IconName::Columns2))
                                    .label("Split →")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.split_focused_pane(
                                            &tab_id_split_h,
                                            SplitAxis::Horizontal,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("ws-split-v")
                                    .ghost()
                                    .hd_compact()
                                    .icon(Icon::new(IconName::Rows2))
                                    .label("Split ↓")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.split_focused_pane(
                                            &tab_id_split_v,
                                            SplitAxis::Vertical,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("ws-split-host")
                                    .ghost()
                                    .hd_compact()
                                    .icon(Icon::new(IconName::Server))
                                    .label("Split Host")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_split_host_picker(
                                            tab_id_split_host.clone(),
                                            SplitAxis::Horizontal,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                div()
                                    .w(px(1.))
                                    .h(px(16.))
                                    .mx_0p5()
                                    .bg(theme::c(theme::LINE)),
                            )
                            .when(pane_count >= 2, |d| {
                                d.child(
                                    Button::new(SharedString::from(format!(
                                        "ws-bcast-{tab_id_bcast}"
                                    )))
                                    .with_variant(if bcast_enabled {
                                        gpui_kit::component::button::ButtonVariant::Primary
                                    } else {
                                        gpui_kit::component::button::ButtonVariant::Secondary
                                    })
                                    .when(!bcast_enabled, |b| {
                                        b.border_1().border_color(theme::c(theme::LINE_STRONG))
                                    })
                                    .hd_compact()
                                    .icon(Icon::new(IconName::Radio))
                                    .label(if bcast_enabled {
                                        format!("Broadcast ({bcast_count})")
                                    } else {
                                        "Broadcast".into()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_broadcast(&tab_id_bcast, cx);
                                    })),
                                )
                            })
                            .when_some(term_search, |d, ts| {
                                d.child(
                                    Button::new("ws-find")
                                        .ghost()
                                        .hd_compact()
                                        .icon(Icon::new(IconName::Search))
                                        .label("Find")
                                        .on_click(cx.listener(move |_, _, window, cx| {
                                            ts.update(cx, |t, cx| t.toggle_search(window, cx));
                                        })),
                                )
                            })
                            .when_some(term_paste, |d, tp| {
                                d.child(
                                    Button::new("ws-paste")
                                        .ghost()
                                        .hd_compact()
                                        .icon(Icon::new(IconName::Clipboard))
                                        .label("Paste")
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            tp.update(cx, |t, cx| t.smart_paste(cx));
                                        })),
                                )
                            })
                            .when_some(term_clear, |d, tc| {
                                d.child(
                                    Button::new("ws-clear")
                                        .ghost()
                                        .hd_compact()
                                        .icon(Icon::new(IconName::Eraser))
                                        .label("Clear")
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            tc.update(cx, |t, cx| t.clear(cx));
                                        })),
                                )
                            })
                            .child(if let Some(secs) = focused_rec_elapsed {
                                Button::new(SharedString::from(format!("ws-rec-{tab_id_rec}")))
                                    .danger()
                                    .hd_compact()
                                    .icon(Icon::new(IconName::Video))
                                    .label(format!("REC · {}", format_recording_timer(secs)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.toggle_focused_pane_recording(&tab_id_rec, window, cx);
                                    }))
                            } else {
                                Button::new(SharedString::from(format!("ws-rec-{tab_id_rec}")))
                                    .ghost()
                                    .hd_compact()
                                    .icon(Icon::new(IconName::Video))
                                    .label("Record")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.toggle_focused_pane_recording(&tab_id_rec, window, cx);
                                    }))
                            })
                            .when(focused_is_local, |d| {
                                d.child(
                                    Button::new("ws-save-project")
                                        .ghost()
                                        .hd_compact()
                                        .icon(Icon::new(IconName::FolderPlus))
                                        .label("Save Project")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let cwd = this
                                                .tabs
                                                .iter()
                                                .find(|t| t.id == tab_id_proj)
                                                .and_then(|t| t.focused_pane())
                                                .and_then(|p| p.cwd.clone());
                                            this.open_project_form(None, cwd, window, cx);
                                        })),
                                )
                            })
                            .child(
                                div()
                                    .w(px(1.))
                                    .h(px(16.))
                                    .mx_0p5()
                                    .bg(theme::c(theme::LINE)),
                            )
                            .when(is_ssh_pane, |d| {
                                d.child(
                                    Button::new(SharedString::from(format!(
                                        "ws-docker-{tab_id_docker}"
                                    )))
                                    .with_variant(if docker_open {
                                        gpui_kit::component::button::ButtonVariant::Primary
                                    } else {
                                        gpui_kit::component::button::ButtonVariant::Secondary
                                    })
                                    .when(!docker_open, |b| {
                                        b.border_1().border_color(theme::c(theme::LINE_STRONG))
                                    })
                                    .hd_compact()
                                    .icon(Icon::new(IconName::Box))
                                    .label("Docker")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_tab_docker_panel(&tab_id_docker, cx);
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
                                    .when(!files_open, |b| {
                                        b.border_1().border_color(theme::c(theme::LINE_STRONG))
                                    })
                                    .hd_compact()
                                    .icon(Icon::new(IconName::FolderOpen))
                                    .label("Files")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_tab_files_panel(&tab_id_files, cx);
                                    })),
                            ),
                    ),
            )
            // High-visibility Broadcast Input Banner
            .when(bcast_enabled, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_3()
                        .py_1p5()
                        .bg(theme::hsla(theme::WARN).opacity(0.18))
                        .border_b_1()
                        .border_color(theme::c(theme::WARN))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(theme::icon(IconName::Radio, 14.0, theme::WARN_SOFT))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::c(theme::WARN_SOFT))
                                        .child(format!(
                                            "Broadcasting to {bcast_count} {}",
                                            if bcast_count == 1 { "pane" } else { "panes" }
                                        )),
                                )
                                .when(bcast_includes_prod, |d| {
                                    d.child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_md()
                                            .bg(theme::hsla(theme::DANGER).opacity(0.28))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::c(theme::DANGER_SOFT))
                                            .child("INCLUDES PRODUCTION"),
                                    )
                                })
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::c(theme::SOFT))
                                        .child("· Click BCAST on any pane to include/exclude"),
                                ),
                        )
                        .child(
                            Button::new("ws-bcast-stop-banner")
                                .danger()
                                .hd_compact()
                                .icon(Icon::new(IconName::X))
                                .label("Stop Broadcast (Ctrl+Shift+I)")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_broadcast(&tab_id_bcast_stop, cx);
                                })),
                        ),
                )
            })
            // Split Panes Tree + optional Files Panel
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
                                    .child(resizable_panel().child(pane_tree_el))
                                    .child(resizable_panel().size(px(420.)).child(files_panel)),
                            )
                            .into_any_element()
                    } else if docker_open {
                        div()
                            .size_full()
                            .overflow_hidden()
                            .child(
                                h_resizable("term-docker-split")
                                    .child(resizable_panel().child(pane_tree_el))
                                    .child(resizable_panel().size(px(400.)).child(docker_panel)),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .size_full()
                            .overflow_hidden()
                            .child(pane_tree_el)
                            .into_any_element()
                    }),
            )
            // Compact Linux Server Status Bar (auto-hides on non-Linux / local / opt-out)
            .when_some(status_bar_state, |d, (poll_secs, snap_opt)| {
                let pct_color = |pct: f32| -> u32 {
                    if pct >= 90.0 {
                        theme::DANGER_SOFT
                    } else if pct >= 70.0 {
                        theme::WARN_SOFT
                    } else {
                        theme::OK_SOFT
                    }
                };
                d.child(
                    div()
                        .h(px(26.))
                        .flex_shrink_0()
                        .px_3()
                        .bg(theme::c(theme::CHROME))
                        .rounded_bl(radii.bottom_left)
                        .when(!self.agent_drawer.open, |d| {
                            d.rounded_br(radii.bottom_right)
                        })
                        .border_t_1()
                        .border_color(theme::c(theme::LINE_SUBTLE))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(if let Some(snap) = snap_opt {
                            let cpu_text = match snap.cpu_pct {
                                Some(c) => format!("{c:.0}%"),
                                None => "…".into(),
                            };
                            let cpu_col = snap.cpu_pct.map(pct_color).unwrap_or(theme::MUTED);
                            let mem_col = pct_color(snap.mem_pct);
                            let disk_col = pct_color(snap.disk_pct);
                            let cpu_fill_w = snap
                                .cpu_pct
                                .map(|p| (p.clamp(0.0, 100.0) / 100.0) * 26.0)
                                .unwrap_or(0.0);
                            let mem_fill_w = (snap.mem_pct.clamp(0.0, 100.0) / 100.0) * 26.0;
                            let disk_fill_w = (snap.disk_pct.clamp(0.0, 100.0) / 100.0) * 26.0;
                            let mini_bar = |fill_w: f32, col: u32| {
                                div()
                                    .w(px(26.))
                                    .h(px(4.))
                                    .rounded_full()
                                    .bg(theme::c(theme::SURFACE))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .w(px(fill_w.max(2.0)))
                                            .h_full()
                                            .rounded_full()
                                            .bg(theme::c(col)),
                                    )
                            };
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .font_family(theme::mono_font())
                                .text_xs()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div().text_color(theme::c(theme::FAINT)).child("CPU"),
                                        )
                                        .child(mini_bar(cpu_fill_w, cpu_col))
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::c(cpu_col))
                                                .child(cpu_text),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div().text_color(theme::c(theme::FAINT)).child("RAM"),
                                        )
                                        .child(mini_bar(mem_fill_w, mem_col))
                                        .child(div().text_color(theme::c(mem_col)).child(format!(
                                            "{}/{} ({:.0}%)",
                                            format_bytes_compact(snap.mem_used_bytes),
                                            format_bytes_compact(snap.mem_total_bytes),
                                            snap.mem_pct
                                        ))),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div().text_color(theme::c(theme::FAINT)).child("DISK"),
                                        )
                                        .child(mini_bar(disk_fill_w, disk_col))
                                        .child(div().text_color(theme::c(disk_col)).child(
                                            format!(
                                                "{}/{} ({:.0}%)",
                                                format_bytes_compact(snap.disk_used_bytes),
                                                format_bytes_compact(snap.disk_total_bytes),
                                                snap.disk_pct
                                            ),
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div().text_color(theme::c(theme::FAINT)).child("LOAD"),
                                        )
                                        .child(div().text_color(theme::c(theme::SOFT)).child(
                                            format!(
                                                "{:.2} {:.2} {:.2}",
                                                snap.load_1m, snap.load_5m, snap.load_15m
                                            ),
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .child(div().text_color(theme::c(theme::FAINT)).child("UP"))
                                        .child(
                                            div()
                                                .text_color(theme::c(theme::SOFT))
                                                .child(format_uptime_compact(snap.uptime_secs)),
                                        ),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .text_xs()
                                .text_color(theme::c(theme::FAINT))
                                .child("Probing Linux server telemetry…")
                                .into_any_element()
                        })
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1p5()
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("sb-poll-{pane_id_poll}")))
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(theme::c(theme::SURFACE))
                                        .border_1()
                                        .border_color(theme::c(theme::LINE_SUBTLE))
                                        .cursor_pointer()
                                        .font_family(theme::mono_font())
                                        .text_xs()
                                        .text_color(theme::c(theme::MUTED))
                                        .hover(|s| s.text_color(theme::c(theme::FG)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(t) =
                                                this.tabs.iter_mut().find(|t| t.id == tab_id_poll)
                                                && let Some(p) = t.pane_mut(&pane_id_poll)
                                            {
                                                p.server_status.poll_secs =
                                                    match p.server_status.poll_secs {
                                                        2 => 3,
                                                        3 => 5,
                                                        5 => 10,
                                                        _ => 2,
                                                    };
                                                cx.notify();
                                            }
                                        }))
                                        .child(format!("{poll_secs}s")),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "sb-hide-{pane_id_hide_sb}"
                                        )))
                                        .w(px(18.))
                                        .h(px(18.))
                                        .rounded_sm()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::c(theme::SURFACE)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(t) = this
                                                .tabs
                                                .iter_mut()
                                                .find(|t| t.id == tab_id_hide_sb)
                                                && let Some(p) = t.pane_mut(&pane_id_hide_sb)
                                            {
                                                p.server_status.enabled = false;
                                                cx.notify();
                                            }
                                        }))
                                        .child(theme::icon(IconName::X, 10.0, theme::FAINT)),
                                ),
                        ),
                )
            })
    }
}

impl Render for TermivexApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.pending_ipc_actions.is_empty() {
            let actions = std::mem::take(&mut self.pending_ipc_actions);
            for act in actions {
                self.handle_ipc_action(act, window, cx);
            }
        }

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

        self.sync_banner_auto_dismiss(cx);

        let active_tab_index = self
            .active_tab_id
            .as_ref()
            .and_then(|id| self.tabs.iter().position(|t| &t.id == id));

        let in_vault = active_tab_index.is_none();

        let title_bar = TitleBar::new()
            .h(px(44.))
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
                    .pr_2()
                    .w_full()
                    .h_full()
                    .min_w_0()
                    .overflow_hidden()
                    // Left interactive cluster: occluded from TitleBar's `WindowControlArea::Drag`
                    // so Windows 11 WM_NCHITTEST treats Logo, Tabs, Close buttons, and '+' as
                    // interactive client controls (`HTCLIENT`) instead of `HTCAPTION` drag area.
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .overflow_hidden()
                            .occlude()
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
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
                                        this.agent_drawer.full_screen = false;
                                        this.sidebar_collapsed = false;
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
                                let dot_color = match tab.aggregate_status() {
                                    TabStatus::Connected => theme::OK,
                                    TabStatus::Connecting | TabStatus::Reconnecting { .. } => {
                                        theme::WARN
                                    }
                                    TabStatus::Disconnected => theme::MUTED,
                                    TabStatus::Error(_) => theme::DANGER,
                                };
                                let tab_icon = match tab.primary_kind() {
                                    TabKind::Local { .. } => IconName::Terminal,
                                    TabKind::Ssh { .. } | TabKind::SshConfig { .. } => {
                                        IconName::Server
                                    }
                                    TabKind::ContainerExec { .. } => IconName::Box,
                                    TabKind::Replay { .. } => IconName::Video,
                                };
                                let pane_count = tab.panes.len();
                                let bcast_on = tab.broadcast.enabled;
                                div()
                                    .id(SharedString::from(format!("top-tab-{}", tab.id)))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .flex_shrink_0()
                                    .h(px(28.))
                                    .max_w(px(210.))
                                    .gap_1p5()
                                    .px_2p5()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(if bcast_on {
                                        theme::c(theme::WARN)
                                    } else if is_active {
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
                                        this.agent_drawer.full_screen = false;
                                        if let Some(t) = this.tabs.iter().find(|x| x.id == id_sel)
                                            && let Some(pane) = t.focused_pane()
                                        {
                                            let term = pane.terminal.clone();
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
                                        if bcast_on { IconName::Radio } else { tab_icon },
                                        12.0,
                                        if bcast_on {
                                            theme::WARN_SOFT
                                        } else if is_active {
                                            theme::SOFT
                                        } else {
                                            theme::MUTED
                                        },
                                    ))
                                    .child(div().truncate().child(if pane_count > 1 {
                                        format!("{} ({pane_count})", tab.title)
                                    } else {
                                        tab.title.clone()
                                    }))
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("close-tab-{}", tab.id)))
                                            .w(px(18.))
                                            .h(px(18.))
                                            .rounded_sm()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .flex_shrink_0()
                                            .cursor_pointer()
                                            .hover(|d| d.bg(theme::c(theme::RAISED)))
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
                                    .hd_icon()
                                    .icon(Icon::new(IconName::Plus))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_local_shell_tab(None, None, None, window, cx);
                                    })),
                            ),
                    )
                    // Non-occluded spacer so empty titlebar area stays draggable & double-click maximizable
                    .child(div().flex_1().min_w(px(24.)).h_full())
                    // Right-aligned titlebar controls: Emergency Stop (only when an agent is actively running/open) + Agents Mode + Right Sidebar icon
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .flex_shrink_0()
                            .occlude()
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
                            .when(
                                self.agent_drawer.threads.iter().any(|t| t.streaming)
                                    || !self.tab_agent_sessions.is_empty(),
                                |d| {
                                    d.child(
                                        Button::new("top-agent-kill-switch")
                                            .danger()
                                            .hd_compact()
                                            .icon(Icon::new(IconName::OctagonX))
                                            .label("Stop Agents")
                                            .tooltip("Emergency Kill Switch (Ctrl+Shift+K): cancel running agents & revoke broker tokens")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.trigger_agent_kill_switch(cx);
                                            })),
                                    )
                                },
                            )
                            .child({
                                let fs_active = self.agent_drawer.full_screen;
                                let drawer_open = self.agent_drawer.open && !fs_active;
                                let any_streaming =
                                    self.agent_drawer.threads.iter().any(|t| t.streaming);
                                div()
                                    .relative()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .h(px(28.))
                                    .p(px(2.))
                                    .gap(px(2.))
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(if fs_active || drawer_open {
                                        theme::hsla(theme::ACCENT).opacity(0.45)
                                    } else {
                                        theme::c(theme::LINE).into()
                                    })
                                    .bg(theme::c(theme::CHROME))
                                    .child(
                                        Button::new("top-toggle-agent-drawer")
                                            .with_variant(if drawer_open {
                                                gpui_kit::component::button::ButtonVariant::Primary
                                            } else {
                                                gpui_kit::component::button::ButtonVariant::Ghost
                                            })
                                            .hd_compact()
                                            .h(px(22.))
                                            .px_2()
                                            .rounded_md()
                                            .icon(Icon::new(IconName::Bot))
                                            .label("Agent")
                                            .tooltip(if fs_active {
                                                "Dock AI Agent as Right Sidebar (Ctrl+Shift+A)"
                                            } else if drawer_open {
                                                "Hide AI Agent Sidebar (Ctrl+Shift+A)"
                                            } else {
                                                "Show AI Agent Sidebar (Ctrl+Shift+A)"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.agent_drawer.full_screen {
                                                    this.agent_drawer.full_screen = false;
                                                    this.agent_drawer.open = true;
                                                    this.schedule_chat_scroll_to_bottom(cx);
                                                    cx.notify();
                                                } else {
                                                    this.toggle_agent_drawer(cx);
                                                }
                                            })),
                                    )
                                    .child(
                                        Button::new("top-toggle-agents-fullscreen")
                                            .with_variant(if fs_active {
                                                gpui_kit::component::button::ButtonVariant::Primary
                                            } else {
                                                gpui_kit::component::button::ButtonVariant::Ghost
                                            })
                                            .hd_compact()
                                            .w(px(26.))
                                            .h(px(22.))
                                            .px_0()
                                            .rounded_md()
                                            .icon(Icon::new(IconName::Columns2))
                                            .tooltip(if fs_active {
                                                "Exit Full-Screen Agents Mode"
                                            } else {
                                                "Open Full-Screen Agents Mode (threads + chat)"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.agent_drawer.full_screen {
                                                    this.agent_drawer.full_screen = false;
                                                    cx.notify();
                                                } else {
                                                    this.open_agents_fullscreen_mode(cx);
                                                }
                                            })),
                                    )
                                    .when(any_streaming, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .top(px(2.))
                                                .left(px(2.))
                                                .w(px(6.))
                                                .h(px(6.))
                                                .rounded_full()
                                                .bg(theme::c(theme::WARN)),
                                        )
                                    })
                            }),
                    ),
            );

        let radii = window_corner_radii(window, cx);

        let main_body: AnyElement = if let Some(idx) = active_tab_index {
            self.render_terminal_workspace(idx, window, cx)
                .into_any_element()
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
                NavSection::Recordings => {
                    self.render_recordings_view(window, cx).into_any_element()
                }
                NavSection::Agents => self.render_agents_view(window, cx).into_any_element(),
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
                        .bg(theme::c(theme::CANVAS))
                        .when(!self.agent_drawer.open, |d| {
                            d.rounded_br(radii.bottom_right)
                        })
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
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .overflow_hidden()
            .text_color(theme::c(theme::FG))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                if this.agent_drawer.resizing_drawer {
                    let win_w: f32 = window.viewport_size().width.into();
                    let mouse_x: f32 = ev.position.x.into();
                    let max_w = (win_w - 260.0).clamp(380.0, MAX_AGENT_DRAWER_WIDTH);
                    this.agent_drawer.drawer_width =
                        (win_w - mouse_x).clamp(MIN_AGENT_DRAWER_WIDTH, max_w);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.agent_drawer.resizing_drawer {
                        this.agent_drawer.resizing_drawer = false;
                        let _ = this.core.db.set_app_setting(
                            SETTING_AGENT_DRAWER_WIDTH,
                            &format!("{:.0}", this.agent_drawer.drawer_width),
                        );
                        cx.notify();
                    }
                }),
            )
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
                                .hd_compact()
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
                                .hd_compact()
                                .label("Dismiss")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.banner_info = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(if self.agent_drawer.full_screen {
                self.render_agents_fullscreen_view(window, cx)
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(main_body),
                    )
                    .when(self.agent_drawer.open, |d| {
                        d.child(self.render_agent_drawer(window, cx))
                    })
                    .into_any_element()
            })
            .children(self.render_active_modal(window, cx))
    }
}

fn main() {
    // Drop another agent host's session identity (e.g. Orca hook ports/tokens inherited when
    // Termivex is launched from an Orca terminal) so harnesses, probes and PTY shells that
    // Termivex spawns don't report to that host. Must run before any thread is spawned.
    for key in termivex_core::agent::host_env::foreign_agent_host_vars() {
        // SAFETY: first statement of `main`, still single-threaded.
        unsafe { std::env::remove_var(&key) };
    }
    let cli_args: Vec<String> = std::env::args().skip(1).collect();
    let startup_action = match parse_cli_args(&cli_args) {
        Ok(CliCommand::Help) => {
            print!("{CLI_USAGE}");
            return;
        }
        Ok(CliCommand::Version) => {
            println!("termivex {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Ok(CliCommand::RegisterSshHandler) => match register_ssh_url_handler() {
            Ok(msg) => {
                println!("{msg}");
                return;
            }
            Err(e) => {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
        },
        Ok(CliCommand::Action(act)) => {
            if try_send_ipc_to_running_instance(&act) {
                return;
            }
            Some(act)
        }
        Ok(CliCommand::Gui) => None,
        Err(e) => {
            eprintln!("Error: {e}");
            std::process::exit(2);
        }
    };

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
            terminal_view::init_keybindings(cx);
            theme::apply_termivex_theme(None, cx);

            let bounds = Bounds::centered(None, size(px(1360.), px(840.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Termivex".into()),
                    ..TitleBar::title_bar_options()
                }),
                // Match `termivex.desktop` so Wayland compositors (KDE Plasma / GNOME) show the
                // Termivex icon instead of the generic Wayland "W" placeholder, and request
                // client-side decorations so Termivex renders its own single unified titlebar.
                app_id: Some("termivex".into()),
                window_decorations: Some(WindowDecorations::Client),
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
            let startup_clone = startup_action.clone();
            gpui_kit::open_window(options, cx, |window, cx| {
                theme::apply_termivex_theme(Some(window), cx);
                cx.new(|cx| TermivexApp::new(core_clone, rt_clone, startup_clone, window, cx))
            })
            .expect("Failed to open Termivex window");
        });
}
