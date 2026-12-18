use crate::docker_panel::DockerPanelView;
use crate::files_panel::FilesPanelView;
use crate::terminal_view::{BroadcastSink, TerminalView};
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::{App, Entity, ScrollHandle, Subscription};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::time::Instant;
use termivex_core::agent::AgentApprovalPrompt;
use termivex_core::agent::chat::{AgentEffortLevel, AgentPermissionMode, HarnessModelOption};
use termivex_core::agent::commands::CommandCatalog;
use termivex_core::agent::commands::mcp::McpServerInfo;
use termivex_core::agent::commands::probe::CatalogCache;
use termivex_core::events::{AuthInputPrompt, HostKeyPrompt};
use termivex_core::pane_tree::{BroadcastState, PaneNode, SplitAxis};
use termivex_core::recording::SessionRecorder;
use termivex_core::server_status::{CpuSample, DEFAULT_STATUS_POLL_SECS, ServerStatusSnapshot};
use termivex_core::sftp_manager::SftpEntry;
use termivex_core::sync::SyncBackendKind;
use termivex_core::sync::merge::{ConflictResolution, MergePlan};
use termivex_updater::ReleaseInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavSection {
    Hosts,
    Projects,
    Sftp,
    Keychain,
    PortForward,
    Snippets,
    Recordings,
    Agents,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabKind {
    Local { shell: String },
    Ssh { host_id: String },
    SshConfig { alias: String },
    ContainerExec { container_name: String },
    Replay { filename: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconnectSignal {
    RetryNow,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabStatus {
    Connecting,
    Connected,
    Reconnecting {
        attempt: u32,
        retry_in_secs: Option<u64>,
        last_error: Option<String>,
    },
    Disconnected,
    Error(String),
}

#[derive(Debug, Clone)]
pub struct PaneServerStatus {
    pub enabled: bool,
    pub poll_secs: u32,
    pub unsupported_os: bool,
    pub in_flight: bool,
    pub last_cpu: Option<CpuSample>,
    pub snapshot: Option<ServerStatusSnapshot>,
    pub last_polled: Option<Instant>,
}

impl PaneServerStatus {
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            poll_secs: DEFAULT_STATUS_POLL_SECS,
            unsupported_os: false,
            in_flight: false,
            last_cpu: None,
            snapshot: None,
            last_polled: None,
        }
    }

    pub fn for_ssh(enabled: bool, poll_secs: u32) -> Self {
        Self {
            enabled,
            poll_secs,
            unsupported_os: false,
            in_flight: false,
            last_cpu: None,
            snapshot: None,
            last_polled: None,
        }
    }
}

pub struct TerminalPane {
    pub id: String,
    pub session_id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub kind: TabKind,
    pub status: TabStatus,
    pub cwd: Option<String>,
    pub is_production: bool,
    pub mux_notice_shown: bool,
    pub server_status: PaneServerStatus,
    pub recorder: Option<SessionRecorder>,
    pub reconnect_tx: Option<tokio::sync::watch::Sender<Option<ReconnectSignal>>>,
    pub terminal: Entity<TerminalView>,
}

pub struct WorkspaceTab {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub layout: PaneNode,
    pub panes: Vec<TerminalPane>,
    pub focused_pane_id: String,
    pub broadcast: BroadcastState,
    pub files_open: bool,
    pub files_panel: Entity<FilesPanelView>,
    pub docker_open: bool,
    pub docker_panel: Entity<DockerPanelView>,
    pub _docker_sub: Subscription,
}

impl WorkspaceTab {
    pub fn focused_pane(&self) -> Option<&TerminalPane> {
        self.panes
            .iter()
            .find(|p| p.id == self.focused_pane_id)
            .or_else(|| self.panes.first())
    }

    pub fn focused_pane_mut(&mut self) -> Option<&mut TerminalPane> {
        let fid = self.focused_pane_id.clone();
        if let Some(pos) = self.panes.iter().position(|p| p.id == fid) {
            self.panes.get_mut(pos)
        } else {
            self.panes.first_mut()
        }
    }

    pub fn pane(&self, pane_id: &str) -> Option<&TerminalPane> {
        self.panes.iter().find(|p| p.id == pane_id)
    }

    pub fn pane_mut(&mut self, pane_id: &str) -> Option<&mut TerminalPane> {
        self.panes.iter_mut().find(|p| p.id == pane_id)
    }

    pub fn pane_by_session_mut(&mut self, session_id: &str) -> Option<&mut TerminalPane> {
        self.panes
            .iter_mut()
            .find(|p| p.session_id.as_deref() == Some(session_id))
    }

    pub fn aggregate_status(&self) -> TabStatus {
        if let Some(p) = self
            .panes
            .iter()
            .find(|p| matches!(p.status, TabStatus::Error(_)))
        {
            return p.status.clone();
        }
        if let Some(p) = self
            .panes
            .iter()
            .find(|p| matches!(p.status, TabStatus::Reconnecting { .. }))
        {
            return p.status.clone();
        }
        if self
            .panes
            .iter()
            .any(|p| matches!(p.status, TabStatus::Connecting))
        {
            return TabStatus::Connecting;
        }
        if self
            .panes
            .iter()
            .any(|p| matches!(p.status, TabStatus::Connected))
        {
            return TabStatus::Connected;
        }
        TabStatus::Disconnected
    }

    pub fn primary_kind(&self) -> TabKind {
        self.focused_pane()
            .map(|p| p.kind.clone())
            .unwrap_or(TabKind::Local {
                shell: "system".into(),
            })
    }

    /// Re-sync every pane's `TerminalView` broadcast sinks with `self.broadcast`.
    pub fn sync_broadcast_sinks(&self, cx: &App) {
        let leaf_ids = self.layout.leaf_ids();
        let all_sinks: Vec<BroadcastSink> = if self.broadcast.enabled {
            leaf_ids
                .iter()
                .filter(|pid| self.broadcast.is_pane_broadcasting(pid))
                .filter_map(|pid| self.pane(pid))
                .filter_map(|pane| {
                    let sid = pane.session_id.clone()?;
                    let bp = pane.terminal.read(cx).bracketed_paste_flag();
                    Some(BroadcastSink {
                        session_id: sid,
                        bracketed_paste: bp,
                    })
                })
                .collect()
        } else {
            Vec::new()
        };

        for pane in &self.panes {
            let sinks = if self.broadcast.enabled && self.broadcast.is_pane_broadcasting(&pane.id) {
                all_sinks.clone()
            } else {
                Vec::new()
            };
            pane.terminal.read(cx).set_broadcast_sinks(sinks);
        }
    }
}

pub struct HostFormModal {
    pub editing_id: Option<String>,
    pub label: Entity<InputState>,
    pub address: Entity<InputState>,
    pub port: Entity<InputState>,
    pub username: Entity<InputState>,
    pub auth_method: String, // "password" | "key"
    pub password: Entity<InputState>,
    pub ssh_key_id: Option<String>,
    pub key_picker_open: bool,
    pub identity_file_path: Option<String>,
    pub jump_host_id: Option<String>,
    pub proxy_command: Option<String>,
    pub group_id: Option<String>,
    pub group_picker_open: bool,
    pub tags: Entity<InputState>,
    pub startup_command: Entity<InputState>,
    pub auto_reconnect: bool,
    pub keepalive_secs: Entity<InputState>,
    pub multiplexer: Option<String>,
    pub multiplexer_session: Entity<InputState>,
    pub status_bar_enabled: bool,
    pub status_poll_secs: Entity<InputState>,
    pub forward_agent: bool,
    pub agent_access: String,
}

pub struct GroupFormModal {
    pub name: Entity<InputState>,
    pub color: String,
}

pub struct ProjectFormModal {
    pub editing_id: Option<String>,
    pub name: Entity<InputState>,
    pub path: Entity<InputState>,
    pub shell: String,
}

pub struct KeyGenFormModal {
    pub label: Entity<InputState>,
    pub algorithm: String,
    pub comment: Entity<InputState>,
}

pub struct KeyImportFormModal {
    pub label: Entity<InputState>,
    pub pem: Entity<TextareaState>,
    pub passphrase: Entity<InputState>,
}

pub struct KeyExportFormModal {
    /// `None` = backup all keys to a folder, `Some((id, label))` = export single key
    pub target: Option<(String, String)>,
    pub passphrase: Entity<InputState>,
    pub confirm_passphrase: Entity<InputState>,
}

pub struct ForwardFormModal {
    pub label: Entity<InputState>,
    pub host_id: String,
    pub host_picker_open: bool,
    pub host_search: Entity<InputState>,
    pub forward_type: String, // "local" | "remote" | "dynamic"
    pub bind_address: Entity<InputState>,
    pub bind_port: Entity<InputState>,
    pub target_address: Entity<InputState>,
    pub target_port: Entity<InputState>,
}

pub struct SnippetFormModal {
    pub label: Entity<InputState>,
    pub category: Entity<InputState>,
    pub command: Entity<TextareaState>,
}

pub struct VaultTransferModal {
    pub mode: VaultTransferMode,
    pub selected_path: Option<String>,
    pub passphrase: Entity<InputState>,
    pub confirm_passphrase: Entity<InputState>,
    pub error_msg: Option<String>,
    pub busy: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultTransferMode {
    Export,
    Import,
}

pub struct UnsavedCloseModal {
    pub target_tab_id: Option<String>, // None = closing entire window
    pub dirty_files: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportWizardStep {
    PickSource,
    Preview,
    Report,
}

pub struct ImportHostsModal {
    pub step: ImportWizardStep,
    pub source: termivex_core::importer::ImportSource,
    pub source_path: Option<String>,
    pub preview: Option<termivex_core::importer::ImportPreview>,
    pub key_mode: termivex_core::importer::KeyImportMode,
    pub create_groups: bool,
    pub report: Option<termivex_core::importer::ImportReport>,
    pub error_msg: Option<String>,
    pub busy: bool,
}

pub struct AuthPromptModal {
    pub prompt: AuthInputPrompt,
    pub input: Entity<InputState>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentsSubTab {
    Hub,
    Permissions,
    Audit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallGuideMode {
    Install,
    Update,
    Uninstall,
}

pub struct AgentInstallGuideModal {
    pub harness_id: String,
    pub mode: InstallGuideMode,
    pub selected_method_id: String,
    pub script_preview: Option<String>,
    pub script_loading: bool,
    pub script_error: Option<String>,
}

pub struct CustomAgentFormModal {
    pub name: Entity<InputState>,
    pub binary_path: Entity<InputState>,
    pub adapter: String,
    pub context_file: Entity<InputState>,
}

pub struct ConfirmBroadcastModal {
    pub tab_id: String,
    pub target_pane_ids: Vec<String>,
    pub production_hosts: Vec<String>,
}

pub struct SplitHostPickerModal {
    pub tab_id: String,
    pub axis: SplitAxis,
    pub search: Entity<InputState>,
}

pub struct ConfirmRecordingModal {
    pub tab_id: String,
    pub pane_id: String,
    pub pane_title: String,
    pub output_path: Entity<InputState>,
}

pub struct CommandPaletteModal {
    pub query: Entity<InputState>,
    pub selected_index: usize,
}

#[derive(Debug, Clone)]
pub struct MultiHostSnippetResult {
    pub host_id: String,
    pub host_label: String,
    pub exit_code: Option<u32>,
    pub stdout: String,
    pub stderr: String,
    pub error: Option<String>,
}

pub struct SnippetRunModal {
    pub snippet_label: String,
    pub template: String,
    pub vars: Vec<(String, Entity<InputState>)>,
    pub multi_host_mode: bool,
    pub selected_host_ids: HashSet<String>,
    pub running: bool,
    pub results: Vec<MultiHostSnippetResult>,
}

pub struct PendingSyncConflicts {
    pub plan: MergePlan,
    pub remote_etag: Option<String>,
    pub resolutions: std::collections::HashMap<String, ConflictResolution>,
}

pub struct CloudSyncModal {
    pub backend: SyncBackendKind,
    // S3 fields
    pub s3_endpoint: Entity<InputState>,
    pub s3_region: Entity<InputState>,
    pub s3_bucket: Entity<InputState>,
    pub s3_key: Entity<InputState>,
    pub s3_access_key: Entity<InputState>,
    pub s3_secret_key: Entity<InputState>,
    pub s3_path_style: bool,
    // WebDAV fields
    pub dav_url: Entity<InputState>,
    pub dav_path: Entity<InputState>,
    pub dav_user: Entity<InputState>,
    pub dav_pass: Entity<InputState>,
    // Git fields
    pub git_url: Entity<InputState>,
    pub git_branch: Entity<InputState>,
    pub git_path: Entity<InputState>,
    // Sync passphrase & status
    pub passphrase: Entity<InputState>,
    pub remember_passphrase: bool,
    pub has_saved_profile: bool,
    pub last_synced_at: Option<String>,
    pub busy: bool,
    pub status_msg: Option<String>,
    pub error_msg: Option<String>,
    pub pending_conflicts: Option<PendingSyncConflicts>,
}

pub enum ActiveModal {
    HostForm(Box<HostFormModal>),
    GroupForm(GroupFormModal),
    ProjectForm(ProjectFormModal),
    KeyGen(KeyGenFormModal),
    KeyImport(KeyImportFormModal),
    KeyExport(KeyExportFormModal),
    ForwardForm(ForwardFormModal),
    SnippetForm(SnippetFormModal),
    VaultTransfer(VaultTransferModal),
    CloudSync(Box<CloudSyncModal>),
    ImportHosts(ImportHostsModal),
    HostKeyVerify(HostKeyPrompt),
    AuthPrompt(AuthPromptModal),
    AgentApproval(AgentApprovalPrompt),
    AgentInstallGuide(Box<AgentInstallGuideModal>),
    CustomAgentForm(CustomAgentFormModal),
    ConfirmBroadcast(ConfirmBroadcastModal),
    ConfirmRecording(ConfirmRecordingModal),
    CommandPalette(CommandPaletteModal),
    SnippetRun(Box<SnippetRunModal>),
    SplitHostPicker(SplitHostPickerModal),
    UnsavedClose(UnsavedCloseModal),
    UpdateDetails,
    SshConfigList,
    SftpHostPicker,
}

#[derive(Debug, Clone)]
pub enum UpdaterUiState {
    Idle,
    Checking,
    Available(ReleaseInfo),
    Downloading {
        release: ReleaseInfo,
        progress_pct: u8,
        downloaded_bytes: u64,
        total_bytes: u64,
    },
    Installing {
        release: ReleaseInfo,
    },
    Downloaded {
        release: ReleaseInfo,
        file_path: String,
        command_hint: Option<String>,
    },
    Error(String),
}

pub struct SftpUiState {
    pub local_path: String,
    pub local_entries: Vec<SftpEntry>,
    pub selected_local: Option<SftpEntry>,
    pub selected_host_id: Option<String>,
    pub sftp_id: Option<String>,
    pub remote_path: String,
    pub remote_entries: Vec<SftpEntry>,
    pub selected_remote: Option<SftpEntry>,
    pub busy: bool,
    pub status: Option<String>,
    pub new_dir_input: Entity<InputState>,
    pub host_search_input: Entity<InputState>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentDrawerPopover {
    Harness,
    Permission,
    ModelEffort,
    ContextInfo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentChatRole {
    User,
    Assistant,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentChatToolCall {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub output_preview: String,
    pub running: bool,
    pub is_error: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentChatMessage {
    pub id: String,
    pub role: AgentChatRole,
    pub harness_id: String,
    pub model: Option<String>,
    pub text: String,
    pub thinking: String,
    pub tools: Vec<AgentChatToolCall>,
    #[serde(default)]
    pub attachments: Vec<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub started_at_ms: i64,
    #[serde(default)]
    pub worked_seconds: Option<u64>,
    #[serde(default)]
    pub streaming: bool,
}

#[derive(Debug, Clone)]
pub struct AgentChatThread {
    pub id: String,
    pub harness_id: String,
    pub title: String,
    pub resume_session_id: Option<String>,
    pub model: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub context_window: u64,
    pub messages: Vec<AgentChatMessage>,
    pub streaming: bool,
}

impl AgentChatThread {
    pub fn new(id: String, harness_id: String) -> Self {
        Self {
            id,
            harness_id,
            title: "New Chat".into(),
            resume_session_id: None,
            model: None,
            input_tokens: 0,
            output_tokens: 0,
            context_window: 0,
            messages: Vec::new(),
            streaming: false,
        }
    }
}

pub struct AgentDrawerState {
    pub open: bool,
    pub full_screen: bool,
    pub drawer_width: f32,
    pub resizing_drawer: bool,
    pub default_harness_id: String,
    pub active_harness_id: String,
    pub permission_mode: AgentPermissionMode,
    pub effort: AgentEffortLevel,
    pub share_screen_context: bool,
    pub selected_models: std::collections::HashMap<String, String>,
    pub model_catalogs: std::collections::HashMap<String, Vec<HarnessModelOption>>,
    pub model_loading: HashSet<String>,
    pub model_search: Entity<InputState>,
    pub command_catalogs: std::collections::HashMap<String, CommandCatalog>,
    pub command_loading: HashSet<String>,
    pub command_cache: CatalogCache,
    pub slash_picker_dismissed_for: Option<String>,
    pub slash_picker_selected: usize,
    pub slash_picker_scroll: ScrollHandle,
    pub mention_picker_dismissed_for: Option<String>,
    pub mention_picker_selected: usize,
    pub mention_picker_scroll: ScrollHandle,
    pub mention_files_cache_cwd: Option<std::path::PathBuf>,
    pub mention_files_cache: Vec<std::path::PathBuf>,
    pub mcp_panel_open: bool,
    pub mcp_servers: Vec<McpServerInfo>,
    pub mcp_loading: bool,
    pub mcp_scroll: ScrollHandle,
    pub attachments: Vec<std::path::PathBuf>,
    pub open_popover: Option<AgentDrawerPopover>,
    pub threads: Vec<AgentChatThread>,
    pub active_thread_id: Option<String>,
    pub chat_scroll_handle: ScrollHandle,
    pub copied_message_id: Option<String>,
    /// `<message id>:<code hash>` of the code block whose copy button shows a check mark.
    pub copied_code_key: Option<String>,
    pub expanded_activity_msgs: HashSet<String>,
    pub composer: Entity<TextareaState>,
    pub broker_session_id: Option<String>,
    pub broker_token: Option<String>,
    pub active_cancel_tx: Option<tokio::sync::oneshot::Sender<()>>,
    /// Approval prompts the running harness is blocked on, as `(thread_id, prompt)`.
    pub pending_permissions: Vec<(String, termivex_core::agent::chat::PermissionPrompt)>,
    pub active_permission_tx:
        Option<tokio::sync::mpsc::UnboundedSender<termivex_core::agent::chat::PermissionDecision>>,
}
