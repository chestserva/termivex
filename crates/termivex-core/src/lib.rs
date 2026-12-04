//! `termivex-core` — UI-agnostic engine for Termivex.

pub mod agent;
pub mod cli_ipc;
pub mod clipboard_manager;
pub mod crypto;
pub mod db;
pub mod docker;
pub mod error;
pub mod events;
pub mod files;
pub mod forward_manager;
pub mod fuzzy;
pub mod importer;
pub mod key_export;
pub mod pane_tree;
pub mod pty_manager;
pub mod reconnect;
pub mod recording;
pub mod server_status;
pub mod sftp_manager;
pub mod snippet_vars;
pub mod ssh_agent;
pub mod ssh_manager;
pub mod sync;
pub mod utf8_stream;
pub mod vault_transfer;

use agent::{AgentBroker, InteractiveAgentApprover, RealSshAgentExecutor};
use db::VaultDb;
use directories::ProjectDirs;
use error::AppResult;
use events::{
    AuthPrompter, EventBus, HostKeyVerifier, InteractiveAuthPrompter, InteractiveHostKeyVerifier,
};
use files::manager::FilesManager;
use forward_manager::ForwardManager;
use pty_manager::PtyManager;
use sftp_manager::SftpManager;
use ssh_manager::SshManager;
use std::path::PathBuf;
use std::sync::Arc;

/// Default cross-platform application data directory for Termivex (`termivex_vault.sqlite3`).
pub fn default_app_data_dir() -> PathBuf {
    if let Some(dirs) = ProjectDirs::from("com", "termivex", "Termivex") {
        dirs.data_local_dir().to_path_buf()
    } else {
        std::env::temp_dir().join("termivex")
    }
}

/// Shared application core state owned by the GUI and async runtime.
pub struct CoreState {
    pub db: Arc<VaultDb>,
    pub pty: PtyManager,
    pub ssh: SshManager,
    pub sftp: SftpManager,
    pub forward: ForwardManager,
    pub files: FilesManager,
    pub events: EventBus,
    pub host_keys: Arc<InteractiveHostKeyVerifier>,
    pub auth_prompts: Arc<InteractiveAuthPrompter>,
    pub agent_approvals: Arc<InteractiveAgentApprover>,
    pub broker: Arc<AgentBroker>,
}

impl CoreState {
    pub fn open_default() -> AppResult<Arc<Self>> {
        let data_dir = default_app_data_dir();
        let db_path = data_dir.join("termivex_vault.sqlite3");
        Self::open_at(db_path)
    }

    pub fn open_at(db_path: PathBuf) -> AppResult<Arc<Self>> {
        let db = Arc::new(VaultDb::open(db_path)?);
        let events = EventBus::new();
        let host_keys = Arc::new(InteractiveHostKeyVerifier::new(events.clone()));
        let auth_prompts = Arc::new(InteractiveAuthPrompter::new(events.clone()));
        let agent_approvals = Arc::new(InteractiveAgentApprover::new(events.clone()));
        let executor = Arc::new(RealSshAgentExecutor::new(
            db.clone(),
            host_keys.clone(),
            auth_prompts.clone(),
        ));
        let broker = Arc::new(AgentBroker::new(
            db.clone(),
            executor,
            agent_approvals.clone(),
        ));
        Ok(Arc::new(Self {
            db,
            pty: PtyManager::new(),
            ssh: SshManager::new(),
            sftp: SftpManager::new(),
            forward: ForwardManager::new(),
            files: FilesManager::new(),
            events,
            host_keys,
            auth_prompts,
            agent_approvals,
            broker,
        }))
    }

    pub fn host_key_verifier(&self) -> Arc<dyn HostKeyVerifier> {
        self.host_keys.clone()
    }

    pub fn auth_prompter(&self) -> Arc<dyn AuthPrompter> {
        self.auth_prompts.clone()
    }

    /// Write input bytes to either a PTY or SSH terminal session.
    pub async fn write_terminal(&self, session_id: &str, data: &[u8]) -> AppResult<()> {
        if session_id.starts_with("pty-") {
            self.pty.write(session_id, data)
        } else {
            self.ssh.write_session(session_id, data).await
        }
    }

    /// Resize either a PTY or SSH terminal session.
    pub async fn resize_terminal(&self, session_id: &str, cols: u16, rows: u16) -> AppResult<()> {
        if session_id.starts_with("pty-") {
            self.pty.resize(session_id, cols, rows)
        } else {
            self.ssh.resize_session(session_id, cols, rows).await
        }
    }

    /// Close a terminal session and clean up any associated file watchers/SFTP handles.
    pub async fn close_terminal(&self, session_id: &str) -> AppResult<()> {
        self.files.forget(session_id);
        if session_id.starts_with("pty-") {
            self.pty.close(session_id)
        } else {
            self.ssh.close_session(session_id).await
        }
    }
}
