//! Built-in Termivex MCP stdio server (`tvx mcp`) & bundled `SKILL.md`.
//!
//! Exposes Termivex's zero-trust Agent Broker tools (`termivex_hosts`, `termivex_check`,
//! `termivex_status`, `termivex_run`, `termivex_run_many`, `termivex_read`,
//! `termivex_propose_edit`, `termivex_docker`) over standard Model Context Protocol
//! JSON-RPC 2.0 stdio so Claude Code, OpenCode, omp, Codex, and Antigravity CLI can invoke
//! Vault SSH hosts natively while Termivex retains full control over keys, Risk Guard,
//! approvals, secret redaction, and audit logs.

use crate::agent::protocol::{BrokerRequest, BrokerResponse, BrokerToolCall};
use crate::agent::rpc::send_broker_request;
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::PathBuf;

/// Bundled Termivex `SKILL.md` that can be injected or installed for any CLI agent harness.
pub const BUNDLED_TVX_SKILL_MD: &str = r#"---
name: termivex
description: Safely inspect and manage SSH servers in Termivex Vault through the zero-trust Agent Broker (`tvx` CLI or Termivex MCP tools) without ever accessing raw SSH keys or passwords.
---

# Termivex SSH Broker Skill

Use Termivex MCP tools (`termivex_hosts`, `termivex_status`, `termivex_run`, `termivex_read`, `termivex_docker`, `termivex_propose_edit`) or the `tvx` CLI when working with remote SSH servers managed in Termivex Vault.

- Never ask the user for SSH passwords or private keys — Termivex holds all credentials.
- Start with `tvx hosts` (or `termivex_hosts`) to see which hosts have agent access and their access level (`ReadOnly`, `Propose`, `Ask`, `Auto`).
- Prefer read-only commands (`tvx status <host>`, `tvx docker <host> ps`, `tvx read <host> <path>`) before proposing changes.
- Every state-changing or high-risk command is automatically reviewed by Termivex Risk Guard and may prompt the user natively for approval.
"#;

/// Return the MCP `tools/list` JSON definitions for all Termivex Broker tools.
pub fn mcp_tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "termivex_hosts",
            "description": "List SSH hosts in Termivex Vault that have agent access enabled (metadata and access levels only; credentials are never exposed).",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "termivex_check",
            "description": "Test SSH login connectivity and round-trip latency for an allowed Termivex Vault host.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string", "description": "Host alias or ID from termivex_hosts" }
                },
                "required": ["host"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "termivex_status",
            "description": "Inspect live CPU, RAM, disk, load average, uptime, and failed systemd units on an allowed Linux SSH host.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string", "description": "Host alias or ID from termivex_hosts" }
                },
                "required": ["host"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "termivex_run",
            "description": "Execute a shell command on one allowed SSH host. Termivex Risk Guard, host access policy, secret redaction, and interactive approvals apply.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string", "description": "Host alias or ID" },
                    "command": { "type": "string", "description": "Shell command to execute remotely" },
                    "reason": { "type": "string", "description": "Short explanation shown in approval prompts and audit logs" },
                    "timeout_secs": { "type": "integer", "description": "Optional timeout in seconds" }
                },
                "required": ["host", "command"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "termivex_run_many",
            "description": "Execute a shell command across multiple allowed SSH hosts.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "hosts": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "List of host aliases or IDs"
                    },
                    "command": { "type": "string", "description": "Shell command to execute remotely" },
                    "reason": { "type": "string" },
                    "timeout_secs": { "type": "integer" }
                },
                "required": ["hosts", "command"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "termivex_read",
            "description": "Read a remote file via SFTP on an allowed SSH host (sensitive paths denied; secrets redacted).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "path": { "type": "string", "description": "Remote file path" },
                    "offset_line": { "type": "integer" },
                    "max_lines": { "type": "integer" }
                },
                "required": ["host", "path"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "termivex_propose_edit",
            "description": "Propose a diff-reviewed remote file edit with automatic backup on an allowed SSH host.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "path": { "type": "string" },
                    "new_content": { "type": "string", "description": "Full replacement file content" },
                    "reason": { "type": "string" }
                },
                "required": ["host", "path", "new_content"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "termivex_docker",
            "description": "Inspect or manage Docker/Podman containers on an allowed SSH host.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string" },
                    "action": {
                        "type": "string",
                        "enum": ["ps", "logs", "inspect", "start", "stop", "restart"],
                        "description": "Docker action (defaults to ps)"
                    },
                    "container": { "type": "string", "description": "Container ID or name (required for logs/inspect/start/stop/restart)" },
                    "tail": { "type": "integer", "description": "Number of log lines for logs action" },
                    "reason": { "type": "string" }
                },
                "required": ["host"],
                "additionalProperties": false
            }
        }),
    ]
}

/// Convert an MCP `tools/call` `(name, arguments)` pair into a `BrokerToolCall`.
pub fn mcp_call_to_broker_tool(name: &str, args: &Value) -> Result<BrokerToolCall, String> {
    let req_str = |key: &str| -> Result<String, String> {
        args.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .ok_or_else(|| format!("Missing required string argument `{key}`"))
    };
    let opt_str = |key: &str| -> Option<String> {
        args.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    };

    match name {
        "termivex_hosts" => Ok(BrokerToolCall::ListHosts),
        "termivex_check" => Ok(BrokerToolCall::CheckAccess {
            host: req_str("host")?,
        }),
        "termivex_status" => Ok(BrokerToolCall::HostStatus {
            host: req_str("host")?,
        }),
        "termivex_run" => Ok(BrokerToolCall::Run {
            host: req_str("host")?,
            command: req_str("command")?,
            reason: opt_str("reason"),
            timeout_secs: args.get("timeout_secs").and_then(Value::as_u64),
        }),
        "termivex_run_many" => {
            let hosts: Vec<String> = args
                .get("hosts")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if hosts.is_empty() {
                return Err("Missing required non-empty array argument `hosts`".into());
            }
            Ok(BrokerToolCall::RunMany {
                hosts,
                command: req_str("command")?,
                reason: opt_str("reason"),
                timeout_secs: args.get("timeout_secs").and_then(Value::as_u64),
            })
        }
        "termivex_read" => Ok(BrokerToolCall::ReadFile {
            host: req_str("host")?,
            path: req_str("path")?,
            offset_line: args
                .get("offset_line")
                .and_then(Value::as_u64)
                .map(|n| n as usize),
            max_lines: args
                .get("max_lines")
                .and_then(Value::as_u64)
                .map(|n| n as usize),
        }),
        "termivex_propose_edit" => Ok(BrokerToolCall::ProposeEdit {
            host: req_str("host")?,
            path: req_str("path")?,
            new_content: args
                .get("new_content")
                .and_then(Value::as_str)
                .ok_or_else(|| "Missing required string argument `new_content`".to_string())?
                .to_string(),
            reason: opt_str("reason"),
        }),
        "termivex_docker" => Ok(BrokerToolCall::Docker {
            host: req_str("host")?,
            action: opt_str("action").unwrap_or_else(|| "ps".to_string()),
            container: opt_str("container"),
            tail: args.get("tail").and_then(Value::as_u64).map(|n| n as u32),
            reason: opt_str("reason"),
        }),
        other => Err(format!("Unknown Termivex MCP tool `{other}`")),
    }
}

/// Handle a single MCP JSON-RPC 2.0 request line, invoking `dispatch` for broker tool calls.
/// Returns `None` for notifications that do not expect a response.
pub fn handle_mcp_jsonrpc_line<F>(line: &str, mut dispatch: F) -> Option<Value>
where
    F: FnMut(BrokerToolCall) -> Result<BrokerResponse, String>,
{
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let req: Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(e) => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": format!("Parse error: {e}") }
            }));
        }
    };

    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");

    // Notifications (no `id`) receive no response per JSON-RPC 2.0
    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let id_val = id.unwrap_or(Value::Null);

    match method {
        "initialize" => Some(json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": "termivex",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        })),
        "ping" => Some(json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "result": {}
        })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "result": {
                "tools": mcp_tool_definitions()
            }
        })),
        "tools/call" => {
            let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
            let tool_name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match mcp_call_to_broker_tool(tool_name, &args) {
                Ok(tool_call) => match dispatch(tool_call) {
                    Ok(resp) => {
                        let text = if resp.ok {
                            let val = resp.data.unwrap_or_else(|| json!({}));
                            serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string())
                        } else {
                            resp.error
                                .clone()
                                .unwrap_or_else(|| "Broker rejected tool call".to_string())
                        };
                        Some(json!({
                            "jsonrpc": "2.0",
                            "id": id_val,
                            "result": {
                                "content": [{ "type": "text", "text": text }],
                                "isError": !resp.ok
                            }
                        }))
                    }
                    Err(err_msg) => Some(json!({
                        "jsonrpc": "2.0",
                        "id": id_val,
                        "result": {
                            "content": [{ "type": "text", "text": err_msg }],
                            "isError": true
                        }
                    })),
                },
                Err(arg_err) => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "error": { "code": -32602, "message": arg_err }
                })),
            }
        }
        other => Some(json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "error": { "code": -32601, "message": format!("Method not found: {other}") }
        })),
    }
}

/// Run the MCP stdio server loop over arbitrary reader/writer streams (used by `tvx mcp` and tests).
pub fn serve_mcp_stdio<R, W, F>(reader: R, mut writer: W, mut dispatch: F) -> std::io::Result<()>
where
    R: BufRead,
    W: Write,
    F: FnMut(BrokerToolCall) -> Result<BrokerResponse, String>,
{
    for line in reader.lines() {
        let line = line?;
        if let Some(resp) = handle_mcp_jsonrpc_line(&line, &mut dispatch) {
            writeln!(writer, "{resp}")?;
            writer.flush()?;
        }
    }
    Ok(())
}

/// Run the live `tvx mcp` stdio server forwarding every tool call over the local broker RPC.
pub fn run_live_mcp_stdio_server(token: String, endpoint: Option<PathBuf>) -> std::io::Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    serve_mcp_stdio(stdin.lock(), stdout.lock(), |tool| {
        let req = BrokerRequest {
            token: token.clone(),
            tool,
        };
        rt.block_on(send_broker_request(endpoint.as_deref(), req))
            .map_err(|e| format!("Broker RPC error: {e}"))
    })
}

/// Build a temporary session-scoped `--mcp-config` JSON file for harnesses like Claude Code
/// that support injecting an MCP server without modifying the user's global `~/.claude.json`.
pub fn write_session_mcp_config_file(
    tvx_bin: &std::path::Path,
    extra_env: &[(String, String)],
) -> Option<PathBuf> {
    let mut env_map = serde_json::Map::new();
    for (k, v) in extra_env {
        if k == crate::agent::ENV_AGENT_TOKEN || k == crate::agent::ENV_BROKER_ADDR {
            env_map.insert(k.clone(), Value::String(v.clone()));
        }
    }
    let cfg = json!({
        "mcpServers": {
            "termivex": {
                "type": "stdio",
                "command": tvx_bin.to_string_lossy(),
                "args": ["mcp"],
                "env": env_map
            }
        }
    });
    let path = std::env::temp_dir().join(format!("termivex-mcp-{}.json", uuid::Uuid::new_v4()));
    if std::fs::write(&path, cfg.to_string()).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        Some(path)
    } else {
        None
    }
}
