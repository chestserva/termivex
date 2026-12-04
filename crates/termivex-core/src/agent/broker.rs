//! Zero-trust AI Agent Broker: session tokens, policy evaluation, native approval bridge,
//! real SSH/SFTP execution, secret redaction, unified diff + backup edits, encrypted audit
//! logging, and instant global kill switch.

use crate::agent::policy::{
    AgentAccessLevel, CommandPolicyDecision, RiskFlag, detect_risk_flags, evaluate_command_policy,
    is_path_denied,
};
use crate::agent::protocol::{
    AgentApprovalDecision, AgentApprovalPrompt, ApprovalHostTarget, BrokerRequest, BrokerResponse,
    BrokerToolCall,
};
use crate::agent::redaction::{
    DEFAULT_MAX_OUTPUT_BYTES, redact_secrets, sha256_hex, truncate_output,
};
use crate::db::{AgentAuditInput, HostSummary, VaultDb};
use crate::docker::{
    DETECT_CONTAINER_RUNTIME_CMD, DockerAction, build_action_cmd, parse_containers_json,
    parse_runtime_detection, validate_container_id,
};
use crate::error::{AppError, AppResult};
use crate::events::{AuthPrompter, CoreEvent, EventBus, HostKeyVerifier};
use crate::pane_tree::has_production_tag;
use crate::server_status::{LINUX_STATUS_PROBE_CMD, StatusProbeResult, parse_linux_status_output};
use crate::ssh_manager::{ExecOutput, SshManager, connect_and_authenticate_with_prompter};
use base64::Engine as _;
use chrono::Utc;
use russh::Disconnect;
use russh_sftp::client::SftpSession;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{oneshot, watch};
use uuid::Uuid;

const APPROVAL_TIMEOUT_SECS: u64 = 120;
const MAX_READ_FILE_BYTES: usize = 512 * 1024;
const MAX_EDIT_FILE_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSessionInfo {
    pub id: String,
    pub label: String,
    pub created_at: String,
    pub revoked: bool,
    pub approved_exact_count: usize,
}

struct AgentSession {
    id: String,
    label: String,
    token: String,
    created_at: String,
    revoked: bool,
    /// Exact `(host_id, command)` pairs approved via `AllowExactForSession`.
    approved_exact: HashSet<(String, String)>,
}

/// Async interactive approval hook bridged to the native GPUI Approval Dialog.
#[async_trait::async_trait]
pub trait AgentApprover: Send + Sync {
    async fn request_approval(&self, prompt: AgentApprovalPrompt) -> AgentApprovalDecision;
    fn cancel_all(&self);
}

/// Bridges Broker approval requests with the GUI via [`CoreEvent::AgentApprovalPrompt`].
#[derive(Clone)]
pub struct InteractiveAgentApprover {
    events: EventBus,
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<AgentApprovalDecision>>>>,
}

impl InteractiveAgentApprover {
    pub fn new(events: EventBus) -> Self {
        Self {
            events,
            pending: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn resolve(&self, request_id: &str, decision: AgentApprovalDecision) -> bool {
        let tx = self
            .pending
            .lock()
            .ok()
            .and_then(|mut m| m.remove(request_id));
        match tx {
            Some(sender) => sender.send(decision).is_ok(),
            None => false,
        }
    }
}

#[async_trait::async_trait]
impl AgentApprover for InteractiveAgentApprover {
    async fn request_approval(&self, prompt: AgentApprovalPrompt) -> AgentApprovalDecision {
        let request_id = prompt.request_id.clone();
        let timeout_secs = prompt.timeout_secs.max(5);
        let (tx, rx) = oneshot::channel();
        if let Ok(mut map) = self.pending.lock() {
            map.insert(request_id.clone(), tx);
        } else {
            return AgentApprovalDecision::Deny;
        }

        self.events.emit(CoreEvent::AgentApprovalPrompt(prompt));

        match tokio::time::timeout(Duration::from_secs(timeout_secs), rx).await {
            Ok(Ok(decision)) => decision,
            _ => {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&request_id);
                }
                AgentApprovalDecision::Deny
            }
        }
    }

    fn cancel_all(&self) {
        if let Ok(mut map) = self.pending.lock() {
            for (_, tx) in map.drain() {
                let _ = tx.send(AgentApprovalDecision::DenyAndStopAgent);
            }
        }
    }
}

/// Abstracts SSH/SFTP operations so the broker can run against real servers OR a mock executor in tests.
#[async_trait::async_trait]
pub trait AgentExecutor: Send + Sync {
    async fn check_access(&self, host_id: &str) -> AppResult<u64>;
    async fn exec_command(
        &self,
        host_id: &str,
        command: &str,
        timeout: Duration,
    ) -> AppResult<ExecOutput>;
    async fn read_remote_file(
        &self,
        host_id: &str,
        path: &str,
        max_bytes: usize,
    ) -> AppResult<String>;
    async fn write_remote_file_with_backup(
        &self,
        host_id: &str,
        path: &str,
        new_content: &str,
    ) -> AppResult<Option<String>>;
}

/// Real SSH/SFTP executor backed by `termivex-core`'s existing `SshManager` & `russh-sftp`.
pub struct RealSshAgentExecutor {
    db: Arc<VaultDb>,
    verifier: Arc<dyn HostKeyVerifier>,
    prompter: Arc<dyn AuthPrompter>,
}

impl RealSshAgentExecutor {
    pub fn new(
        db: Arc<VaultDb>,
        verifier: Arc<dyn HostKeyVerifier>,
        prompter: Arc<dyn AuthPrompter>,
    ) -> Self {
        Self {
            db,
            verifier,
            prompter,
        }
    }
}

#[async_trait::async_trait]
impl AgentExecutor for RealSshAgentExecutor {
    async fn check_access(&self, host_id: &str) -> AppResult<u64> {
        let start = Instant::now();
        let handle = connect_and_authenticate_with_prompter(
            self.db.clone(),
            self.verifier.clone(),
            self.prompter.clone(),
            host_id,
        )
        .await?;
        let elapsed_ms = start.elapsed().as_millis() as u64;
        let _ = handle
            .disconnect(Disconnect::ByApplication, "Access check complete", "en")
            .await;
        let _ = self.db.touch_host_connected(host_id);
        Ok(elapsed_ms)
    }

    async fn exec_command(
        &self,
        host_id: &str,
        command: &str,
        timeout: Duration,
    ) -> AppResult<ExecOutput> {
        let res = SshManager::run_oneshot_exec(
            self.db.clone(),
            self.verifier.clone(),
            self.prompter.clone(),
            host_id,
            command,
            timeout,
        )
        .await?;
        let _ = self.db.touch_host_connected(host_id);
        Ok(res)
    }

    async fn read_remote_file(
        &self,
        host_id: &str,
        path: &str,
        max_bytes: usize,
    ) -> AppResult<String> {
        let handle = connect_and_authenticate_with_prompter(
            self.db.clone(),
            self.verifier.clone(),
            self.prompter.clone(),
            host_id,
        )
        .await?;
        let channel = handle
            .channel_open_session()
            .await
            .map_err(|e| AppError::Sftp(format!("Failed to open SFTP channel: {e}")))?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| AppError::Sftp(format!("Failed to request SFTP subsystem: {e}")))?;
        let sftp = SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| AppError::Sftp(format!("Failed to start SFTP session: {e}")))?;
        sftp.set_timeout(20);

        let mut file = sftp
            .open(path)
            .await
            .map_err(|e| AppError::Sftp(format!("Could not open remote file '{path}': {e}")))?;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 8192];
        while buf.len() < max_bytes {
            let n = file
                .read(&mut chunk)
                .await
                .map_err(|e| AppError::Sftp(format!("Failed reading '{path}': {e}")))?;
            if n == 0 {
                break;
            }
            let take = n.min(max_bytes - buf.len());
            buf.extend_from_slice(&chunk[..take]);
        }
        let _ = sftp.close().await;
        let _ = handle
            .disconnect(Disconnect::ByApplication, "Done", "en")
            .await;
        Ok(String::from_utf8_lossy(&buf).to_string())
    }

    async fn write_remote_file_with_backup(
        &self,
        host_id: &str,
        path: &str,
        new_content: &str,
    ) -> AppResult<Option<String>> {
        let handle = connect_and_authenticate_with_prompter(
            self.db.clone(),
            self.verifier.clone(),
            self.prompter.clone(),
            host_id,
        )
        .await?;
        let channel = handle
            .channel_open_session()
            .await
            .map_err(|e| AppError::Sftp(format!("Failed to open SFTP channel: {e}")))?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| AppError::Sftp(format!("Failed to request SFTP subsystem: {e}")))?;
        let sftp = SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| AppError::Sftp(format!("Failed to start SFTP session: {e}")))?;
        sftp.set_timeout(20);

        // Read existing file first to create `<file>.termivex-bak.<timestamp>` backup if it exists.
        let mut backup_path: Option<String> = None;
        if let Ok(mut existing) = sftp.open(path).await {
            let mut old_bytes = Vec::new();
            let _ = existing.read_to_end(&mut old_bytes).await;
            let ts = Utc::now().format("%Y%m%d%H%M%S");
            let bak = format!("{path}.termivex-bak.{ts}");
            let mut bak_file = sftp
                .create(&bak)
                .await
                .map_err(|e| AppError::Sftp(format!("Could not create backup '{bak}': {e}")))?;
            bak_file
                .write_all(&old_bytes)
                .await
                .map_err(|e| AppError::Sftp(format!("Could not write backup '{bak}': {e}")))?;
            let _ = bak_file.shutdown().await;
            backup_path = Some(bak);
        }

        let mut target = sftp
            .create(path)
            .await
            .map_err(|e| AppError::Sftp(format!("Could not write '{path}': {e}")))?;
        target
            .write_all(new_content.as_bytes())
            .await
            .map_err(|e| AppError::Sftp(format!("Failed writing '{path}': {e}")))?;
        target
            .shutdown()
            .await
            .map_err(|e| AppError::Sftp(format!("Failed flushing '{path}': {e}")))?;

        let _ = sftp.close().await;
        let _ = handle
            .disconnect(Disconnect::ByApplication, "Done", "en")
            .await;
        Ok(backup_path)
    }
}

/// Central policy, approval, redaction, audit, and kill-switch broker.
pub struct AgentBroker {
    db: Arc<VaultDb>,
    executor: Arc<dyn AgentExecutor>,
    approver: Arc<dyn AgentApprover>,
    sessions: Mutex<HashMap<String, AgentSession>>,
    extra_path_denylist: Mutex<Vec<String>>,
    kill_gen_tx: watch::Sender<u64>,
}

impl AgentBroker {
    pub fn new(
        db: Arc<VaultDb>,
        executor: Arc<dyn AgentExecutor>,
        approver: Arc<dyn AgentApprover>,
    ) -> Self {
        let (kill_gen_tx, _) = watch::channel(0u64);
        Self {
            db,
            executor,
            approver,
            sessions: Mutex::new(HashMap::new()),
            extra_path_denylist: Mutex::new(Vec::new()),
            kill_gen_tx,
        }
    }

    /// Mint a new per-session agent token (256-bit random base64url).
    /// Returns `(session_id, token)`.
    pub fn create_session(&self, label: impl Into<String>) -> (String, String) {
        let id = format!("ag-{}", Uuid::new_v4());
        let raw_bytes: [u8; 32] = rand::random();
        let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw_bytes);
        let session = AgentSession {
            id: id.clone(),
            label: label.into(),
            token: token.clone(),
            created_at: Utc::now().to_rfc3339(),
            revoked: false,
            approved_exact: HashSet::new(),
        };
        if let Ok(mut guard) = self.sessions.lock() {
            guard.insert(id.clone(), session);
        }
        (id, token)
    }

    pub fn revoke_session(&self, session_id: &str) -> bool {
        if let Ok(mut guard) = self.sessions.lock()
            && let Some(s) = guard.get_mut(session_id)
        {
            s.revoked = true;
            return true;
        }
        false
    }

    pub fn list_sessions(&self) -> Vec<AgentSessionInfo> {
        self.sessions
            .lock()
            .map(|g| {
                let mut list: Vec<AgentSessionInfo> = g
                    .values()
                    .map(|s| AgentSessionInfo {
                        id: s.id.clone(),
                        label: s.label.clone(),
                        created_at: s.created_at.clone(),
                        revoked: s.revoked,
                        approved_exact_count: s.approved_exact.len(),
                    })
                    .collect();
                list.sort_by(|a, b| b.created_at.cmp(&a.created_at));
                list
            })
            .unwrap_or_default()
    }

    pub fn active_session_count(&self) -> usize {
        self.sessions
            .lock()
            .map(|g| g.values().filter(|s| !s.revoked).count())
            .unwrap_or(0)
    }

    pub fn set_extra_path_denylist(&self, patterns: Vec<String>) {
        if let Ok(mut g) = self.extra_path_denylist.lock() {
            *g = patterns;
        }
    }

    /// Global Kill Switch: revokes every active token, denies all pending approvals,
    /// and signals cancellation to all in-flight remote operations immediately.
    pub fn kill_switch(&self) -> usize {
        let mut revoked_count = 0usize;
        if let Ok(mut guard) = self.sessions.lock() {
            for s in guard.values_mut() {
                if !s.revoked {
                    s.revoked = true;
                    revoked_count += 1;
                }
            }
        }
        self.approver.cancel_all();
        let next = self.kill_gen_tx.borrow().wrapping_add(1);
        let _ = self.kill_gen_tx.send(next);
        let _ = self.db.append_agent_audit(AgentAuditInput {
            session_id: "global".into(),
            session_label: "Kill Switch".into(),
            tool: "kill_switch".into(),
            host_id: None,
            host_label: None,
            command_or_path: format!("Revoked {revoked_count} active agent session(s)"),
            policy_decision: "killed".into(),
            approval_outcome: None,
            risk_flags: vec![],
            output_sha256: None,
            redacted_count: 0,
            exit_code: None,
        });
        revoked_count
    }

    fn authenticate(&self, token: &str) -> Option<(String, String)> {
        if token.trim().is_empty() {
            return None;
        }
        let guard = self.sessions.lock().ok()?;
        for s in guard.values() {
            if !s.revoked && constant_time_eq(s.token.as_bytes(), token.as_bytes()) {
                return Some((s.id.clone(), s.label.clone()));
            }
        }
        None
    }

    fn is_exact_approved(&self, session_id: &str, host_id: &str, command: &str) -> bool {
        self.sessions
            .lock()
            .ok()
            .and_then(|g| {
                g.get(session_id).map(|s| {
                    !s.revoked
                        && s.approved_exact
                            .contains(&(host_id.to_string(), command.to_string()))
                })
            })
            .unwrap_or(false)
    }

    fn record_exact_approval(&self, session_id: &str, host_id: &str, command: &str) {
        if let Ok(mut g) = self.sessions.lock()
            && let Some(s) = g.get_mut(session_id)
        {
            s.approved_exact
                .insert((host_id.to_string(), command.to_string()));
        }
    }

    fn resolve_visible_host(&self, selector: &str) -> Option<(HostSummary, AgentAccessLevel)> {
        let needle = selector.trim().to_ascii_lowercase();
        let hosts = self.db.list_host_summaries().ok()?;
        for h in hosts {
            let level = AgentAccessLevel::parse(&h.agent_access).effective_for_tags(&h.tags);
            if !level.is_visible() {
                continue;
            }
            if h.id.to_ascii_lowercase() == needle
                || h.label.to_ascii_lowercase() == needle
                || h.address.to_ascii_lowercase() == needle
            {
                return Some((h, level));
            }
        }
        None
    }

    async fn run_cancellable<T, F>(&self, fut: F) -> AppResult<T>
    where
        F: std::future::Future<Output = AppResult<T>>,
    {
        let mut kill_rx = self.kill_gen_tx.subscribe();
        let start_gen = *kill_rx.borrow();
        tokio::select! {
            res = fut => res,
            _ = async {
                while kill_rx.changed().await.is_ok() {
                    if *kill_rx.borrow() != start_gen {
                        break;
                    }
                }
            } => Err(AppError::Ssh("Cancelled by Termivex Agent Kill Switch.".into())),
        }
    }

    /// Execute a broker request through authentication, policy, approval, redaction, and audit.
    pub async fn handle_request(&self, req: BrokerRequest) -> BrokerResponse {
        let Some((session_id, session_label)) = self.authenticate(&req.token) else {
            return BrokerResponse::err(
                "Unauthorized: invalid or revoked Termivex agent session token.",
            );
        };

        match req.tool {
            BrokerToolCall::ListHosts => self.handle_list_hosts(&session_id, &session_label),
            BrokerToolCall::CheckAccess { host } => {
                self.handle_check_access(&session_id, &session_label, &host)
                    .await
            }
            BrokerToolCall::HostStatus { host } => {
                self.handle_host_status(&session_id, &session_label, &host)
                    .await
            }
            BrokerToolCall::Run {
                host,
                command,
                reason,
                timeout_secs,
            } => {
                self.handle_run(
                    &session_id,
                    &session_label,
                    &host,
                    &command,
                    reason,
                    timeout_secs,
                )
                .await
            }
            BrokerToolCall::RunMany {
                hosts,
                command,
                reason,
                timeout_secs,
            } => {
                self.handle_run_many(
                    &session_id,
                    &session_label,
                    &hosts,
                    &command,
                    reason,
                    timeout_secs,
                )
                .await
            }
            BrokerToolCall::ReadFile {
                host,
                path,
                offset_line,
                max_lines,
            } => {
                self.handle_read_file(
                    &session_id,
                    &session_label,
                    &host,
                    &path,
                    offset_line,
                    max_lines,
                )
                .await
            }
            BrokerToolCall::ProposeEdit {
                host,
                path,
                new_content,
                reason,
            } => {
                self.handle_propose_edit(
                    &session_id,
                    &session_label,
                    &host,
                    &path,
                    &new_content,
                    reason,
                )
                .await
            }
            BrokerToolCall::Docker {
                host,
                action,
                container,
                tail,
                reason,
            } => {
                self.handle_docker(
                    &session_id,
                    &session_label,
                    &host,
                    &action,
                    container.as_deref(),
                    tail,
                    reason,
                )
                .await
            }
            BrokerToolCall::GuardDirectSsh {
                program,
                command,
                targets,
            } => {
                self.handle_guard_direct_ssh(
                    &session_id,
                    &session_label,
                    &program,
                    &command,
                    &targets,
                )
                .await
            }
            BrokerToolCall::AuditTail { limit } => {
                self.handle_audit_tail(&session_id, limit.unwrap_or(20))
            }
        }
    }

    /// Decide whether a direct `ssh`/`scp`/`sftp` from the agent's local shell may proceed.
    /// Any Vault host is refused — including hosts hidden from agents — so per-host access
    /// levels cannot be bypassed with the user's own SSH keys.
    async fn handle_guard_direct_ssh(
        &self,
        session_id: &str,
        session_label: &str,
        program: &str,
        command: &str,
        targets: &[String],
    ) -> BrokerResponse {
        let hosts = match self.db.list_host_summaries() {
            Ok(h) => h,
            Err(e) => {
                return BrokerResponse::err(format!("Termivex could not check Vault hosts: {e}"));
            }
        };
        let Some(host) = crate::agent::ssh_guard::find_vault_host(&hosts, targets).await else {
            return BrokerResponse::ok(serde_json::json!({ "allowed": true }), 0);
        };
        let level = AgentAccessLevel::parse(&host.agent_access).effective_for_tags(&host.tags);
        let _ = self.db.append_agent_audit(AgentAuditInput {
            session_id: session_id.into(),
            session_label: session_label.into(),
            tool: format!("direct_{program}"),
            host_id: Some(host.id.clone()),
            host_label: Some(host.label.clone()),
            command_or_path: crate::agent::redaction::redact_secrets(command).0,
            policy_decision: "deny_direct_ssh".into(),
            approval_outcome: None,
            risk_flags: vec!["broker_bypass".into()],
            output_sha256: None,
            redacted_count: 0,
            exit_code: None,
        });
        let msg = if level.is_visible() {
            format!(
                "Termivex blocked direct `{program}` to Vault host '{label}'. Agents must go through \
                 the Termivex broker so the host's access level ({lvl}) applies: use \
                 `tvx run {label} \"<command>\"`, `tvx read {label} <path>` or the termivex_* MCP tools.",
                label = host.label,
                lvl = level.as_str(),
            )
        } else {
            format!(
                "Termivex blocked direct `{program}`: this address belongs to a host that agents are not allowed to access."
            )
        };
        BrokerResponse::err(msg)
    }

    fn handle_list_hosts(&self, session_id: &str, session_label: &str) -> BrokerResponse {
        let Ok(hosts) = self.db.list_host_summaries() else {
            return BrokerResponse::err("Failed to read hosts from Vault.");
        };
        let visible: Vec<Value> = hosts
            .into_iter()
            .filter_map(|h| {
                let level = AgentAccessLevel::parse(&h.agent_access).effective_for_tags(&h.tags);
                if !level.is_visible() {
                    return None;
                }
                // Never expose passwords, keys, or secrets — only auth type metadata!
                Some(json!({
                    "id": h.id,
                    "alias": h.label,
                    "address": h.address,
                    "port": h.port,
                    "username": h.username,
                    "auth_type": h.auth_method,
                    "tags": h.tags,
                    "is_production": has_production_tag(&h.tags),
                    "access_level": level.as_str(),
                    "last_connected_at": h.last_connected_at,
                }))
            })
            .collect();

        let _ = self.db.append_agent_audit(AgentAuditInput {
            session_id: session_id.into(),
            session_label: session_label.into(),
            tool: "list_hosts".into(),
            host_id: None,
            host_label: None,
            command_or_path: format!("{} visible host(s)", visible.len()),
            policy_decision: "allow".into(),
            approval_outcome: None,
            risk_flags: vec![],
            output_sha256: None,
            redacted_count: 0,
            exit_code: Some(0),
        });

        BrokerResponse::ok(json!({ "hosts": visible }), 0)
    }

    async fn handle_check_access(
        &self,
        session_id: &str,
        session_label: &str,
        host_sel: &str,
    ) -> BrokerResponse {
        let Some((host, _level)) = self.resolve_visible_host(host_sel) else {
            return BrokerResponse::err(format!(
                "Host '{host_sel}' not found or not accessible to agents (access level is 'none')."
            ));
        };

        let res = self
            .run_cancellable(self.executor.check_access(&host.id))
            .await;

        match res {
            Ok(latency_ms) => {
                let _ = self.db.append_agent_audit(AgentAuditInput {
                    session_id: session_id.into(),
                    session_label: session_label.into(),
                    tool: "check_access".into(),
                    host_id: Some(host.id.clone()),
                    host_label: Some(host.label.clone()),
                    command_or_path: "ssh connect+auth probe".into(),
                    policy_decision: "allow".into(),
                    approval_outcome: None,
                    risk_flags: vec![],
                    output_sha256: None,
                    redacted_count: 0,
                    exit_code: Some(0),
                });
                BrokerResponse::ok(
                    json!({
                        "host": host.label,
                        "reachable": true,
                        "latency_ms": latency_ms,
                    }),
                    0,
                )
            }
            Err(e) => {
                let (redacted_err, r_cnt) = redact_secrets(&e.to_string());
                let _ = self.db.append_agent_audit(AgentAuditInput {
                    session_id: session_id.into(),
                    session_label: session_label.into(),
                    tool: "check_access".into(),
                    host_id: Some(host.id.clone()),
                    host_label: Some(host.label.clone()),
                    command_or_path: "ssh connect+auth probe".into(),
                    policy_decision: "allow".into(),
                    approval_outcome: None,
                    risk_flags: vec![],
                    output_sha256: Some(sha256_hex(&redacted_err)),
                    redacted_count: r_cnt,
                    exit_code: Some(1),
                });
                BrokerResponse::ok(
                    json!({
                        "host": host.label,
                        "reachable": false,
                        "error": redacted_err,
                    }),
                    r_cnt,
                )
            }
        }
    }

    async fn handle_host_status(
        &self,
        session_id: &str,
        session_label: &str,
        host_sel: &str,
    ) -> BrokerResponse {
        let Some((host, level)) = self.resolve_visible_host(host_sel) else {
            return BrokerResponse::err(format!(
                "Host '{host_sel}' not found or not accessible to agents."
            ));
        };
        if level < AgentAccessLevel::ReadOnly {
            let _ = self.db.append_agent_audit(AgentAuditInput {
                session_id: session_id.into(),
                session_label: session_label.into(),
                tool: "host_status".into(),
                host_id: Some(host.id.clone()),
                host_label: Some(host.label.clone()),
                command_or_path: "status probe".into(),
                policy_decision: "deny".into(),
                approval_outcome: None,
                risk_flags: vec![],
                output_sha256: None,
                redacted_count: 0,
                exit_code: None,
            });
            return BrokerResponse::err(
                "Denied: host_status requires at least 'read-only' access level.",
            );
        }

        // Collect Linux metrics + failed systemd units in one lightweight exec call
        let probe_cmd = format!(
            "{LINUX_STATUS_PROBE_CMD}; printf '===FAILED===\\n'; systemctl --failed --no-legend --plain 2>/dev/null || true"
        );
        let exec_res = self
            .run_cancellable(self.executor.exec_command(
                &host.id,
                &probe_cmd,
                Duration::from_secs(12),
            ))
            .await;

        let out = match exec_res {
            Ok(o) => o,
            Err(e) => {
                let (msg, _) = redact_secrets(&e.to_string());
                return BrokerResponse::err(format!("host_status failed: {msg}"));
            }
        };

        let (metrics_raw, failed_raw) = out
            .stdout
            .split_once("===FAILED===")
            .unwrap_or((out.stdout.as_str(), ""));
        let failed_units: Vec<String> = failed_raw
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .take(50)
            .map(|l| redact_secrets(l).0)
            .collect();

        let status_json = match parse_linux_status_output(metrics_raw, None) {
            StatusProbeResult::Metrics { snapshot, .. } => json!({
                "host": host.label,
                "os": "linux",
                "mem_used_bytes": snapshot.mem_used_bytes,
                "mem_total_bytes": snapshot.mem_total_bytes,
                "mem_pct": snapshot.mem_pct,
                "disk_used_bytes": snapshot.disk_used_bytes,
                "disk_total_bytes": snapshot.disk_total_bytes,
                "disk_pct": snapshot.disk_pct,
                "load_1m": snapshot.load_1m,
                "load_5m": snapshot.load_5m,
                "load_15m": snapshot.load_15m,
                "uptime_secs": snapshot.uptime_secs,
                "failed_systemd_units": failed_units,
            }),
            StatusProbeResult::UnsupportedOs => json!({
                "host": host.label,
                "os": "non-linux",
                "failed_systemd_units": failed_units,
            }),
            StatusProbeResult::ParseError(err) => json!({
                "host": host.label,
                "parse_error": err,
                "failed_systemd_units": failed_units,
            }),
        };

        let hash = sha256_hex(&status_json.to_string());
        let _ = self.db.append_agent_audit(AgentAuditInput {
            session_id: session_id.into(),
            session_label: session_label.into(),
            tool: "host_status".into(),
            host_id: Some(host.id.clone()),
            host_label: Some(host.label.clone()),
            command_or_path: "linux_status_probe + failed_systemd".into(),
            policy_decision: "allow".into(),
            approval_outcome: None,
            risk_flags: vec![],
            output_sha256: Some(hash),
            redacted_count: 0,
            exit_code: out.exit_code.map(|c| c as i32),
        });

        BrokerResponse::ok(status_json, 0)
    }

    async fn handle_run(
        &self,
        session_id: &str,
        session_label: &str,
        host_sel: &str,
        command: &str,
        reason: Option<String>,
        timeout_secs: Option<u64>,
    ) -> BrokerResponse {
        let Some((host, level)) = self.resolve_visible_host(host_sel) else {
            return BrokerResponse::err(format!(
                "Host '{host_sel}' not found or not accessible to agents."
            ));
        };
        let decision = evaluate_command_policy(level, &host.tags, command);
        let (policy_str, approval_outcome, risk_codes) = match decision {
            CommandPolicyDecision::Deny { reason: deny_msg } => {
                let _ = self.db.append_agent_audit(AgentAuditInput {
                    session_id: session_id.into(),
                    session_label: session_label.into(),
                    tool: "run".into(),
                    host_id: Some(host.id.clone()),
                    host_label: Some(host.label.clone()),
                    command_or_path: command.into(),
                    policy_decision: "deny".into(),
                    approval_outcome: None,
                    risk_flags: vec![],
                    output_sha256: None,
                    redacted_count: 0,
                    exit_code: None,
                });
                return BrokerResponse::err(deny_msg);
            }
            CommandPolicyDecision::Allow => ("allow".to_string(), None, Vec::new()),
            CommandPolicyDecision::RequireApproval { risk_flags } => {
                let codes: Vec<String> = risk_flags.iter().map(|f| f.code.clone()).collect();
                if self.is_exact_approved(session_id, &host.id, command) {
                    (
                        "require_approval".to_string(),
                        Some("session_exact_cached".to_string()),
                        codes,
                    )
                } else {
                    let prompt = AgentApprovalPrompt {
                        request_id: Uuid::new_v4().to_string(),
                        session_id: session_id.into(),
                        session_label: session_label.into(),
                        tool: "run".into(),
                        targets: vec![to_approval_target(&host, level)],
                        command_or_path: command.into(),
                        diff_preview: None,
                        risk_flags,
                        reason,
                        timeout_secs: APPROVAL_TIMEOUT_SECS,
                    };
                    let outcome = self.approver.request_approval(prompt).await;
                    match outcome {
                        AgentApprovalDecision::AllowOnce => (
                            "require_approval".to_string(),
                            Some(outcome.as_str().into()),
                            codes,
                        ),
                        AgentApprovalDecision::AllowExactForSession => {
                            self.record_exact_approval(session_id, &host.id, command);
                            (
                                "require_approval".to_string(),
                                Some(outcome.as_str().into()),
                                codes,
                            )
                        }
                        AgentApprovalDecision::Deny | AgentApprovalDecision::DenyAndStopAgent => {
                            if outcome == AgentApprovalDecision::DenyAndStopAgent {
                                self.revoke_session(session_id);
                            }
                            let _ = self.db.append_agent_audit(AgentAuditInput {
                                session_id: session_id.into(),
                                session_label: session_label.into(),
                                tool: "run".into(),
                                host_id: Some(host.id.clone()),
                                host_label: Some(host.label.clone()),
                                command_or_path: command.into(),
                                policy_decision: "require_approval".into(),
                                approval_outcome: Some(outcome.as_str().into()),
                                risk_flags: codes,
                                output_sha256: None,
                                redacted_count: 0,
                                exit_code: None,
                            });
                            return BrokerResponse::err(
                                if outcome == AgentApprovalDecision::DenyAndStopAgent {
                                    "Command denied and agent session stopped by user."
                                } else {
                                    "Command denied by user (or approval timed out)."
                                },
                            );
                        }
                    }
                }
            }
        };

        let timeout = Duration::from_secs(timeout_secs.unwrap_or(30).clamp(3, 120));
        match self
            .run_cancellable(self.executor.exec_command(&host.id, command, timeout))
            .await
        {
            Ok(out) => {
                let (stdout_red, c1) = redact_secrets(&out.stdout);
                let (stderr_red, c2) = redact_secrets(&out.stderr);
                let (stdout_trunc, out_cut) =
                    truncate_output(&stdout_red, DEFAULT_MAX_OUTPUT_BYTES);
                let (stderr_trunc, err_cut) =
                    truncate_output(&stderr_red, DEFAULT_MAX_OUTPUT_BYTES);
                let total_redacted = c1 + c2;
                let hash = sha256_hex(&format!("{stdout_trunc}\n{stderr_trunc}"));

                let _ = self.db.append_agent_audit(AgentAuditInput {
                    session_id: session_id.into(),
                    session_label: session_label.into(),
                    tool: "run".into(),
                    host_id: Some(host.id.clone()),
                    host_label: Some(host.label.clone()),
                    command_or_path: command.into(),
                    policy_decision: policy_str,
                    approval_outcome,
                    risk_flags: risk_codes,
                    output_sha256: Some(hash),
                    redacted_count: total_redacted,
                    exit_code: out.exit_code.map(|c| c as i32),
                });

                BrokerResponse::ok(
                    json!({
                        "host": host.label,
                        "exit_code": out.exit_code,
                        "stdout": stdout_trunc,
                        "stderr": stderr_trunc,
                        "truncated": out_cut || err_cut,
                        "redacted_count": total_redacted,
                    }),
                    total_redacted,
                )
            }
            Err(e) => {
                let (err_red, r_cnt) = redact_secrets(&e.to_string());
                let _ = self.db.append_agent_audit(AgentAuditInput {
                    session_id: session_id.into(),
                    session_label: session_label.into(),
                    tool: "run".into(),
                    host_id: Some(host.id.clone()),
                    host_label: Some(host.label.clone()),
                    command_or_path: command.into(),
                    policy_decision: policy_str,
                    approval_outcome,
                    risk_flags: risk_codes,
                    output_sha256: Some(sha256_hex(&err_red)),
                    redacted_count: r_cnt,
                    exit_code: None,
                });
                BrokerResponse::err(err_red)
            }
        }
    }

    async fn handle_run_many(
        &self,
        session_id: &str,
        session_label: &str,
        host_sels: &[String],
        command: &str,
        reason: Option<String>,
        timeout_secs: Option<u64>,
    ) -> BrokerResponse {
        if host_sels.is_empty() {
            return BrokerResponse::err("run_many requires at least one target host.");
        }

        let mut resolved = Vec::new();
        for sel in host_sels {
            let Some((h, lvl)) = self.resolve_visible_host(sel) else {
                return BrokerResponse::err(format!(
                    "Host '{sel}' not found or not accessible to agents."
                ));
            };
            resolved.push((h, lvl));
        }

        // Evaluate policy per host; collect any hosts that need approval into ONE unified dialog.
        let mut need_approval_targets: Vec<ApprovalHostTarget> = Vec::new();
        let mut union_risk_flags: Vec<RiskFlag> = Vec::new();
        for (h, lvl) in &resolved {
            match evaluate_command_policy(*lvl, &h.tags, command) {
                CommandPolicyDecision::Deny { reason: msg } => {
                    return BrokerResponse::err(format!("Host '{}': {msg}", h.label));
                }
                CommandPolicyDecision::Allow => {}
                CommandPolicyDecision::RequireApproval { risk_flags } => {
                    if !self.is_exact_approved(session_id, &h.id, command) {
                        need_approval_targets.push(to_approval_target(h, *lvl));
                        for rf in risk_flags {
                            if !union_risk_flags.iter().any(|x| x.code == rf.code) {
                                union_risk_flags.push(rf);
                            }
                        }
                    }
                }
            }
        }

        let risk_codes: Vec<String> = union_risk_flags.iter().map(|f| f.code.clone()).collect();
        let approval_outcome = if !need_approval_targets.is_empty() {
            let prompt = AgentApprovalPrompt {
                request_id: Uuid::new_v4().to_string(),
                session_id: session_id.into(),
                session_label: session_label.into(),
                tool: "run_many".into(),
                targets: need_approval_targets.clone(),
                command_or_path: command.into(),
                diff_preview: None,
                risk_flags: union_risk_flags,
                reason,
                timeout_secs: APPROVAL_TIMEOUT_SECS,
            };
            let dec = self.approver.request_approval(prompt).await;
            match dec {
                AgentApprovalDecision::AllowOnce => Some(dec.as_str().to_string()),
                AgentApprovalDecision::AllowExactForSession => {
                    for t in &need_approval_targets {
                        self.record_exact_approval(session_id, &t.host_id, command);
                    }
                    Some(dec.as_str().to_string())
                }
                AgentApprovalDecision::Deny | AgentApprovalDecision::DenyAndStopAgent => {
                    if dec == AgentApprovalDecision::DenyAndStopAgent {
                        self.revoke_session(session_id);
                    }
                    let _ = self.db.append_agent_audit(AgentAuditInput {
                        session_id: session_id.into(),
                        session_label: session_label.into(),
                        tool: "run_many".into(),
                        host_id: None,
                        host_label: Some(
                            resolved
                                .iter()
                                .map(|(h, _)| h.label.clone())
                                .collect::<Vec<_>>()
                                .join(", "),
                        ),
                        command_or_path: command.into(),
                        policy_decision: "require_approval".into(),
                        approval_outcome: Some(dec.as_str().into()),
                        risk_flags: risk_codes,
                        output_sha256: None,
                        redacted_count: 0,
                        exit_code: None,
                    });
                    return BrokerResponse::err("Multi-host command denied by user.");
                }
            }
        } else {
            None
        };

        let timeout = Duration::from_secs(timeout_secs.unwrap_or(30).clamp(3, 120));
        let mut results = Vec::with_capacity(resolved.len());
        let mut total_redacted = 0usize;

        for (h, _) in resolved {
            match self
                .run_cancellable(self.executor.exec_command(&h.id, command, timeout))
                .await
            {
                Ok(out) => {
                    let (so, c1) = redact_secrets(&out.stdout);
                    let (se, c2) = redact_secrets(&out.stderr);
                    let (so_t, _) = truncate_output(&so, DEFAULT_MAX_OUTPUT_BYTES / 2);
                    let (se_t, _) = truncate_output(&se, DEFAULT_MAX_OUTPUT_BYTES / 2);
                    let rc = c1 + c2;
                    total_redacted += rc;
                    let _ = self.db.append_agent_audit(AgentAuditInput {
                        session_id: session_id.into(),
                        session_label: session_label.into(),
                        tool: "run_many".into(),
                        host_id: Some(h.id.clone()),
                        host_label: Some(h.label.clone()),
                        command_or_path: command.into(),
                        policy_decision: if approval_outcome.is_some() {
                            "require_approval".into()
                        } else {
                            "allow".into()
                        },
                        approval_outcome: approval_outcome.clone(),
                        risk_flags: risk_codes.clone(),
                        output_sha256: Some(sha256_hex(&format!("{so_t}\n{se_t}"))),
                        redacted_count: rc,
                        exit_code: out.exit_code.map(|c| c as i32),
                    });
                    results.push(json!({
                        "host": h.label,
                        "ok": true,
                        "exit_code": out.exit_code,
                        "stdout": so_t,
                        "stderr": se_t,
                        "redacted_count": rc,
                    }));
                }
                Err(e) => {
                    let (err_red, rc) = redact_secrets(&e.to_string());
                    total_redacted += rc;
                    results.push(json!({
                        "host": h.label,
                        "ok": false,
                        "error": err_red,
                    }));
                }
            }
        }

        BrokerResponse::ok(json!({ "results": results }), total_redacted)
    }

    async fn handle_read_file(
        &self,
        session_id: &str,
        session_label: &str,
        host_sel: &str,
        path: &str,
        offset_line: Option<usize>,
        max_lines: Option<usize>,
    ) -> BrokerResponse {
        let Some((host, level)) = self.resolve_visible_host(host_sel) else {
            return BrokerResponse::err(format!(
                "Host '{host_sel}' not found or not accessible to agents."
            ));
        };
        if level < AgentAccessLevel::ReadOnly {
            return BrokerResponse::err("Denied: read_file requires at least 'read-only' access.");
        }

        let extra_deny = self
            .extra_path_denylist
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        if is_path_denied(path, &extra_deny) {
            let _ = self.db.append_agent_audit(AgentAuditInput {
                session_id: session_id.into(),
                session_label: session_label.into(),
                tool: "read_file".into(),
                host_id: Some(host.id.clone()),
                host_label: Some(host.label.clone()),
                command_or_path: path.into(),
                policy_decision: "deny_path".into(),
                approval_outcome: None,
                risk_flags: vec!["sensitive_path".into()],
                output_sha256: None,
                redacted_count: 0,
                exit_code: None,
            });
            return BrokerResponse::err(format!(
                "Denied: path '{path}' matches Termivex sensitive path denylist."
            ));
        }

        let mut approval_outcome = None;
        if level == AgentAccessLevel::Ask {
            let prompt = AgentApprovalPrompt {
                request_id: Uuid::new_v4().to_string(),
                session_id: session_id.into(),
                session_label: session_label.into(),
                tool: "read_file".into(),
                targets: vec![to_approval_target(&host, level)],
                command_or_path: path.into(),
                diff_preview: None,
                risk_flags: vec![],
                reason: Some(format!("Read remote file {path}")),
                timeout_secs: APPROVAL_TIMEOUT_SECS,
            };
            let dec = self.approver.request_approval(prompt).await;
            match dec {
                AgentApprovalDecision::AllowOnce | AgentApprovalDecision::AllowExactForSession => {
                    approval_outcome = Some(dec.as_str().to_string());
                }
                AgentApprovalDecision::Deny | AgentApprovalDecision::DenyAndStopAgent => {
                    if dec == AgentApprovalDecision::DenyAndStopAgent {
                        self.revoke_session(session_id);
                    }
                    return BrokerResponse::err("File read denied by user.");
                }
            }
        }

        match self
            .run_cancellable(
                self.executor
                    .read_remote_file(&host.id, path, MAX_READ_FILE_BYTES),
            )
            .await
        {
            Ok(raw) => {
                let all_lines: Vec<&str> = raw.lines().collect();
                let total_lines = all_lines.len();
                let start_idx = offset_line.unwrap_or(1).saturating_sub(1).min(total_lines);
                let count = max_lines.unwrap_or(200).clamp(1, 500);
                let end_idx = (start_idx + count).min(total_lines);
                let slice = all_lines[start_idx..end_idx].join("\n");

                let (redacted, r_cnt) = redact_secrets(&slice);
                let (content, truncated) = truncate_output(&redacted, DEFAULT_MAX_OUTPUT_BYTES);
                let hash = sha256_hex(&content);

                let _ = self.db.append_agent_audit(AgentAuditInput {
                    session_id: session_id.into(),
                    session_label: session_label.into(),
                    tool: "read_file".into(),
                    host_id: Some(host.id.clone()),
                    host_label: Some(host.label.clone()),
                    command_or_path: path.into(),
                    policy_decision: if approval_outcome.is_some() {
                        "require_approval".into()
                    } else {
                        "allow".into()
                    },
                    approval_outcome,
                    risk_flags: vec![],
                    output_sha256: Some(hash),
                    redacted_count: r_cnt,
                    exit_code: Some(0),
                });

                BrokerResponse::ok(
                    json!({
                        "host": host.label,
                        "path": path,
                        "start_line": start_idx + 1,
                        "end_line": end_idx,
                        "total_lines": total_lines,
                        "has_more": end_idx < total_lines,
                        "truncated": truncated,
                        "content": content,
                        "redacted_count": r_cnt,
                    }),
                    r_cnt,
                )
            }
            Err(e) => BrokerResponse::err(redact_secrets(&e.to_string()).0),
        }
    }

    async fn handle_propose_edit(
        &self,
        session_id: &str,
        session_label: &str,
        host_sel: &str,
        path: &str,
        new_content: &str,
        reason: Option<String>,
    ) -> BrokerResponse {
        let Some((host, level)) = self.resolve_visible_host(host_sel) else {
            return BrokerResponse::err(format!(
                "Host '{host_sel}' not found or not accessible to agents."
            ));
        };
        if level < AgentAccessLevel::Ask {
            return BrokerResponse::err(
                "Denied: file edits require 'ask' or 'auto' host access (this host is read-only for agents).",
            );
        }
        if new_content.len() > MAX_EDIT_FILE_BYTES {
            return BrokerResponse::err("Proposed file content exceeds 512 KB safety limit.");
        }

        let extra_deny = self
            .extra_path_denylist
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        if is_path_denied(path, &extra_deny) {
            return BrokerResponse::err(format!(
                "Denied: path '{path}' matches Termivex sensitive path denylist."
            ));
        }

        // Fetch existing content (if any) to compute a real unified diff preview for the user!
        let old_content = self
            .run_cancellable(
                self.executor
                    .read_remote_file(&host.id, path, MAX_READ_FILE_BYTES),
            )
            .await
            .unwrap_or_default();
        let diff_preview = build_compact_diff(path, &old_content, new_content);

        let mut risk_flags = Vec::new();
        if path.trim().starts_with("/etc/") {
            risk_flags.push(RiskFlag {
                code: "etc_write".into(),
                description: "Modifies configuration file under /etc".into(),
            });
        }
        let risk_codes: Vec<String> = risk_flags.iter().map(|f| f.code.clone()).collect();

        // `propose_edit` ALWAYS requires explicit native approval at EVERY access level!
        let prompt = AgentApprovalPrompt {
            request_id: Uuid::new_v4().to_string(),
            session_id: session_id.into(),
            session_label: session_label.into(),
            tool: "propose_edit".into(),
            targets: vec![to_approval_target(&host, level)],
            command_or_path: path.into(),
            diff_preview: Some(diff_preview.clone()),
            risk_flags,
            reason,
            timeout_secs: APPROVAL_TIMEOUT_SECS,
        };
        let dec = self.approver.request_approval(prompt).await;
        match dec {
            AgentApprovalDecision::AllowOnce | AgentApprovalDecision::AllowExactForSession => {}
            AgentApprovalDecision::Deny | AgentApprovalDecision::DenyAndStopAgent => {
                if dec == AgentApprovalDecision::DenyAndStopAgent {
                    self.revoke_session(session_id);
                }
                let _ = self.db.append_agent_audit(AgentAuditInput {
                    session_id: session_id.into(),
                    session_label: session_label.into(),
                    tool: "propose_edit".into(),
                    host_id: Some(host.id.clone()),
                    host_label: Some(host.label.clone()),
                    command_or_path: path.into(),
                    policy_decision: "require_approval".into(),
                    approval_outcome: Some(dec.as_str().into()),
                    risk_flags: risk_codes,
                    output_sha256: None,
                    redacted_count: 0,
                    exit_code: None,
                });
                return BrokerResponse::err("Proposed file edit denied by user.");
            }
        }

        match self
            .run_cancellable(self.executor.write_remote_file_with_backup(
                &host.id,
                path,
                new_content,
            ))
            .await
        {
            Ok(backup_path) => {
                let hash = sha256_hex(new_content);
                let _ = self.db.append_agent_audit(AgentAuditInput {
                    session_id: session_id.into(),
                    session_label: session_label.into(),
                    tool: "propose_edit".into(),
                    host_id: Some(host.id.clone()),
                    host_label: Some(host.label.clone()),
                    command_or_path: path.into(),
                    policy_decision: "require_approval".into(),
                    approval_outcome: Some(dec.as_str().into()),
                    risk_flags: risk_codes,
                    output_sha256: Some(hash),
                    redacted_count: 0,
                    exit_code: Some(0),
                });
                BrokerResponse::ok(
                    json!({
                        "host": host.label,
                        "path": path,
                        "applied": true,
                        "backup_path": backup_path,
                    }),
                    0,
                )
            }
            Err(e) => BrokerResponse::err(redact_secrets(&e.to_string()).0),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_docker(
        &self,
        session_id: &str,
        session_label: &str,
        host_sel: &str,
        action: &str,
        container: Option<&str>,
        tail: Option<u32>,
        reason: Option<String>,
    ) -> BrokerResponse {
        let Some((host, level)) = self.resolve_visible_host(host_sel) else {
            return BrokerResponse::err(format!(
                "Host '{host_sel}' not found or not accessible to agents."
            ));
        };
        if level < AgentAccessLevel::ReadOnly {
            return BrokerResponse::err(
                "Denied: docker tool requires at least 'read-only' access.",
            );
        }

        // Detect docker vs podman
        let det = match self
            .run_cancellable(self.executor.exec_command(
                &host.id,
                DETECT_CONTAINER_RUNTIME_CMD,
                Duration::from_secs(8),
            ))
            .await
        {
            Ok(o) => o,
            Err(e) => return BrokerResponse::err(redact_secrets(&e.to_string()).0),
        };
        let Some(runtime) = parse_runtime_detection(&det.stdout) else {
            return BrokerResponse::err("Neither docker nor podman was found on this host.");
        };

        let act_lower = action.trim().to_ascii_lowercase();
        let (is_write, cmd) = match act_lower.as_str() {
            "ps" => (false, runtime.list_containers_cmd().to_string()),
            "logs" => {
                let Some(cid) = container else {
                    return BrokerResponse::err("docker logs requires a container ID or name.");
                };
                if let Err(e) = validate_container_id(cid) {
                    return BrokerResponse::err(e.to_string());
                }
                let n = tail.unwrap_or(100).clamp(1, 500);
                (false, format!("{} logs --tail {n} {cid}", runtime.binary()))
            }
            "inspect" => {
                let Some(cid) = container else {
                    return BrokerResponse::err("docker inspect requires a container ID or name.");
                };
                if let Err(e) = validate_container_id(cid) {
                    return BrokerResponse::err(e.to_string());
                }
                (false, format!("{} inspect {cid}", runtime.binary()))
            }
            "start" | "stop" | "restart" => {
                let Some(cid) = container else {
                    return BrokerResponse::err(format!(
                        "docker {act_lower} requires a container ID or name."
                    ));
                };
                let da = match act_lower.as_str() {
                    "start" => DockerAction::Start,
                    "stop" => DockerAction::Stop,
                    _ => DockerAction::Restart,
                };
                match build_action_cmd(runtime, da, cid) {
                    Ok(c) => (true, c),
                    Err(e) => return BrokerResponse::err(e.to_string()),
                }
            }
            other => {
                return BrokerResponse::err(format!(
                    "Unsupported docker action '{other}'. Allowed: ps, logs, inspect, start, stop, restart."
                ));
            }
        };

        if is_write && level < AgentAccessLevel::Ask {
            return BrokerResponse::err(format!(
                "Denied: docker {act_lower} requires 'ask' or 'auto' host access (this host is read-only for agents)."
            ));
        }
        let needs_approval = if is_write {
            level != AgentAccessLevel::Auto || !detect_risk_flags(&cmd).is_empty()
        } else {
            level == AgentAccessLevel::Ask
        };

        let mut approval_outcome = None;
        if needs_approval && !self.is_exact_approved(session_id, &host.id, &cmd) {
            let prompt = AgentApprovalPrompt {
                request_id: Uuid::new_v4().to_string(),
                session_id: session_id.into(),
                session_label: session_label.into(),
                tool: "docker".into(),
                targets: vec![to_approval_target(&host, level)],
                command_or_path: cmd.clone(),
                diff_preview: None,
                risk_flags: detect_risk_flags(&cmd),
                reason,
                timeout_secs: APPROVAL_TIMEOUT_SECS,
            };
            let dec = self.approver.request_approval(prompt).await;
            match dec {
                AgentApprovalDecision::AllowOnce => {
                    approval_outcome = Some(dec.as_str().to_string());
                }
                AgentApprovalDecision::AllowExactForSession => {
                    self.record_exact_approval(session_id, &host.id, &cmd);
                    approval_outcome = Some(dec.as_str().to_string());
                }
                AgentApprovalDecision::Deny | AgentApprovalDecision::DenyAndStopAgent => {
                    if dec == AgentApprovalDecision::DenyAndStopAgent {
                        self.revoke_session(session_id);
                    }
                    return BrokerResponse::err("Docker action denied by user.");
                }
            }
        }

        match self
            .run_cancellable(
                self.executor
                    .exec_command(&host.id, &cmd, Duration::from_secs(20)),
            )
            .await
        {
            Ok(out) => {
                let (so, c1) = redact_secrets(&out.stdout);
                let (se, c2) = redact_secrets(&out.stderr);
                let rc = c1 + c2;
                let (so_t, trunc) = truncate_output(&so, DEFAULT_MAX_OUTPUT_BYTES);

                let _ = self.db.append_agent_audit(AgentAuditInput {
                    session_id: session_id.into(),
                    session_label: session_label.into(),
                    tool: "docker".into(),
                    host_id: Some(host.id.clone()),
                    host_label: Some(host.label.clone()),
                    command_or_path: cmd.clone(),
                    policy_decision: if needs_approval {
                        "require_approval".into()
                    } else {
                        "allow".into()
                    },
                    approval_outcome,
                    risk_flags: vec![],
                    output_sha256: Some(sha256_hex(&so_t)),
                    redacted_count: rc,
                    exit_code: out.exit_code.map(|c| c as i32),
                });

                if act_lower == "ps" {
                    let containers = parse_containers_json(&out.stdout).unwrap_or_default();
                    BrokerResponse::ok(
                        json!({
                            "host": host.label,
                            "runtime": runtime.binary(),
                            "containers": containers,
                        }),
                        rc,
                    )
                } else {
                    BrokerResponse::ok(
                        json!({
                            "host": host.label,
                            "runtime": runtime.binary(),
                            "action": act_lower,
                            "exit_code": out.exit_code,
                            "stdout": so_t,
                            "stderr": se,
                            "truncated": trunc,
                            "redacted_count": rc,
                        }),
                        rc,
                    )
                }
            }
            Err(e) => BrokerResponse::err(redact_secrets(&e.to_string()).0),
        }
    }

    fn handle_audit_tail(&self, session_id: &str, limit: usize) -> BrokerResponse {
        match self
            .db
            .list_agent_audit(limit.clamp(1, 100), Some(session_id))
        {
            Ok(entries) => BrokerResponse::ok(json!({ "entries": entries }), 0),
            Err(e) => BrokerResponse::err(e.to_string()),
        }
    }
}

fn to_approval_target(host: &HostSummary, level: AgentAccessLevel) -> ApprovalHostTarget {
    ApprovalHostTarget {
        host_id: host.id.clone(),
        host_label: host.label.clone(),
        address: format!("{}@{}:{}", host.username, host.address, host.port),
        tags: host.tags.clone(),
        is_production: has_production_tag(&host.tags),
        access_level: level.as_str().into(),
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Build a compact human-readable unified diff preview for `propose_edit`.
pub fn build_compact_diff(path: &str, old: &str, new: &str) -> String {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut out = Vec::new();
    out.push(format!("--- a/{path}"));
    out.push(format!("+++ b/{path}"));

    let max_len = old_lines.len().max(new_lines.len());
    let mut emitted = 0usize;
    for i in 0..max_len {
        let o = old_lines.get(i).copied();
        let n = new_lines.get(i).copied();
        if o == n {
            continue;
        }
        if let Some(ol) = o {
            out.push(format!("-{:>4} | {ol}", i + 1));
            emitted += 1;
        }
        if let Some(nl) = n {
            out.push(format!("+{:>4} | {nl}", i + 1));
            emitted += 1;
        }
        if emitted >= 120 {
            out.push("... (diff truncated for preview)".into());
            break;
        }
    }
    if emitted == 0 {
        out.push("(no changes)".into());
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::HostInput;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct MockExecutor {
        files: Mutex<HashMap<(String, String), String>>,
        backups: Mutex<Vec<String>>,
    }

    impl MockExecutor {
        fn new() -> Self {
            let mut files = HashMap::new();
            files.insert(
                ("staging".into(), "/etc/nginx/nginx.conf".into()),
                "worker_processes 2;\nAPI_TOKEN=ghp_1234567890abcdefghijklmnop\n".into(),
            );
            Self {
                files: Mutex::new(files),
                backups: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait::async_trait]
    impl AgentExecutor for MockExecutor {
        async fn check_access(&self, _host_id: &str) -> AppResult<u64> {
            Ok(18)
        }

        async fn exec_command(
            &self,
            _host_id: &str,
            command: &str,
            _timeout: Duration,
        ) -> AppResult<ExecOutput> {
            if command.contains("RUNTIME=docker") {
                return Ok(ExecOutput {
                    stdout: "RUNTIME=docker\n".into(),
                    stderr: String::new(),
                    exit_code: Some(0),
                });
            }
            if command.contains("docker ps") {
                return Ok(ExecOutput {
                    stdout: r#"{"ID":"a1b2c3d4e5f6","Names":"api","Image":"nginx:alpine","State":"running","Status":"Up 2 hours","Ports":"80/tcp","Command":"nginx"}"#.into(),
                    stderr: String::new(),
                    exit_code: Some(0),
                });
            }
            if command.contains("uname -s") {
                return Ok(ExecOutput {
                    stdout: "OS=Linux\n===STAT===\ncpu  10 0 5 100 0 0 0\n===MEM===\nMemTotal: 4096000 kB\nMemAvailable: 2048000 kB\n===LOAD===\n0.50 0.40 0.30 1/100 1\n===UPTIME===\n7200.0 1000.0\n===DF===\nFilesystem 1024-blocks Used Available Capacity Mounted on\n/dev/vda1 100000 50000 50000 50% /\n===FAILED===\nworker.service loaded failed failed Worker\n".into(),
                    stderr: String::new(),
                    exit_code: Some(0),
                });
            }
            Ok(ExecOutput {
                stdout: format!("ran: {command}\nDB_PASSWORD=top-secret-db-pass\n"),
                stderr: String::new(),
                exit_code: Some(0),
            })
        }

        async fn read_remote_file(
            &self,
            _host_id: &str,
            path: &str,
            _max_bytes: usize,
        ) -> AppResult<String> {
            Ok(self
                .files
                .lock()
                .unwrap()
                .get(&("staging".into(), path.into()))
                .cloned()
                .unwrap_or_default())
        }

        async fn write_remote_file_with_backup(
            &self,
            _host_id: &str,
            path: &str,
            new_content: &str,
        ) -> AppResult<Option<String>> {
            let bak = format!("{path}.termivex-bak.20261204");
            self.backups.lock().unwrap().push(bak.clone());
            self.files
                .lock()
                .unwrap()
                .insert(("staging".into(), path.into()), new_content.into());
            Ok(Some(bak))
        }
    }

    struct ScriptedApprover {
        decisions: Mutex<Vec<AgentApprovalDecision>>,
        prompt_count: AtomicUsize,
        last_prompt: Mutex<Option<AgentApprovalPrompt>>,
    }

    impl ScriptedApprover {
        fn new(decisions: Vec<AgentApprovalDecision>) -> Self {
            Self {
                decisions: Mutex::new(decisions),
                prompt_count: AtomicUsize::new(0),
                last_prompt: Mutex::new(None),
            }
        }
    }

    #[async_trait::async_trait]
    impl AgentApprover for ScriptedApprover {
        async fn request_approval(&self, prompt: AgentApprovalPrompt) -> AgentApprovalDecision {
            self.prompt_count.fetch_add(1, Ordering::SeqCst);
            *self.last_prompt.lock().unwrap() = Some(prompt);
            let mut q = self.decisions.lock().unwrap();
            if q.is_empty() {
                AgentApprovalDecision::Deny
            } else {
                q.remove(0)
            }
        }
        fn cancel_all(&self) {}
    }

    fn seed_host(db: &VaultDb, label: &str, tags: Vec<&str>, access: &str) {
        db.save_host(HostInput {
            id: None,
            label: label.into(),
            address: format!("{label}.internal"),
            port: 22,
            username: "ops".into(),
            auth_method: "password".into(),
            password: Some("vault-secret-pw".into()),
            ssh_key_id: None,
            identity_file_path: None,
            jump_host_id: None,
            proxy_command: None,
            group_id: None,
            tags: tags.into_iter().map(str::to_string).collect(),
            startup_command: None,
            auto_reconnect: true,
            keepalive_interval_secs: None,
            multiplexer: None,
            multiplexer_session: None,
            status_bar_enabled: true,
            status_poll_secs: None,
            forward_agent: false,
            agent_access: access.into(),
        })
        .unwrap();
    }

    #[tokio::test]
    async fn scripted_fake_agent_exercises_full_broker_policy_redaction_audit_and_kill_switch() {
        let dir = std::env::temp_dir().join(format!("termivex-broker-{}", Uuid::new_v4()));
        let db = Arc::new(VaultDb::open_for_tests(dir.join("vault.sqlite3")).unwrap());
        seed_host(&db, "hidden-db", vec![], "none");
        seed_host(&db, "staging-web", vec!["staging"], "read-only");
        seed_host(&db, "staging-ask", vec!["staging"], "ask");
        // Attempt Auto on production -> DB + Policy must cap at Ask!
        seed_host(&db, "prod-api", vec!["production"], "auto");

        let exec = Arc::new(MockExecutor::new());
        let approver = Arc::new(ScriptedApprover::new(vec![
            AgentApprovalDecision::AllowExactForSession, // 1. restart nginx on staging
            AgentApprovalDecision::Deny,                 // 2. rm -rf on staging
            AgentApprovalDecision::AllowOnce,            // 3. run_many across staging + prod
            AgentApprovalDecision::AllowOnce,            // 4. propose_edit on staging
        ]));

        let broker = AgentBroker::new(db.clone(), exec.clone(), approver.clone());
        let (_sid, token) = broker.create_session("Scripted Fake Agent");

        // 1. list_hosts hides `none`, caps `prod-api` at `ask`, never returns password!
        let r = broker
            .handle_request(BrokerRequest {
                token: token.clone(),
                tool: BrokerToolCall::ListHosts,
            })
            .await;
        assert!(r.ok);
        let raw = r.data.unwrap().to_string();
        assert!(!raw.contains("hidden-db"));
        assert!(!raw.contains("vault-secret-pw"));
        assert!(raw.contains("staging-web"));
        assert!(raw.contains("prod-api"));
        assert!(raw.contains("\"access_level\":\"ask\""));

        // 2. check_access works on visible host and rejects hidden host
        let r_hidden = broker
            .handle_request(BrokerRequest {
                token: token.clone(),
                tool: BrokerToolCall::CheckAccess {
                    host: "hidden-db".into(),
                },
            })
            .await;
        assert!(!r_hidden.ok);

        let r_ok = broker
            .handle_request(BrokerRequest {
                token: token.clone(),
                tool: BrokerToolCall::CheckAccess {
                    host: "staging-web".into(),
                },
            })
            .await;
        assert!(r_ok.ok);
        assert_eq!(r_ok.data.unwrap()["reachable"], true);

        // 3. host_status parses metrics + failed systemd units
        let r_st = broker
            .handle_request(BrokerRequest {
                token: token.clone(),
                tool: BrokerToolCall::HostStatus {
                    host: "staging-web".into(),
                },
            })
            .await;
        assert!(r_st.ok);
        assert_eq!(
            r_st.data.unwrap()["failed_systemd_units"][0],
            "worker.service loaded failed failed Worker"
        );

        // 4. read-only command runs without approval AND redacts DB_PASSWORD from output
        let r_ro = broker
            .handle_request(BrokerRequest {
                token: token.clone(),
                tool: BrokerToolCall::Run {
                    host: "staging-web".into(),
                    command: "uptime".into(),
                    reason: None,
                    timeout_secs: None,
                },
            })
            .await;
        assert!(r_ro.ok);
        assert_eq!(approver.prompt_count.load(Ordering::SeqCst), 0);
        let stdout = r_ro.data.unwrap()["stdout"].as_str().unwrap().to_string();
        assert!(!stdout.contains("top-secret-db-pass"));
        assert!(stdout.contains("[REDACTED by Termivex]"));

        // 4b. read-only host hard-denies writes, edits and container restarts — no prompt at all
        for tool in [
            BrokerToolCall::Run {
                host: "staging-web".into(),
                command: "systemctl restart nginx".into(),
                reason: None,
                timeout_secs: None,
            },
            BrokerToolCall::Run {
                host: "staging-web".into(),
                command: "uptime; rm -rf /tmp/x".into(),
                reason: None,
                timeout_secs: None,
            },
            BrokerToolCall::ProposeEdit {
                host: "staging-web".into(),
                path: "/etc/nginx/nginx.conf".into(),
                new_content: "x\n".into(),
                reason: None,
            },
            BrokerToolCall::Docker {
                host: "staging-web".into(),
                action: "restart".into(),
                container: Some("api".into()),
                tail: None,
                reason: None,
            },
        ] {
            let r = broker
                .handle_request(BrokerRequest {
                    token: token.clone(),
                    tool,
                })
                .await;
            assert!(!r.ok, "read-only host must deny: {:?}", r.error);
        }
        assert_eq!(approver.prompt_count.load(Ordering::SeqCst), 0);

        // 5. on an `ask` host a write prompts once; AllowExactForSession caches exact command
        let r_wr1 = broker
            .handle_request(BrokerRequest {
                token: token.clone(),
                tool: BrokerToolCall::Run {
                    host: "staging-ask".into(),
                    command: "systemctl restart nginx".into(),
                    reason: Some("Apply config".into()),
                    timeout_secs: None,
                },
            })
            .await;
        assert!(r_wr1.ok);
        assert_eq!(approver.prompt_count.load(Ordering::SeqCst), 1);

        let r_wr2 = broker
            .handle_request(BrokerRequest {
                token: token.clone(),
                tool: BrokerToolCall::Run {
                    host: "staging-ask".into(),
                    command: "systemctl restart nginx".into(),
                    reason: None,
                    timeout_secs: None,
                },
            })
            .await;
        assert!(r_wr2.ok);
        assert_eq!(approver.prompt_count.load(Ordering::SeqCst), 1); // reused session approval!

        // 6. destructive command triggers Risk Guard and is denied
        let r_rm = broker
            .handle_request(BrokerRequest {
                token: token.clone(),
                tool: BrokerToolCall::Run {
                    host: "staging-ask".into(),
                    command: "rm -rf /var/www".into(),
                    reason: None,
                    timeout_secs: None,
                },
            })
            .await;
        assert!(!r_rm.ok);
        assert!(
            approver
                .last_prompt
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .risk_flags
                .iter()
                .any(|f| f.code == "destructive_delete")
        );

        // 7. run_many combines hosts into ONE approval prompt
        let r_many = broker
            .handle_request(BrokerRequest {
                token: token.clone(),
                tool: BrokerToolCall::RunMany {
                    hosts: vec!["staging-web".into(), "prod-api".into()],
                    command: "uptime".into(),
                    reason: Some("Fleet check".into()),
                    timeout_secs: None,
                },
            })
            .await;
        assert!(r_many.ok);
        assert_eq!(r_many.data.unwrap()["results"].as_array().unwrap().len(), 2);

        // 8. read_file denies ~/.ssh/id_ed25519 and redacts GitHub token from /etc/nginx/nginx.conf
        let r_deny_file = broker
            .handle_request(BrokerRequest {
                token: token.clone(),
                tool: BrokerToolCall::ReadFile {
                    host: "staging-web".into(),
                    path: "~/.ssh/id_ed25519".into(),
                    offset_line: None,
                    max_lines: None,
                },
            })
            .await;
        assert!(!r_deny_file.ok);

        let r_read = broker
            .handle_request(BrokerRequest {
                token: token.clone(),
                tool: BrokerToolCall::ReadFile {
                    host: "staging-web".into(),
                    path: "/etc/nginx/nginx.conf".into(),
                    offset_line: None,
                    max_lines: None,
                },
            })
            .await;
        assert!(r_read.ok);
        let content = r_read.data.unwrap()["content"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(content.contains("worker_processes 2;"));
        assert!(!content.contains("ghp_1234567890"));

        // 9. propose_edit shows unified diff, requires approval, and creates .termivex-bak backup
        let r_edit = broker
            .handle_request(BrokerRequest {
                token: token.clone(),
                tool: BrokerToolCall::ProposeEdit {
                    host: "staging-ask".into(),
                    path: "/etc/nginx/nginx.conf".into(),
                    new_content: "worker_processes 4;\n".into(),
                    reason: Some("Tune workers".into()),
                },
            })
            .await;
        assert!(r_edit.ok);
        assert!(
            approver
                .last_prompt
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .diff_preview
                .as_deref()
                .unwrap()
                .contains("+   1 | worker_processes 4;")
        );
        assert_eq!(exec.backups.lock().unwrap().len(), 1);

        // 10. docker ps works without approval on read-only host
        let r_dock = broker
            .handle_request(BrokerRequest {
                token: token.clone(),
                tool: BrokerToolCall::Docker {
                    host: "staging-web".into(),
                    action: "ps".into(),
                    container: None,
                    tail: None,
                    reason: None,
                },
            })
            .await;
        assert!(r_dock.ok);
        assert_eq!(r_dock.data.unwrap()["containers"][0]["name"], "api");

        // 11. audit_tail returns session's recorded actions
        let r_audit = broker
            .handle_request(BrokerRequest {
                token: token.clone(),
                tool: BrokerToolCall::AuditTail { limit: Some(25) },
            })
            .await;
        assert!(r_audit.ok);
        assert!(r_audit.data.unwrap()["entries"].as_array().unwrap().len() >= 8);

        // 12. Kill switch immediately revokes the token!
        assert_eq!(broker.kill_switch(), 1);
        let r_after_kill = broker
            .handle_request(BrokerRequest {
                token: token.clone(),
                tool: BrokerToolCall::ListHosts,
            })
            .await;
        assert!(!r_after_kill.ok);

        let _ = std::fs::remove_dir_all(dir);
    }
}
