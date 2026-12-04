//! Wire protocol types between `tvx` CLI / MCP adapters and the Termivex Agent Broker,
//! plus native approval prompt types bridged via `EventBus`.

use crate::agent::policy::RiskFlag;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerRequest {
    pub token: String,
    pub tool: BrokerToolCall,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "name", content = "args", rename_all = "snake_case")]
pub enum BrokerToolCall {
    ListHosts,
    CheckAccess {
        host: String,
    },
    HostStatus {
        host: String,
    },
    Run {
        host: String,
        command: String,
        #[serde(default)]
        reason: Option<String>,
        #[serde(default)]
        timeout_secs: Option<u64>,
    },
    RunMany {
        hosts: Vec<String>,
        command: String,
        #[serde(default)]
        reason: Option<String>,
        #[serde(default)]
        timeout_secs: Option<u64>,
    },
    ReadFile {
        host: String,
        path: String,
        #[serde(default)]
        offset_line: Option<usize>,
        #[serde(default)]
        max_lines: Option<usize>,
    },
    ProposeEdit {
        host: String,
        path: String,
        new_content: String,
        #[serde(default)]
        reason: Option<String>,
    },
    Docker {
        host: String,
        action: String,
        #[serde(default)]
        container: Option<String>,
        #[serde(default)]
        tail: Option<u32>,
        #[serde(default)]
        reason: Option<String>,
    },
    AuditTail {
        #[serde(default)]
        limit: Option<usize>,
    },
    /// Internal: asked by the `ssh`/`scp`/`sftp` guard shim before a direct connection.
    /// Not exposed as an MCP tool.
    GuardDirectSsh {
        program: String,
        command: String,
        targets: Vec<String>,
    },
}

impl BrokerToolCall {
    pub fn tool_name(&self) -> &'static str {
        match self {
            Self::ListHosts => "list_hosts",
            Self::CheckAccess { .. } => "check_access",
            Self::HostStatus { .. } => "host_status",
            Self::Run { .. } => "run",
            Self::RunMany { .. } => "run_many",
            Self::ReadFile { .. } => "read_file",
            Self::ProposeEdit { .. } => "propose_edit",
            Self::Docker { .. } => "docker",
            Self::AuditTail { .. } => "audit_tail",
            Self::GuardDirectSsh { .. } => "guard_direct_ssh",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub redacted_count: usize,
}

impl BrokerResponse {
    pub fn ok(data: Value, redacted_count: usize) -> Self {
        Self {
            ok: true,
            data: Some(data),
            error: None,
            redacted_count,
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            data: None,
            error: Some(msg.into()),
            redacted_count: 0,
        }
    }
}

/// Target host summary shown in the native GPUI Approval Dialog.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalHostTarget {
    pub host_id: String,
    pub host_label: String,
    pub address: String,
    pub tags: Vec<String>,
    pub is_production: bool,
    pub access_level: String,
}

/// Native approval dialog payload emitted over `CoreEvent::AgentApprovalPrompt`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentApprovalPrompt {
    pub request_id: String,
    pub session_id: String,
    pub session_label: String,
    pub tool: String,
    pub targets: Vec<ApprovalHostTarget>,
    /// Exact command (for `run` / `run_many` / `docker`) or remote file path (for `read_file` / `propose_edit`).
    pub command_or_path: String,
    /// Optional unified diff preview (populated for `propose_edit`).
    pub diff_preview: Option<String>,
    pub risk_flags: Vec<RiskFlag>,
    pub reason: Option<String>,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentApprovalDecision {
    AllowOnce,
    AllowExactForSession,
    Deny,
    DenyAndStopAgent,
}

impl AgentApprovalDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AllowOnce => "allow_once",
            Self::AllowExactForSession => "allow_exact_session",
            Self::Deny => "deny",
            Self::DenyAndStopAgent => "deny_and_stop_agent",
        }
    }
}
