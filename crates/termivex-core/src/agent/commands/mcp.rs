//! Live MCP server discovery & control for the `/mcp` slash command panel.
//!
//! - Claude Code: queries `control_request: mcp_status` and `mcp_toggle` over `stream-json`
//!   using bounded process-group isolation (zero API cost, zero orphan processes).
//! - Other harnesses (`opencode`, `codex`, `omp`, `antigravity-cli`): inspects standard
//!   user & project MCP configuration files (`opencode.json`, `~/.codex/config.toml`,
//!   `.mcp.json`, `.omp/mcp.json`, `~/.gemini/antigravity-cli/mcp.json`).

use crate::agent::commands::probe::kill_process_tree;
use crate::agent::commands::skills::default_home_dir;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpServerStatus {
    Connected,
    NeedsAuth,
    Failed,
    Disabled,
    Pending,
    Configured,
}

impl McpServerStatus {
    pub fn from_wire(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "connected" => Self::Connected,
            "needs-auth" | "needs_auth" | "needs-signin" | "auth_required" => Self::NeedsAuth,
            "failed" | "error" => Self::Failed,
            "disabled" => Self::Disabled,
            "pending" | "connecting" => Self::Pending,
            _ => Self::Configured,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerInfo {
    pub name: String,
    pub status: McpServerStatus,
    /// Scope group header (e.g. `"user"`, `"project"`, `"local"`).
    pub scope: String,
    pub tool_count: Option<usize>,
    pub error: Option<String>,
    pub enabled: bool,
    pub transport: Option<String>,
}

/// Parse a Claude Code `control_response` for `mcp_status` into structured `McpServerInfo` rows.
pub fn parse_claude_mcp_status_line(
    line: &str,
    expected_req_id: Option<&str>,
) -> Option<Vec<McpServerInfo>> {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let v: Value = serde_json::from_str(trimmed).ok()?;
    if v.get("type").and_then(Value::as_str) != Some("control_response") {
        return None;
    }
    if let Some(req_id) = expected_req_id
        && v.pointer("/response/request_id").and_then(Value::as_str) != Some(req_id)
    {
        return None;
    }

    let arr = v
        .pointer("/response/response/mcpServers")
        .or_else(|| v.pointer("/response/mcpServers"))
        .and_then(Value::as_array)?;

    let mut out = Vec::with_capacity(arr.len());
    for row in arr {
        let Some(name) = row.get("name").and_then(Value::as_str) else {
            continue;
        };
        if name.trim().is_empty() {
            continue;
        }
        let status_raw = row.get("status").and_then(Value::as_str).unwrap_or("");
        let status = McpServerStatus::from_wire(status_raw);
        let scope = row
            .get("source")
            .or_else(|| row.get("scope"))
            .and_then(Value::as_str)
            .unwrap_or("user")
            .to_string();
        let tool_count = row
            .get("tools")
            .and_then(Value::as_array)
            .map(Vec::len)
            .filter(|_| status == McpServerStatus::Connected);
        let error = row
            .get("error")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let transport = row
            .get("transport")
            .or_else(|| row.pointer("/config/type"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        out.push(McpServerInfo {
            name: name.to_string(),
            status,
            scope,
            tool_count,
            error,
            enabled: status != McpServerStatus::Disabled,
            transport,
        });
    }
    Some(out)
}

fn run_claude_mcp_control(
    binary_path: &Path,
    cwd: Option<&Path>,
    requests: &[Value],
    target_req_id: &str,
    timeout: Duration,
) -> Option<Vec<McpServerInfo>> {
    let mut cmd = Command::new(binary_path);
    cmd.args([
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    if let Some(dir) = cwd
        && dir.is_dir()
    {
        cmd.current_dir(dir);
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().ok()?;
    let mut stdin_opt = child.stdin.take();
    if let Some(ref mut stdin) = stdin_opt {
        for req in requests {
            let _ = writeln!(stdin, "{req}");
        }
        let _ = stdin.flush();
    }

    let stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            kill_process_tree(&mut child);
            return None;
        }
    };

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    let deadline = Instant::now() + timeout;
    let mut result: Option<Vec<McpServerInfo>> = None;

    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let rem = (deadline - now).min(Duration::from_millis(120));
        match rx.recv_timeout(rem) {
            Ok(line) => {
                if let Some(servers) = parse_claude_mcp_status_line(&line, Some(target_req_id)) {
                    result = Some(servers);
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if child.try_wait().ok().flatten().is_some() {
                    while let Ok(line) = rx.try_recv() {
                        if let Some(servers) =
                            parse_claude_mcp_status_line(&line, Some(target_req_id))
                        {
                            result = Some(servers);
                        }
                    }
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    drop(stdin_opt);
    kill_process_tree(&mut child);
    result
}

/// Discover live MCP servers for the active harness (with zero-cost config fallback).
pub fn discover_mcp_servers(
    harness_id: &str,
    binary_path: Option<&Path>,
    cwd: Option<&Path>,
    timeout: Duration,
) -> Vec<McpServerInfo> {
    if harness_id == "claude-code"
        && let Some(bin) = binary_path
    {
        let reqs = [
            serde_json::json!({
                "type": "control_request",
                "request_id": "tvx-mcp-init",
                "request": { "subtype": "initialize" }
            }),
            serde_json::json!({
                "type": "control_request",
                "request_id": "tvx-mcp-status",
                "request": { "subtype": "mcp_status" }
            }),
        ];
        if let Some(servers) = run_claude_mcp_control(bin, cwd, &reqs, "tvx-mcp-status", timeout) {
            return servers;
        }
    }

    read_config_mcp_servers(harness_id, default_home_dir().as_deref(), cwd)
}

/// Toggle an MCP server on/off for Claude Code (via live `mcp_toggle` control request +
/// refreshed `mcp_status`). Returns the refreshed server list if available.
pub fn toggle_mcp_server(
    harness_id: &str,
    binary_path: Option<&Path>,
    cwd: Option<&Path>,
    server_name: &str,
    enabled: bool,
    timeout: Duration,
) -> Option<Vec<McpServerInfo>> {
    if harness_id == "claude-code"
        && let Some(bin) = binary_path
    {
        let reqs = [
            serde_json::json!({
                "type": "control_request",
                "request_id": "tvx-mcp-init",
                "request": { "subtype": "initialize" }
            }),
            serde_json::json!({
                "type": "control_request",
                "request_id": "tvx-mcp-toggle",
                "request": {
                    "subtype": "mcp_toggle",
                    "serverName": server_name,
                    "enabled": enabled
                }
            }),
            serde_json::json!({
                "type": "control_request",
                "request_id": "tvx-mcp-status",
                "request": { "subtype": "mcp_status" }
            }),
        ];
        return run_claude_mcp_control(bin, cwd, &reqs, "tvx-mcp-status", timeout);
    }
    None
}

/// Read configured MCP servers directly from standard harness JSON/TOML config files.
pub fn read_config_mcp_servers(
    harness_id: &str,
    home_dir: Option<&Path>,
    project_dir: Option<&Path>,
) -> Vec<McpServerInfo> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut parse_json_mcp_file = |path: PathBuf, scope: &str, root_key: &str| {
        let Ok(raw) = fs::read_to_string(&path) else {
            return;
        };
        let Ok(v) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        let Some(map) = v.get(root_key).and_then(Value::as_object) else {
            return;
        };
        for (name, cfg) in map {
            if seen.insert(name.to_ascii_lowercase()) {
                let disabled = cfg
                    .get("disabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || cfg.get("enabled").and_then(Value::as_bool) == Some(false);
                let transport = cfg
                    .get("type")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                out.push(McpServerInfo {
                    name: name.clone(),
                    status: if disabled {
                        McpServerStatus::Disabled
                    } else {
                        McpServerStatus::Configured
                    },
                    scope: scope.to_string(),
                    tool_count: None,
                    error: None,
                    enabled: !disabled,
                    transport,
                });
            }
        }
    };

    match harness_id {
        "claude-code" => {
            if let Some(proj) = project_dir {
                parse_json_mcp_file(proj.join(".mcp.json"), "project", "mcpServers");
            }
            if let Some(home) = home_dir {
                parse_json_mcp_file(home.join(".claude.json"), "user", "mcpServers");
            }
        }
        "opencode" => {
            if let Some(proj) = project_dir {
                parse_json_mcp_file(proj.join("opencode.json"), "project", "mcp");
            }
            if let Some(home) = home_dir {
                parse_json_mcp_file(home.join(".config/opencode/opencode.json"), "user", "mcp");
            }
        }
        "omp" => {
            if let Some(proj) = project_dir {
                parse_json_mcp_file(proj.join(".omp/mcp.json"), "project", "mcpServers");
            }
            if let Some(home) = home_dir {
                parse_json_mcp_file(home.join(".omp/agent/mcp.json"), "user", "mcpServers");
            }
        }
        "antigravity-cli" => {
            if let Some(proj) = project_dir {
                parse_json_mcp_file(
                    proj.join(".gemini/antigravity-cli/mcp.json"),
                    "project",
                    "mcpServers",
                );
            }
            if let Some(home) = home_dir {
                parse_json_mcp_file(
                    home.join(".gemini/antigravity-cli/mcp.json"),
                    "user",
                    "mcpServers",
                );
            }
        }
        "codex" => {
            if let Some(home) = home_dir {
                let toml_path = home.join(".codex/config.toml");
                if let Ok(raw) = fs::read_to_string(&toml_path)
                    && let Ok(val) = toml::from_str::<toml::Value>(&raw)
                    && let Some(tbl) = val.get("mcp_servers").and_then(toml::Value::as_table)
                {
                    for (name, cfg) in tbl {
                        if seen.insert(name.to_ascii_lowercase()) {
                            let enabled = cfg
                                .get("enabled")
                                .and_then(toml::Value::as_bool)
                                .unwrap_or(true);
                            out.push(McpServerInfo {
                                name: name.clone(),
                                status: if enabled {
                                    McpServerStatus::Configured
                                } else {
                                    McpServerStatus::Disabled
                                },
                                scope: "user".to_string(),
                                tool_count: None,
                                error: None,
                                enabled,
                                transport: None,
                            });
                        }
                    }
                }
            }
        }
        _ => {
            if let Some(proj) = project_dir {
                parse_json_mcp_file(proj.join(".mcp.json"), "project", "mcpServers");
            }
        }
    }

    out.sort_by(|a, b| a.scope.cmp(&b.scope).then_with(|| a.name.cmp(&b.name)));
    out
}
