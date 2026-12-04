//! Termivex AI Agent Broker (`termivex-core::agent`).
//!
//! Enforces zero-trust credential isolation, per-host access levels, risk guards,
//! native interactive approvals, secret redaction, encrypted local audit logging,
//! per-session tokens, and an instant global kill switch.

pub mod broker;
pub mod policy;
pub mod protocol;
pub mod redaction;
pub mod rpc;

pub use broker::{
    AgentApprover, AgentBroker, AgentExecutor, AgentSessionInfo, InteractiveAgentApprover,
    RealSshAgentExecutor,
};
pub use policy::{
    AgentAccessLevel, CommandPolicyDecision, RiskFlag, detect_risk_flags, evaluate_command_policy,
    is_path_denied, is_safe_readonly_command,
};
pub use protocol::{
    AgentApprovalDecision, AgentApprovalPrompt, ApprovalHostTarget, BrokerRequest, BrokerResponse,
    BrokerToolCall,
};
pub use redaction::{DEFAULT_MAX_OUTPUT_BYTES, REDACTED_MARKER, redact_secrets, sha256_hex};
pub use rpc::{
    ENV_AGENT_TOKEN, ENV_BROKER_ADDR, default_broker_endpoint, send_broker_request,
    start_broker_rpc_server,
};
