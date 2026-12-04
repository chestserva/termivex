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

fn run_claude_mcp_control<F>(
    binary_path: &Path,
    cwd: Option<&Path>,
    initial_requests: &[Value],
    status_req_id_prefix: &str,
    wait_for_settle: bool,
    timeout: Duration,
    mut on_snapshot: F,
) -> Option<Vec<McpServerInfo>>
where
    F: FnMut(&[McpServerInfo]),
{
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
        for req in initial_requests {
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
    let mut latest: Option<Vec<McpServerInfo>> = None;
    let mut initialized = false;
    let mut poll_seq: u64 = 0;
    let mut active_status_id: Option<String> = None;
    let mut next_poll_at: Option<Instant> = None;

    let send_status_poll = |stdin_opt: &mut Option<std::process::ChildStdin>,
                            poll_seq: &mut u64,
                            active_status_id: &mut Option<String>| {
        if let Some(ref mut stdin) = *stdin_opt {
            *poll_seq += 1;
            let req_id = format!("{status_req_id_prefix}-{}", *poll_seq);
            let req = serde_json::json!({
                "type": "control_request",
                "request_id": req_id,
                "request": { "subtype": "mcp_status" }
            });
            let _ = writeln!(stdin, "{req}");
            let _ = stdin.flush();
            *active_status_id = Some(req_id);
        }
    };

    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }

        if let Some(at) = next_poll_at
            && now >= at
            && active_status_id.is_none()
        {
            next_poll_at = None;
            send_status_poll(&mut stdin_opt, &mut poll_seq, &mut active_status_id);
        }

        let rem = (deadline - now).min(Duration::from_millis(120));
        match rx.recv_timeout(rem) {
            Ok(line) => {
                // Wait for `initialize` control_response before issuing the first `mcp_status`
                if !initialized && line.contains("\"tvx-mcp-init\"") {
                    initialized = true;
                    // Give fast MCP servers a tiny beat to finish handshaking, then poll
                    next_poll_at = Some(Instant::now() + Duration::from_millis(350));
                }
                if let Some(ref expected_id) = active_status_id
                    && let Some(mut servers) =
                        parse_claude_mcp_status_line(&line, Some(expected_id.as_str()))
                {
                    sort_mcp_servers(&mut servers);
                    active_status_id = None;
                    let still_pending =
                        servers.iter().any(|s| s.status == McpServerStatus::Pending);
                    on_snapshot(&servers);
                    latest = Some(servers);
                    if !wait_for_settle || !still_pending {
                        break;
                    }
                    // Poll again in 700ms until all pending servers finish connecting/failing
                    next_poll_at = Some(Instant::now() + Duration::from_millis(700));
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if child.try_wait().ok().flatten().is_some() {
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    drop(stdin_opt);
    kill_process_tree(&mut child);
    latest
}

fn sort_mcp_servers(servers: &mut [McpServerInfo]) {
    let scope_rank = |s: &str| match s.to_ascii_lowercase().as_str() {
        "user" => 0,
        "project" => 1,
        "local" => 2,
        _ => 3,
    };
    let status_rank = |st: McpServerStatus| match st {
        McpServerStatus::Connected => 0,
        McpServerStatus::NeedsAuth => 1,
        McpServerStatus::Pending => 2,
        McpServerStatus::Configured => 3,
        McpServerStatus::Failed => 4,
        McpServerStatus::Disabled => 5,
    };
    servers.sort_by(|a, b| {
        scope_rank(&a.scope)
            .cmp(&scope_rank(&b.scope))
            .then_with(|| status_rank(a.status).cmp(&status_rank(b.status)))
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
    });
}

/// Discover live MCP servers for the active harness, invoking `on_snapshot` progressively as
/// pending servers finish connecting (with zero-cost config fallback for non-Claude harnesses).
pub fn discover_mcp_servers_streaming<F>(
    harness_id: &str,
    binary_path: Option<&Path>,
    cwd: Option<&Path>,
    timeout: Duration,
    mut on_snapshot: F,
) -> Vec<McpServerInfo>
where
    F: FnMut(Vec<McpServerInfo>),
{
    if harness_id == "claude-code"
        && let Some(bin) = binary_path
    {
        let reqs = [serde_json::json!({
            "type": "control_request",
            "request_id": "tvx-mcp-init",
            "request": { "subtype": "initialize" }
        })];
        if let Some(servers) =
            run_claude_mcp_control(bin, cwd, &reqs, "tvx-mcp-status", true, timeout, |snap| {
                on_snapshot(snap.to_vec())
            })
        {
            return servers;
        }
    }

    let fallback = read_config_mcp_servers(harness_id, default_home_dir().as_deref(), cwd);
    on_snapshot(fallback.clone());
    fallback
}

/// Discover live MCP servers for the active harness (blocking convenience wrapper).
pub fn discover_mcp_servers(
    harness_id: &str,
    binary_path: Option<&Path>,
    cwd: Option<&Path>,
    timeout: Duration,
) -> Vec<McpServerInfo> {
    discover_mcp_servers_streaming(harness_id, binary_path, cwd, timeout, |_| {})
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
        ];
        return run_claude_mcp_control(bin, cwd, &reqs, "tvx-mcp-status", true, timeout, |_| {});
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
