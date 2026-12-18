//! Multi-harness headless streaming chat engine.
//!
//! Spawns the user's own installed CLI agent harness (`claude`, `codex`, `opencode`,
//! `pi`, `omp`, `agy`, or custom CLI) with Termivex Agent Broker environment variables,
//! model/effort/permission controls, and attached files injected. Parses each harness's
//! native NDJSON stream into normalized `AgentChatEvent`s (including live token usage),
//! and supports immediate cancellation (Stop button / global Kill Switch).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Stdio};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AgentPermissionMode {
    #[default]
    Ask,
    AcceptEdits,
    FullAccess,
}

impl AgentPermissionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::AcceptEdits => "accept_edits",
            Self::FullAccess => "full_access",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "accept_edits" | "accept-edits" | "acceptedits" => Self::AcceptEdits,
            "full_access" | "full-access" | "full" | "bypass" => Self::FullAccess,
            _ => Self::Ask,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask for approval",
            Self::AcceptEdits => "Accept edits",
            Self::FullAccess => "Full access",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Ask => "Ask",
            Self::AcceptEdits => "Edits",
            Self::FullAccess => "Full",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AgentEffortLevel {
    Low,
    Medium,
    #[default]
    High,
    Max,
}

impl AgentEffortLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Max => "max",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Med",
            Self::High => "High",
            Self::Max => "Max",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessModelOption {
    pub id: String,
    pub label: String,
    pub description: String,
    #[serde(default)]
    pub effort_levels: Vec<String>,
    #[serde(default)]
    pub is_default: bool,
}

/// Honest initial entry before live CLI model discovery completes (no hardcoded model names).
pub fn default_model_entry(harness_id: &str) -> HarnessModelOption {
    let desc = match harness_id {
        "claude-code" => "Use your Claude Code default model",
        "codex" => "Use your Codex CLI default model",
        "opencode" => "Use your OpenCode default model",
        "pi" => "Use your Pi default model",
        "omp" => "Use your Oh My Pi default model",
        "antigravity-cli" => "Use your Antigravity CLI default model",
        _ => "Use the harness's configured default model",
    };
    HarnessModelOption {
        id: String::new(),
        label: "Default (CLI config)".into(),
        description: desc.into(),
        effort_levels: Vec::new(),
        is_default: true,
    }
}

/// Live-query available providers & models directly from the installed harness CLI
/// (no hardcoded/hallucinated model lists).
pub fn discover_harness_models(harness_id: &str, binary_path: &Path) -> Vec<HarnessModelOption> {
    let mut out = vec![default_model_entry(harness_id)];
    let discovered = match harness_id {
        "claude-code" => discover_claude_models(binary_path),
        "codex" => discover_codex_models(binary_path),
        "omp" => discover_omp_models(binary_path),
        "antigravity-cli" => discover_line_models(binary_path, &["models"], harness_id),
        "opencode" => discover_line_models(binary_path, &["models"], harness_id),
        "pi" => discover_line_models(binary_path, &["--list-models"], harness_id),
        _ => Vec::new(),
    };

    if !discovered.is_empty() {
        // If the CLI itself tells us which real model is default, update our Default row description
        if let Some(def) = discovered.iter().find(|m| m.is_default) {
            out[0].description = format!("Resolves to {} on this CLI", def.label);
        }
        out.extend(discovered);
    }
    out
}

/// Query Claude Code's live picker via `stream-json` `control_request` (`list_models`) — zero API turn!
fn discover_claude_models(binary_path: &Path) -> Vec<HarnessModelOption> {
    let stdin_payload = "{\"type\":\"control_request\",\"request_id\":\"tvx-models\",\"request\":{\"subtype\":\"list_models\"}}\n";
    let stdout = run_interactive_probe(
        binary_path,
        &[
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
        ],
        &[(0, stdin_payload)],
        |line| line.contains("\"control_response\"") && line.contains("tvx-models"),
        Duration::from_secs(6),
    );
    stdout
        .as_deref()
        .map(parse_claude_models_response)
        .unwrap_or_default()
}

/// Query Codex CLI's live model catalog via `codex app-server` JSON-RPC `model/list`.
fn discover_codex_models(binary_path: &Path) -> Vec<HarnessModelOption> {
    let init = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"clientInfo\":{\"name\":\"termivex\",\"version\":\"",
        env!("CARGO_PKG_VERSION"),
        "\"}}}\n"
    );
    let req = "{\"jsonrpc\":\"2.0\",\"method\":\"initialized\",\"params\":{}}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"model/list\",\"params\":{\"limit\":60}}\n";
    let stdout = run_interactive_probe(
        binary_path,
        &["app-server"],
        &[(0, init), (200, req)],
        |line| line.contains("\"id\":2") && line.contains("\"data\""),
        Duration::from_secs(6),
    );
    stdout
        .as_deref()
        .map(parse_codex_models_response)
        .unwrap_or_default()
}

/// Query Oh My Pi (`omp`) live model catalog via `omp --mode acp` JSON-RPC `session/new`.
fn discover_omp_models(binary_path: &Path) -> Vec<HarnessModelOption> {
    let cwd = std::env::temp_dir().to_string_lossy().to_string();
    let init = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":1,\"clientCapabilities\":{}}}\n";
    let sess = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"session/new\",\"params\":{{\"cwd\":{},\"mcpServers\":[]}}}}\n",
        serde_json::to_string(&cwd).unwrap_or_else(|_| "\"/tmp\"".into())
    );
    let stdout = run_interactive_probe(
        binary_path,
        &["--mode", "acp"],
        &[(0, init), (250, &sess)],
        |line| line.contains("\"id\":2") && line.contains("\"configOptions\""),
        Duration::from_secs(6),
    );
    stdout
        .as_deref()
        .map(parse_omp_acp_models_response)
        .unwrap_or_default()
}

fn discover_line_models(
    binary_path: &Path,
    args: &[&str],
    harness_id: &str,
) -> Vec<HarnessModelOption> {
    let Some(stdout) = run_command_with_timeout(binary_path, args, Duration::from_secs(6)) else {
        return Vec::new();
    };
    let mut parsed = Vec::new();
    let mut agy_raw: Vec<(String, String)> = Vec::new();
    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line.is_empty()
            || line.starts_with("Fetching")
            || line.starts_with("Available")
            || line.starts_with("Provider")
            || line.starts_with("---")
        {
            continue;
        }
        if harness_id == "antigravity-cli" {
            let mut parts = line.split('\t');
            let id = parts.next().unwrap_or("").trim();
            let label = parts.next().unwrap_or(id).trim();
            if !id.is_empty() && !id.contains(' ') {
                agy_raw.push((id.to_string(), label.to_string()));
            }
        } else if harness_id == "opencode" {
            if !line.contains(' ') && line.contains('/') {
                let short = line.split('/').next_back().unwrap_or(line);
                parsed.push(HarnessModelOption {
                    id: line.to_string(),
                    label: short.to_string(),
                    description: line.to_string(),
                    effort_levels: Vec::new(),
                    is_default: false,
                });
            }
        } else if harness_id == "pi" {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() >= 2 && !cols[0].eq_ignore_ascii_case("provider") {
                let id = format!("{}/{}", cols[0], cols[1]);
                parsed.push(HarnessModelOption {
                    id: id.clone(),
                    label: cols[1].to_string(),
                    description: cols[0].to_string(),
                    effort_levels: Vec::new(),
                    is_default: false,
                });
            }
        }
        if parsed.len() >= 80 || agy_raw.len() >= 80 {
            break;
        }
    }
    if harness_id == "antigravity-cli" {
        return dedupe_antigravity_models(agy_raw);
    }
    parsed
}

const AGY_TIERS: &[(&str, &str, &str)] = &[
    ("-low", " (Low)", "low"),
    ("-medium", " (Medium)", "medium"),
    ("-high", " (High)", "high"),
    ("-xhigh", " (XHigh)", "max"),
];

/// Group tiered Antigravity CLI models (e.g. `gemini-4-hydrogen-low` / `-medium` / `-high` / `-xhigh`)
/// into a single clean model entry whose thinking tier is controlled via `effort_levels`.
pub fn dedupe_antigravity_models(raw: Vec<(String, String)>) -> Vec<HarnessModelOption> {
    let mut order: Vec<String> = Vec::new();
    let mut grouped: HashMap<String, (String, Vec<String>)> = HashMap::new();

    for (id, label) in raw {
        let matched = AGY_TIERS.iter().find_map(|&(id_sfx, lbl_sfx, effort)| {
            let base_id = id.strip_suffix(id_sfx)?;
            let base_lbl = label.strip_suffix(lbl_sfx).unwrap_or(&label);
            Some((
                base_id.to_string(),
                base_lbl.to_string(),
                effort.to_string(),
            ))
        });

        match matched {
            Some((base_id, base_lbl, effort)) => {
                let entry = grouped.entry(base_id.clone()).or_insert_with(|| {
                    order.push(base_id.clone());
                    (base_lbl, Vec::new())
                });
                if !entry.1.contains(&effort) {
                    entry.1.push(effort);
                }
            }
            None => {
                let id_key = id.clone();
                grouped.entry(id_key).or_insert_with(|| {
                    order.push(id);
                    (label, Vec::new())
                });
            }
        }
    }

    let canonical = ["low", "medium", "high", "max"];
    order
        .into_iter()
        .filter_map(|id| {
            let (label, mut tiers) = grouped.remove(&id)?;
            tiers.sort_by_key(|t| canonical.iter().position(|c| c == t).unwrap_or(usize::MAX));
            Some(HarnessModelOption {
                description: id.clone(),
                id,
                label,
                effort_levels: tiers,
                is_default: false,
            })
        })
        .collect()
}

/// Resolve a deduplicated Antigravity base model ID + chosen effort into the exact CLI tier ID.
pub fn resolve_antigravity_model_id(
    selected_id: &str,
    effort: AgentEffortLevel,
    catalog: &[HarnessModelOption],
) -> String {
    let Some(opt) = catalog.iter().find(|m| m.id == selected_id) else {
        return selected_id.to_string();
    };
    if opt.effort_levels.is_empty() {
        return selected_id.to_string();
    }
    let chosen = if opt.effort_levels.iter().any(|l| l == effort.as_str()) {
        effort.as_str()
    } else if opt.effort_levels.iter().any(|l| l == "high") {
        "high"
    } else if opt.effort_levels.iter().any(|l| l == "medium") {
        "medium"
    } else {
        opt.effort_levels
            .first()
            .map(String::as_str)
            .unwrap_or("high")
    };
    let suffix = match chosen {
        "low" => "-low",
        "medium" => "-medium",
        "max" => "-xhigh",
        _ => "-high",
    };
    format!("{selected_id}{suffix}")
}

pub fn parse_claude_models_response(stdout: &str) -> Vec<HarnessModelOption> {
    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if !line.starts_with('{') || !line.contains("\"control_response\"") {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(models) = val
            .pointer("/response/response/models")
            .and_then(Value::as_array)
        else {
            continue;
        };
        let default_resolved = models
            .iter()
            .find(|m| m.get("value").and_then(Value::as_str) == Some("default"))
            .and_then(|m| m.get("resolvedModel").and_then(Value::as_str))
            .map(String::from);

        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for m in models {
            if m.get("disabled").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let raw_val = m.get("value").and_then(Value::as_str).unwrap_or("").trim();
            if raw_val.is_empty() || raw_val == "default" {
                continue;
            }
            let resolved = m
                .get("resolvedModel")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let id = resolved.unwrap_or(raw_val).to_string();
            if !seen.insert(id.clone()) {
                continue;
            }
            let label = m
                .get("displayName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&id)
                .to_string();
            let description = m
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_string();
            let effort_levels = m
                .get("supportedEffortLevels")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default();
            let is_default = default_resolved.as_deref() == Some(id.as_str());
            out.push(HarnessModelOption {
                id,
                label,
                description,
                effort_levels,
                is_default,
            });
        }
        if !out.is_empty() {
            return out;
        }
    }
    Vec::new()
}

pub fn parse_codex_models_response(stdout: &str) -> Vec<HarnessModelOption> {
    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if !line.starts_with('{') || !line.contains("\"data\"") {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(rows) = val.pointer("/result/data").and_then(Value::as_array) else {
            continue;
        };
        let mut out = Vec::new();
        for r in rows {
            if r.get("hidden").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let id = r
                .get("model")
                .or_else(|| r.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if id.is_empty() {
                continue;
            }
            let label = r
                .get("displayName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&id)
                .to_string();
            let description = r
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_string();
            let effort_levels = r
                .get("supportedReasoningEfforts")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|e| e.get("reasoningEffort").and_then(Value::as_str))
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default();
            let is_default = r.get("isDefault").and_then(Value::as_bool) == Some(true);
            out.push(HarnessModelOption {
                id,
                label,
                description,
                effort_levels,
                is_default,
            });
        }
        if !out.is_empty() {
            return out;
        }
    }
    Vec::new()
}

pub fn parse_omp_acp_models_response(stdout: &str) -> Vec<HarnessModelOption> {
    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if !line.starts_with('{') || !line.contains("\"configOptions\"") {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(opts) = val
            .pointer("/result/configOptions")
            .and_then(Value::as_array)
        else {
            continue;
        };
        for opt in opts {
            if opt.get("id").and_then(Value::as_str) != Some("model") {
                continue;
            }
            let current = opt.get("currentValue").and_then(Value::as_str);
            let Some(models) = opt.get("options").and_then(Value::as_array) else {
                continue;
            };
            let mut out = Vec::new();
            for m in models.iter().take(80) {
                let id = m
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if id.is_empty() {
                    continue;
                }
                let label = m
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(&id)
                    .to_string();
                let description = m
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or(&id)
                    .to_string();
                out.push(HarnessModelOption {
                    is_default: current == Some(id.as_str()),
                    id,
                    label,
                    description,
                    effort_levels: Vec::new(),
                });
            }
            if !out.is_empty() {
                return out;
            }
        }
    }
    Vec::new()
}

/// Spawn a short-lived stdio JSON-RPC / stream-json probe, write staged stdin messages,
/// stop as soon as a line satisfies `is_done`, and kill the child immediately.
fn run_interactive_probe<F>(
    bin: &Path,
    args: &[&str],
    writes: &[(u64, &str)],
    is_done: F,
    timeout: Duration,
) -> Option<String>
where
    F: Fn(&str) -> bool + Send + 'static,
{
    use std::io::{BufRead, Write};

    let mut child = StdCommand::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;

    let staged: Vec<(u64, String)> = writes
        .iter()
        .map(|(ms, s)| (*ms, (*s).to_string()))
        .collect();
    std::thread::spawn(move || {
        for (delay_ms, payload) in staged {
            if delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(delay_ms));
            }
            if stdin.write_all(payload.as_bytes()).is_err() {
                break;
            }
            let _ = stdin.flush();
        }
        // Keep stdin open briefly so the CLI doesn't exit before flushing its response
        std::thread::sleep(Duration::from_secs(5));
    });

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut collected = String::new();
        let reader = std::io::BufReader::new(stdout);
        for line_res in reader.lines() {
            let Ok(line) = line_res else { break };
            collected.push_str(&line);
            collected.push('\n');
            if is_done(&line) {
                let _ = tx.send(collected);
                return;
            }
        }
        let _ = tx.send(collected);
    });

    let result = rx.recv_timeout(timeout).ok();
    let _ = child.kill();
    let _ = child.wait();
    result
}

fn run_command_with_timeout(bin: &Path, args: &[&str], timeout: Duration) -> Option<String> {
    let mut child = StdCommand::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let start = Instant::now();
    loop {
        if let Ok(Some(_)) = child.try_wait() {
            let out = child.wait_with_output().ok()?;
            return Some(String::from_utf8_lossy(&out.stdout).to_string());
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[derive(Debug, Clone)]
pub struct AgentChatTurnRequest {
    pub harness_id: String,
    pub binary_path: PathBuf,
    pub prompt: String,
    pub resume_session_id: Option<String>,
    pub model: Option<String>,
    pub effort: AgentEffortLevel,
    pub permission_mode: AgentPermissionMode,
    pub attachments: Vec<PathBuf>,
    pub cwd: Option<PathBuf>,
    pub extra_env: Vec<(String, String)>,
    pub system_context: Option<String>,
    /// Per-turn live workspace & redacted terminal screen snapshot sent on every turn.
    pub live_context: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentChatCommandSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentChatEvent {
    SessionId(String),
    Model(String),
    TextDelta(String),
    ReplaceText(String),
    ThinkingDelta(String),
    ToolStart {
        id: String,
        name: String,
        summary: String,
    },
    ToolEnd {
        id: String,
        name: String,
        output_preview: String,
        is_error: bool,
    },
    Usage {
        input_tokens: u64,
        output_tokens: u64,
        context_window: u64,
    },
    CommandsUpdate(Vec<crate::agent::commands::SlashCommand>),
    /// The harness is blocked until the user picks one of `prompt.choices`
    /// (answer through [`RunningChatTurn`]'s permission sender).
    PermissionRequest(PermissionPrompt),
    /// A pending permission request was answered elsewhere or withdrawn by the harness.
    PermissionResolved {
        request_id: String,
    },
    Error(String),
    Done {
        exit_code: i32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PermissionCategory {
    Command,
    Edit,
    Network,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PermissionChoiceKind {
    AllowOnce,
    AllowAlways,
    RejectOnce,
    RejectAlways,
}

impl PermissionChoiceKind {
    pub fn is_allow(self) -> bool {
        matches!(self, Self::AllowOnce | Self::AllowAlways)
    }

    fn from_acp(kind: &str) -> Self {
        match kind {
            "allow_always" => Self::AllowAlways,
            "reject_once" => Self::RejectOnce,
            "reject_always" => Self::RejectAlways,
            _ => Self::AllowOnce,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionChoice {
    pub id: String,
    pub label: String,
    pub kind: PermissionChoiceKind,
}

/// A harness-agnostic approval prompt shown in the chat UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionPrompt {
    pub request_id: String,
    pub category: PermissionCategory,
    pub title: String,
    pub detail: String,
    pub reason: Option<String>,
    pub choices: Vec<PermissionChoice>,
}

/// The user's answer to a [`PermissionPrompt`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionDecision {
    pub request_id: String,
    pub choice_id: String,
}

/// A JSON-RPC request held open until the user decides; every choice's `result`
/// payload is precomputed so the transport only has to look it up.
#[derive(Debug, Clone)]
pub struct PendingPermission {
    jsonrpc_id: Value,
    results: HashMap<String, Value>,
    fallback: Value,
}

impl PendingPermission {
    /// Full JSON-RPC response for `choice_id` (unknown ids fall back to the deny/cancel result).
    pub fn reply_for(&self, choice_id: &str) -> Value {
        let result = self.results.get(choice_id).unwrap_or(&self.fallback);
        serde_json::json!({ "jsonrpc": "2.0", "id": self.jsonrpc_id, "result": result })
    }
}

/// How a transport should handle a permission request from the harness.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)] // built once per approval request; boxing buys nothing
pub enum PermissionRoute {
    /// Answer immediately (auto-approved by the current permission mode, or unsupported).
    Reply(Value),
    /// Show `prompt` and keep the request pending until a [`PermissionDecision`] arrives.
    Ask(PermissionPrompt, PendingPermission),
}

/// A Claude Code `control_request` (`can_use_tool`) held open until the user decides.
#[derive(Debug, Clone)]
pub struct ClaudePendingPermission {
    pub control_request_id: String,
    pub tool_name: String,
    replies: HashMap<String, Value>,
    fallback: Value,
}

impl ClaudePendingPermission {
    /// Full Claude `control_response` JSON for `choice_id` (unknown ids fall back to deny).
    pub fn reply_for(&self, choice_id: &str) -> Value {
        self.replies
            .get(choice_id)
            .cloned()
            .unwrap_or_else(|| self.fallback.clone())
    }
}

/// How the Claude Code bidirectional `stream-json` transport handles an incoming `control_request`.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum ClaudePermissionRoute {
    /// Answer immediately without showing an approval card.
    Reply(Value),
    /// Show `prompt` in the chat UI and wait for a [`PermissionDecision`].
    Ask(PermissionPrompt, ClaudePendingPermission),
}

fn claude_control_success(request_id: &str, response: Value) -> Value {
    serde_json::json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": request_id,
            "response": response,
        }
    })
}

fn claude_control_error(request_id: &str, error: &str) -> Value {
    serde_json::json!({
        "type": "control_response",
        "response": {
            "subtype": "error",
            "request_id": request_id,
            "error": error,
        }
    })
}

/// Map a Claude Code `control_request` JSON frame to either an immediate `control_response`
/// or an interactive [`PermissionPrompt`] shown in Termivex's chat UI.
pub fn claude_permission_route(
    msg: &Value,
    permission_mode: AgentPermissionMode,
    session_allowed_tools: &HashSet<String>,
) -> ClaudePermissionRoute {
    use PermissionChoiceKind::*;

    let req_id = msg.get("request_id").and_then(Value::as_str).unwrap_or("");
    let req = msg.get("request").unwrap_or(&Value::Null);
    let subtype = req.get("subtype").and_then(Value::as_str).unwrap_or("");

    if subtype != "can_use_tool" {
        return ClaudePermissionRoute::Reply(claude_control_error(
            req_id,
            "Unsupported control_request subtype in Termivex chat",
        ));
    }

    let tool_name = req
        .get("tool_name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("tool");
    let tool_input = req
        .get("input")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    let allow_once = claude_control_success(
        req_id,
        serde_json::json!({
            "behavior": "allow",
            "updatedInput": tool_input,
        }),
    );

    if permission_mode == AgentPermissionMode::FullAccess
        || session_allowed_tools.contains(tool_name)
    {
        return ClaudePermissionRoute::Reply(allow_once);
    }

    let raw_suggestions = req
        .get("permission_suggestions")
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty());
    let server_policy_ask_only = req
        .get("server_policy_ask_only")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let session_suggestions: Vec<Value> = match raw_suggestions {
        Some(list) => list
            .iter()
            .map(|entry| {
                let mut cloned = entry.clone();
                if let Some(obj) = cloned.as_object_mut() {
                    obj.insert("destination".into(), Value::String("session".into()));
                }
                cloned
            })
            .collect(),
        None => vec![serde_json::json!({
            "type": "addRules",
            "rules": [{ "toolName": tool_name }],
            "behavior": "allow",
            "destination": "session",
        })],
    };

    let allow_session = claude_control_success(
        req_id,
        serde_json::json!({
            "behavior": "allow",
            "updatedInput": tool_input,
            "updatedPermissions": session_suggestions,
        }),
    );
    let deny = claude_control_success(
        req_id,
        serde_json::json!({
            "behavior": "deny",
            "message": "User denied permission for this tool.",
        }),
    );

    let display_name = req
        .get("display_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mcp_server = req
        .pointer("/mcp_server/name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let compact_input = || -> String {
        if tool_input.as_object().is_some_and(|m| m.is_empty()) || tool_input.is_null() {
            String::new()
        } else {
            serde_json::to_string(&tool_input).unwrap_or_default()
        }
    };

    let (category, title, detail, fallback_reason) = match tool_name {
        "Bash" | "PowerShell" => {
            let cmd = tool_input
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let desc = tool_input
                .get("description")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            (
                PermissionCategory::Command,
                "Run shell command".to_string(),
                cmd,
                desc,
            )
        }
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            let path = tool_input
                .get("file_path")
                .or_else(|| tool_input.get("notebook_path"))
                .and_then(Value::as_str)
                .map(String::from)
                .unwrap_or_else(compact_input);
            let title = if tool_name == "Write" {
                "Write file"
            } else {
                "Edit file"
            };
            (PermissionCategory::Edit, title.to_string(), path, None)
        }
        "WebFetch" | "WebSearch" => {
            let target = tool_input
                .get("url")
                .or_else(|| tool_input.get("query"))
                .and_then(Value::as_str)
                .map(String::from)
                .unwrap_or_else(compact_input);
            let title = if tool_name == "WebFetch" {
                "Fetch web page"
            } else {
                "Search the web"
            };
            (PermissionCategory::Network, title.to_string(), target, None)
        }
        _ => {
            let title = match (mcp_server, display_name) {
                (Some(srv), Some(disp)) => format!("Allow {srv}: {disp}"),
                (None, Some(disp)) => format!("Allow {disp}"),
                (Some(srv), None) => format!("Allow {srv}: {tool_name}"),
                (None, None) => format!("Allow {tool_name}"),
            };
            let input_str = compact_input();
            let detail = if input_str.is_empty() {
                tool_name.to_string()
            } else {
                format!("{tool_name}\n{input_str}")
            };
            (PermissionCategory::Other, title, detail, None)
        }
    };

    let reason = req
        .get("decision_reason")
        .or_else(|| req.get("description"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or(fallback_reason);

    let mut choices = vec![
        PermissionChoice {
            id: "allow_once".into(),
            label: "Allow once".into(),
            kind: AllowOnce,
        },
        PermissionChoice {
            id: "allow_session".into(),
            label: "Allow for session".into(),
            kind: AllowAlways,
        },
    ];
    let mut replies = HashMap::new();
    replies.insert("allow_once".into(), allow_once);
    replies.insert("allow_session".into(), allow_session);

    if !server_policy_ask_only && let Some(sugs) = raw_suggestions {
        let allow_always = claude_control_success(
            req_id,
            serde_json::json!({
                "behavior": "allow",
                "updatedInput": tool_input,
                "updatedPermissions": sugs,
            }),
        );
        choices.push(PermissionChoice {
            id: "allow_always".into(),
            label: "Always allow".into(),
            kind: AllowAlways,
        });
        replies.insert("allow_always".into(), allow_always);
    }

    choices.push(PermissionChoice {
        id: "deny".into(),
        label: "Deny".into(),
        kind: RejectOnce,
    });
    replies.insert("deny".into(), deny.clone());

    ClaudePermissionRoute::Ask(
        PermissionPrompt {
            request_id: format!("claude:{req_id}"),
            category,
            title,
            detail: truncate_chars(&detail, 2000),
            reason,
            choices,
        },
        ClaudePendingPermission {
            control_request_id: req_id.to_string(),
            tool_name: tool_name.to_string(),
            replies,
            fallback: deny,
        },
    )
}

fn jsonrpc_id_key(prefix: &str, id: &Value) -> String {
    match id {
        Value::String(s) => format!("{prefix}:{s}"),
        other => format!("{prefix}:{other}"),
    }
}

/// Handle to a running chat turn allowing immediate cancellation.
pub struct RunningChatTurn {
    pub events: mpsc::UnboundedReceiver<AgentChatEvent>,
    cancel_tx: Option<oneshot::Sender<()>>,
    permission_tx: mpsc::UnboundedSender<PermissionDecision>,
}

impl RunningChatTurn {
    pub fn cancel(&mut self) {
        if let Some(tx) = self.cancel_tx.take() {
            let _ = tx.send(());
        }
    }

    pub fn into_parts(
        self,
    ) -> (
        mpsc::UnboundedReceiver<AgentChatEvent>,
        Option<oneshot::Sender<()>>,
        mpsc::UnboundedSender<PermissionDecision>,
    ) {
        (self.events, self.cancel_tx, self.permission_tx)
    }
}

/// Route an ACP `session/request_permission` request.
///
/// Full Access auto-allows; Accept Edits auto-allows edit and read-only tool kinds;
/// everything else (and all of Ask mode) becomes a [`PermissionPrompt`].
pub fn acp_permission_route(val: &Value, mode: AgentPermissionMode) -> PermissionRoute {
    let id = val.get("id").cloned().unwrap_or(Value::Null);
    let options: Vec<PermissionChoice> = val
        .pointer("/params/options")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|o| {
                    let oid = o.get("optionId").and_then(Value::as_str)?;
                    Some(PermissionChoice {
                        id: oid.to_string(),
                        label: o
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or(oid)
                            .to_string(),
                        kind: PermissionChoiceKind::from_acp(
                            o.get("kind").and_then(Value::as_str).unwrap_or(""),
                        ),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let selected =
        |oid: &str| serde_json::json!({ "outcome": { "outcome": "selected", "optionId": oid } });
    let cancelled = serde_json::json!({ "outcome": { "outcome": "cancelled" } });
    let respond =
        |result: Value| serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": result });

    let tool = val
        .pointer("/params/toolCall")
        .cloned()
        .unwrap_or(Value::Null);
    let tool_kind = tool.get("kind").and_then(Value::as_str).unwrap_or("other");
    let category = match tool_kind {
        "execute" => PermissionCategory::Command,
        "edit" | "delete" | "move" => PermissionCategory::Edit,
        "fetch" => PermissionCategory::Network,
        _ => PermissionCategory::Other,
    };
    let auto = match mode {
        AgentPermissionMode::FullAccess => true,
        AgentPermissionMode::AcceptEdits => matches!(
            tool_kind,
            "edit" | "delete" | "move" | "read" | "search" | "think"
        ),
        AgentPermissionMode::Ask => false,
    };
    let allow_once = options
        .iter()
        .find(|o| o.kind == PermissionChoiceKind::AllowOnce)
        .or_else(|| options.iter().find(|o| o.kind.is_allow()));
    if options.is_empty() {
        return PermissionRoute::Reply(respond(cancelled));
    }
    if auto && let Some(opt) = allow_once {
        return PermissionRoute::Reply(respond(selected(&opt.id)));
    }

    let title = tool
        .get("title")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| match category {
            PermissionCategory::Command => "Run a command".into(),
            PermissionCategory::Edit => "Edit files".into(),
            PermissionCategory::Network => "Fetch from the network".into(),
            PermissionCategory::Other => "Use a tool".into(),
        });
    let locations: Vec<&str> = tool
        .get("locations")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|l| l.get("path").and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default();
    let raw = tool.get("rawInput");
    let raw_command = raw.and_then(|r| r.get("command")).map(|c| match c {
        Value::Array(parts) => parts
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" "),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    });
    let detail = if let Some(cmd) = raw_command.filter(|c| !c.is_empty()) {
        cmd
    } else if !locations.is_empty() {
        locations.join("\n")
    } else {
        summarize_tool_input(raw)
    };

    let results: HashMap<String, Value> = options
        .iter()
        .map(|o| (o.id.clone(), selected(&o.id)))
        .collect();
    PermissionRoute::Ask(
        PermissionPrompt {
            request_id: jsonrpc_id_key("acp", &id),
            category,
            title,
            detail: truncate_chars(&detail, 2000),
            reason: None,
            choices: options,
        },
        PendingPermission {
            jsonrpc_id: id,
            results,
            fallback: cancelled,
        },
    )
}

fn codex_choice(id: &str, label: &str, kind: PermissionChoiceKind) -> PermissionChoice {
    PermissionChoice {
        id: id.into(),
        label: label.into(),
        kind,
    }
}

/// Route a `codex app-server` server→client request.
///
/// Approval requests follow the permission mode (Accept Edits auto-accepts file changes);
/// message-only MCP elicitations become Accept/Decline prompts; requests Termivex cannot
/// render (user-input forms, auth refresh) get an immediate decline or JSON-RPC error,
/// so a turn never hangs.
pub fn codex_permission_route(
    val: &Value,
    mode: AgentPermissionMode,
    state: &CodexAppServerState,
) -> PermissionRoute {
    use PermissionChoiceKind::{AllowAlways, AllowOnce, RejectOnce};

    let id = val.get("id").cloned().unwrap_or(Value::Null);
    let method = val.get("method").and_then(Value::as_str).unwrap_or("");
    let params = val.get("params").cloned().unwrap_or(Value::Null);
    let reason = params
        .get("reason")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string);
    let respond =
        |result: Value| serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": result });
    let full = mode == AgentPermissionMode::FullAccess;

    // (category, title, detail, [(choice, result)], fallback result)
    type Spec = (
        PermissionCategory,
        String,
        String,
        Vec<(PermissionChoice, Value)>,
        Value,
    );
    let decision = |d: &str| serde_json::json!({ "decision": d });
    let spec: Option<Spec> = match method {
        "item/commandExecution/requestApproval" => {
            let cmd = params
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let cwd = params.get("cwd").and_then(Value::as_str).unwrap_or("");
            let network = params
                .get("networkApprovalContext")
                .is_some_and(|v| !v.is_null());
            let detail = if cwd.is_empty() {
                cmd
            } else {
                format!("{cmd}\n\nin {cwd}")
            };
            let human_only = params.get("kind").and_then(Value::as_str) == Some("humanCommand");
            let mut choices = vec![(
                codex_choice("accept", "Allow once", AllowOnce),
                decision("accept"),
            )];
            if !human_only {
                choices.push((
                    codex_choice("acceptForSession", "Allow for this session", AllowAlways),
                    decision("acceptForSession"),
                ));
            }
            choices.push((
                codex_choice("decline", "Deny", RejectOnce),
                decision("decline"),
            ));
            Some((
                if network {
                    PermissionCategory::Network
                } else {
                    PermissionCategory::Command
                },
                if network {
                    "Allow network access".into()
                } else {
                    "Run a command".into()
                },
                detail,
                choices,
                decision("cancel"),
            ))
        }
        "item/fileChange/requestApproval" => {
            let item = params.get("itemId").and_then(Value::as_str).unwrap_or("");
            let mut detail = state
                .file_change_paths
                .get(item)
                .cloned()
                .unwrap_or_else(|| "Apply file changes".into());
            if let Some(root) = params.get("grantRoot").and_then(Value::as_str) {
                detail.push_str(&format!("\n\nWrite access under {root}"));
            }
            if mode == AgentPermissionMode::AcceptEdits {
                return PermissionRoute::Reply(respond(decision("accept")));
            }
            Some((
                PermissionCategory::Edit,
                "Edit files".into(),
                detail,
                vec![
                    (
                        codex_choice("accept", "Allow once", AllowOnce),
                        decision("accept"),
                    ),
                    (
                        codex_choice("acceptForSession", "Allow for this session", AllowAlways),
                        decision("acceptForSession"),
                    ),
                    (
                        codex_choice("decline", "Deny", RejectOnce),
                        decision("decline"),
                    ),
                ],
                decision("cancel"),
            ))
        }
        "item/permissions/requestApproval" => {
            let requested = params.get("permissions").cloned().unwrap_or(Value::Null);
            let grant =
                |scope: &str| serde_json::json!({ "permissions": requested, "scope": scope });
            let deny = serde_json::json!({ "permissions": {} });
            Some((
                PermissionCategory::Other,
                "Grant extra sandbox permissions".into(),
                truncate_chars(&requested.to_string(), 600),
                vec![
                    (
                        codex_choice("turn", "Allow for this turn", AllowOnce),
                        grant("turn"),
                    ),
                    (
                        codex_choice("session", "Allow for this session", AllowAlways),
                        grant("session"),
                    ),
                    (codex_choice("deny", "Deny", RejectOnce), deny.clone()),
                ],
                deny,
            ))
        }
        "execCommandApproval" | "applyPatchApproval" => {
            let is_exec = method == "execCommandApproval";
            if !is_exec && mode == AgentPermissionMode::AcceptEdits {
                return PermissionRoute::Reply(respond(decision("approved")));
            }
            let detail = if is_exec {
                params
                    .get("command")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default()
            } else {
                params
                    .get("fileChanges")
                    .and_then(Value::as_object)
                    .map(|m| m.keys().cloned().collect::<Vec<_>>().join("\n"))
                    .unwrap_or_default()
            };
            Some((
                if is_exec {
                    PermissionCategory::Command
                } else {
                    PermissionCategory::Edit
                },
                if is_exec {
                    "Run a command"
                } else {
                    "Edit files"
                }
                .into(),
                detail,
                vec![
                    (
                        codex_choice("approved", "Allow once", AllowOnce),
                        decision("approved"),
                    ),
                    (
                        codex_choice(
                            "approved_for_session",
                            "Allow for this session",
                            AllowAlways,
                        ),
                        decision("approved_for_session"),
                    ),
                    (
                        codex_choice("denied", "Deny", RejectOnce),
                        decision("denied"),
                    ),
                ],
                decision("abort"),
            ))
        }
        "mcpServer/elicitation/request" => {
            let has_form = params
                .pointer("/requestedSchema/properties")
                .and_then(Value::as_object)
                .is_some_and(|p| !p.is_empty());
            let accept = serde_json::json!({ "action": "accept", "content": {} });
            let decline = serde_json::json!({ "action": "decline" });
            if has_form {
                return PermissionRoute::Reply(respond(decline));
            }
            let server = params
                .get("serverName")
                .and_then(Value::as_str)
                .unwrap_or("MCP server");
            let message = params
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            Some((
                PermissionCategory::Other,
                format!("{server} is asking for confirmation"),
                message,
                vec![
                    (codex_choice("accept", "Accept", AllowOnce), accept),
                    (
                        codex_choice("decline", "Decline", RejectOnce),
                        decline.clone(),
                    ),
                ],
                decline,
            ))
        }
        _ => None,
    };

    let Some((category, title, detail, choices, fallback)) = spec else {
        return PermissionRoute::Reply(serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": "Not supported by Termivex chat" }
        }));
    };
    if full && let Some((_, allow)) = choices.iter().find(|(c, _)| c.kind == AllowOnce) {
        return PermissionRoute::Reply(respond(allow.clone()));
    }
    let results = choices
        .iter()
        .map(|(c, r)| (c.id.clone(), r.clone()))
        .collect();
    PermissionRoute::Ask(
        PermissionPrompt {
            request_id: jsonrpc_id_key("codex", &id),
            category,
            title,
            detail: truncate_chars(&detail, 2000),
            reason,
            choices: choices.into_iter().map(|(c, _)| c).collect(),
        },
        PendingPermission {
            jsonrpc_id: id,
            results,
            fallback,
        },
    )
}

fn is_image_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif")
    )
}

fn prepend_live_context(live_context: Option<&str>, prompt: String) -> String {
    match live_context.map(str::trim).filter(|s| !s.is_empty()) {
        Some(ctx) => {
            format!("<termivex_live_context>\n{ctx}\n</termivex_live_context>\n\n{prompt}")
        }
        None => prompt,
    }
}

/// Build the exact CLI invocation for a single native-chat turn on any supported harness.
pub fn build_turn_command(req: &AgentChatTurnRequest) -> AgentChatCommandSpec {
    // Append attached file paths cleanly into the user prompt for harnesses without dedicated -f flags
    let mut prompt_with_files = req.prompt.clone();
    if !req.attachments.is_empty() && req.harness_id != "opencode" {
        let mut refs = String::from("\n\nAttached files (inspect directly if relevant):\n");
        for p in &req.attachments {
            refs.push_str(&format!("- {}\n", p.display()));
        }
        prompt_with_files.push_str(&refs);
    }
    let prompt_with_live = prepend_live_context(req.live_context.as_deref(), prompt_with_files);

    let effective_prompt = match (&req.system_context, &req.resume_session_id) {
        (Some(ctx), None) if !ctx.trim().is_empty() && req.harness_id != "claude-code" => {
            format!(
                "[Termivex Context]\n{}\n\n[User Request]\n{}",
                ctx.trim(),
                prompt_with_live
            )
        }
        _ => prompt_with_live.clone(),
    };

    let model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty());
    let mut args: Vec<String> = Vec::new();

    match req.harness_id.as_str() {
        "claude-code" => {
            args.push("-p".into());
            args.push("--output-format".into());
            args.push("stream-json".into());
            args.push("--verbose".into());
            args.push("--include-partial-messages".into());
            if let Some(m) = model {
                args.push("--model".into());
                args.push(m.into());
            }
            args.push("--effort".into());
            args.push(req.effort.as_str().into());

            // Permission mode: always allow Termivex's own `tvx` broker commands (Termivex enforces
            // its own per-host policy, Risk Guard, and native Approval Dialog on every SSH action).
            match req.permission_mode {
                AgentPermissionMode::Ask => {
                    args.push("--allowedTools".into());
                    args.push("Bash(tvx:*)".into());
                }
                AgentPermissionMode::AcceptEdits => {
                    args.push("--permission-mode".into());
                    args.push("acceptEdits".into());
                    args.push("--allowedTools".into());
                    args.push("Bash(tvx:*)".into());
                }
                AgentPermissionMode::FullAccess => {
                    args.push("--dangerously-skip-permissions".into());
                }
            }

            if let Some(sid) = req.resume_session_id.as_deref().filter(|s| !s.is_empty()) {
                args.push("--resume".into());
                args.push(sid.into());
            } else if let Some(ctx) = req
                .system_context
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                args.push("--append-system-prompt".into());
                args.push(ctx.into());
            }
            // Terminate option parsing so variadic flags (`--allowedTools`, `--mcp-config`)
            // never consume the user prompt as a flag value (and prompts starting with `-` work).
            args.push("--".into());
            args.push(prompt_with_live);
        }
        "codex" => {
            args.push("exec".into());
            let is_resume = req
                .resume_session_id
                .as_deref()
                .is_some_and(|s| !s.is_empty());
            if let Some(sid) = req.resume_session_id.as_deref().filter(|s| !s.is_empty()) {
                args.push("resume".into());
                args.push(sid.into());
            }
            args.push("--json".into());
            args.push("--skip-git-repo-check".into());
            if let Some(m) = model {
                args.push("-m".into());
                args.push(m.into());
            }
            let codex_effort = match req.effort {
                AgentEffortLevel::Low => "low",
                AgentEffortLevel::Medium => "medium",
                AgentEffortLevel::High => "high",
                AgentEffortLevel::Max => "xhigh",
            };
            args.push("-c".into());
            args.push(format!("model_reasoning_effort=\"{codex_effort}\""));
            match req.permission_mode {
                AgentPermissionMode::Ask => {
                    args.push("-s".into());
                    args.push("workspace-write".into());
                }
                AgentPermissionMode::AcceptEdits => {
                    args.push("-s".into());
                    args.push("workspace-write".into());
                }
                AgentPermissionMode::FullAccess => {
                    args.push("--dangerously-bypass-approvals-and-sandbox".into());
                }
            }
            if !is_resume {
                for p in &req.attachments {
                    if is_image_path(p) {
                        args.push("-i".into());
                        args.push(p.display().to_string());
                    }
                }
            }
            args.push(effective_prompt);
        }
        "opencode" => {
            args.push("run".into());
            args.push("--format".into());
            args.push("json".into());
            if let Some(m) = model {
                args.push("-m".into());
                args.push(m.into());
            }
            if matches!(
                req.permission_mode,
                AgentPermissionMode::AcceptEdits | AgentPermissionMode::FullAccess
            ) {
                args.push("--auto".into());
            }
            for p in &req.attachments {
                args.push("-f".into());
                args.push(p.display().to_string());
            }
            if let Some(sid) = req.resume_session_id.as_deref().filter(|s| !s.is_empty()) {
                args.push("--session".into());
                args.push(sid.into());
            }
            args.push(effective_prompt);
        }
        "pi" | "omp" => {
            args.push("--mode".into());
            args.push("json".into());
            if let Some(m) = model {
                args.push("--model".into());
                if req.harness_id == "pi" && !m.contains(':') {
                    args.push(format!("{m}:{}", req.effort.as_str()));
                } else {
                    args.push(m.into());
                }
            }
            args.push("-p".into());
            args.push(effective_prompt);
        }
        "antigravity-cli" => {
            args.push("-p".into());
            args.push("--output-format".into());
            args.push("stream-json".into());
            if let Some(m) = model {
                args.push("--model".into());
                args.push(m.into());
            }
            args.push("--effort".into());
            args.push(req.effort.as_str().into());
            match req.permission_mode {
                AgentPermissionMode::Ask => {}
                AgentPermissionMode::AcceptEdits => {
                    args.push("--mode".into());
                    args.push("accept-edits".into());
                }
                AgentPermissionMode::FullAccess => {
                    args.push("--dangerously-skip-permissions".into());
                }
            }
            if let Some(sid) = req.resume_session_id.as_deref().filter(|s| !s.is_empty()) {
                args.push("--conversation".into());
                args.push(sid.into());
            }
            args.push(effective_prompt);
        }
        _ => {
            args.push(effective_prompt);
        }
    }

    AgentChatCommandSpec {
        program: req.binary_path.clone(),
        args,
    }
}

/// Resolve the sibling `tvx` CLI binary next to the running `termivex` executable, if present.
fn find_sibling_tvx_binary() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let name = if cfg!(windows) { "tvx.exe" } else { "tvx" };
    let cand = dir.join(name);
    if cand.is_file() { Some(cand) } else { None }
}

/// Inject session-scoped `--mcp-config` and `mcp__termivex__*` tool permission into a
/// Claude Code command while keeping a single comma-separated `--allowedTools` value and
/// preserving the `-- <prompt>` delimiter so variadic flags never swallow the prompt.
fn inject_claude_session_mcp_args(
    args: &mut Vec<String>,
    cfg_path: &Path,
    permission_mode: AgentPermissionMode,
) {
    let prompt_arg = args.pop();
    if args.last().is_some_and(|a| a == "--") {
        args.pop();
    }

    args.push("--mcp-config".into());
    args.push(cfg_path.to_string_lossy().to_string());

    if permission_mode != AgentPermissionMode::FullAccess {
        if let Some(idx) = args.iter().position(|a| a == "--allowedTools")
            && let Some(existing) = args.get_mut(idx + 1)
        {
            if !existing.split(',').any(|t| t.trim() == "mcp__termivex__*") {
                if !existing.is_empty() {
                    existing.push(',');
                }
                existing.push_str("mcp__termivex__*");
            }
        } else {
            args.push("--allowedTools".into());
            args.push("mcp__termivex__*".into());
        }
    }

    if let Some(p) = prompt_arg {
        args.push("--".into());
        args.push(p);
    }
}

/// Spawn a streaming headless chat turn on the Tokio runtime using Termivex's hybrid transport:
/// - `claude-code`: `claude -p --output-format stream-json` + per-session `--mcp-config` (`tvx mcp`)
/// - `pi`: `pi --mode rpc` (structured JSON-RPC with `abort` cancellation)
/// - `omp` / `opencode` / `antigravity-cli`: generic ACP JSON-RPC stdio (`initialize` -> `session/new` -> `session/prompt` + `session/cancel` + Termivex MCP injection)
/// - `codex`: `codex app-server` JSON-RPC (`thread/start|resume` → `turn/start`, `turn/interrupt`)
/// - custom CLIs: structured NDJSON CLI stream
pub fn spawn_chat_turn(req: AgentChatTurnRequest) -> RunningChatTurn {
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
    let (permission_tx, permission_rx) = mpsc::unbounded_channel::<PermissionDecision>();

    tokio::spawn(async move {
        // 1. Generic ACP chat transport (`omp`, `opencode`, `antigravity-cli`)
        if matches!(
            req.harness_id.as_str(),
            "omp" | "opencode" | "antigravity-cli"
        ) {
            run_acp_chat_turn(req, ev_tx, cancel_rx, permission_rx).await;
            return;
        }

        // 2. Pi RPC chat transport (`pi --mode rpc`)
        if req.harness_id == "pi" {
            run_pi_rpc_chat_turn(req, ev_tx, cancel_rx).await;
            return;
        }

        // 3. Codex JSON-RPC chat transport (`codex app-server`)
        if req.harness_id == "codex" {
            run_codex_app_server_chat_turn(req, ev_tx, cancel_rx, permission_rx).await;
            return;
        }

        // 4. Claude Code bidirectional SDK `stream-json` transport (live `can_use_tool` approvals)
        if req.harness_id == "claude-code" {
            run_claude_stream_json_chat_turn(req, ev_tx, cancel_rx, permission_rx).await;
            return;
        }

        // 5. Custom / generic NDJSON CLI harnesses
        let spec = build_turn_command(&req);

        let mut cmd = tokio::process::Command::new(&spec.program);
        cmd.args(&spec.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        configure_structured_child_env(&mut cmd, &req);

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = ev_tx.send(AgentChatEvent::Error(format!(
                    "Failed to launch `{}`: {e}",
                    spec.program.display()
                )));
                let _ = ev_tx.send(AgentChatEvent::Done { exit_code: -1 });
                return;
            }
        };

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let ev_tx_err = ev_tx.clone();
        let stderr_task = tokio::spawn(async move {
            let mut collected = String::new();
            if let Some(err_stream) = stderr {
                let mut reader = BufReader::new(err_stream).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        if !collected.is_empty() {
                            collected.push('\n');
                        }
                        if collected.len() < 4000 {
                            collected.push_str(trimmed);
                        }
                    }
                }
            }
            (collected, ev_tx_err)
        });

        let harness_id = req.harness_id.clone();
        let ev_tx_out = ev_tx.clone();
        let stdout_task = tokio::spawn(async move {
            let mut parser_state = ParserState::default();
            if let Some(out_stream) = stdout {
                let mut reader = BufReader::new(out_stream).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    for ev in parse_harness_line(&harness_id, &line, &mut parser_state) {
                        if ev_tx_out.send(ev).is_err() {
                            return parser_state.emitted_any_text;
                        }
                    }
                }
            }
            parser_state.emitted_any_text
        });

        let cancelled = tokio::select! {
            _ = &mut cancel_rx => {
                let _ = child.start_kill();
                let _ = child.wait().await;
                true
            }
            status = child.wait() => {
                let code = status.ok().and_then(|s| s.code()).unwrap_or(-1);
                let emitted_text = stdout_task.await.unwrap_or(false);
                let (stderr_text, _) = stderr_task.await.unwrap_or_else(|_| (String::new(), ev_tx.clone()));
                if (code != 0 || !emitted_text) && !stderr_text.is_empty() {
                    let _ = ev_tx.send(AgentChatEvent::Error(stderr_text));
                }
                let _ = ev_tx.send(AgentChatEvent::Done { exit_code: code });
                false
            }
        };

        if cancelled {
            let _ = ev_tx.send(AgentChatEvent::Error("Cancelled by user.".into()));
            let _ = ev_tx.send(AgentChatEvent::Done { exit_code: 130 });
        }
    });

    RunningChatTurn {
        events: ev_rx,
        cancel_tx: Some(cancel_tx),
        permission_tx,
    }
}

/// Build the argv + stdin user prompt for Claude Code's bidirectional SDK `stream-json` mode.
/// Keeping the prompt on stdin avoids variadic-flag collisions (`--allowedTools`, `--mcp-config`),
/// avoids Windows command-line length limits, and enables interactive `can_use_tool` approvals.
fn build_claude_stream_json_invocation(
    req: &AgentChatTurnRequest,
    mcp_cfg_path: Option<&Path>,
) -> (Vec<String>, String) {
    let mut spec = build_turn_command(req);
    if let Some(cfg_path) = mcp_cfg_path {
        inject_claude_session_mcp_args(&mut spec.args, cfg_path, req.permission_mode);
    }
    let prompt = spec.args.pop().unwrap_or_default();
    if spec.args.last().is_some_and(|a| a == "--") {
        spec.args.pop();
    }
    spec.args.push("--input-format".into());
    spec.args.push("stream-json".into());
    spec.args.push("--permission-prompt-tool".into());
    spec.args.push("stdio".into());
    (spec.args, prompt)
}

/// Claude Code bidirectional SDK `stream-json` chat transport.
/// Routes `control_request` (`can_use_tool`) prompts to Termivex's inline chat approval cards
/// and returns the user's decision via `control_response` over stdio.
async fn run_claude_stream_json_chat_turn(
    req: AgentChatTurnRequest,
    ev_tx: mpsc::UnboundedSender<AgentChatEvent>,
    mut cancel_rx: oneshot::Receiver<()>,
    mut permission_rx: mpsc::UnboundedReceiver<PermissionDecision>,
) {
    use tokio::io::AsyncWriteExt;

    let mut temp_mcp_cfg: Option<PathBuf> = None;
    if let Some(tvx_bin) = find_sibling_tvx_binary()
        && let Some(cfg_path) =
            crate::agent::mcp_server::write_session_mcp_config_file(&tvx_bin, &req.extra_env)
    {
        temp_mcp_cfg = Some(cfg_path);
    }

    let (args, prompt_text) = build_claude_stream_json_invocation(&req, temp_mcp_cfg.as_deref());

    let mut cmd = tokio::process::Command::new(&req.binary_path);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    configure_structured_child_env(&mut cmd, &req);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            if let Some(p) = temp_mcp_cfg.take() {
                let _ = std::fs::remove_file(p);
            }
            let _ = ev_tx.send(AgentChatEvent::Error(format!(
                "Failed to launch `{}`: {e}",
                req.binary_path.display()
            )));
            let _ = ev_tx.send(AgentChatEvent::Done { exit_code: -1 });
            return;
        }
    };

    let Some(mut stdin) = child.stdin.take() else {
        if let Some(p) = temp_mcp_cfg.take() {
            let _ = std::fs::remove_file(p);
        }
        let _ = ev_tx.send(AgentChatEvent::Error(
            "Claude Code stdin unavailable".into(),
        ));
        let _ = ev_tx.send(AgentChatEvent::Done { exit_code: -1 });
        return;
    };
    let Some(stdout) = child.stdout.take() else {
        if let Some(p) = temp_mcp_cfg.take() {
            let _ = std::fs::remove_file(p);
        }
        let _ = ev_tx.send(AgentChatEvent::Error(
            "Claude Code stdout unavailable".into(),
        ));
        let _ = ev_tx.send(AgentChatEvent::Done { exit_code: -1 });
        return;
    };
    let stderr = child.stderr.take();

    let stderr_task = tokio::spawn(async move {
        let mut collected = String::new();
        if let Some(err_stream) = stderr {
            let mut reader = BufReader::new(err_stream).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    if !collected.is_empty() {
                        collected.push('\n');
                    }
                    if collected.len() < 4000 {
                        collected.push_str(trimmed);
                    }
                }
            }
        }
        collected
    });

    let serialize_line = |v: Value| -> String {
        let mut s = serde_json::to_string(&v).unwrap_or_default();
        s.push('\n');
        s
    };

    let init_req = serde_json::json!({
        "type": "control_request",
        "request_id": "tvx-init",
        "request": { "subtype": "initialize" }
    });
    if stdin
        .write_all(serialize_line(init_req).as_bytes())
        .await
        .is_err()
        || stdin.flush().await.is_err()
    {
        let _ = child.start_kill();
        let _ = child.wait().await;
        if let Some(p) = temp_mcp_cfg.take() {
            let _ = std::fs::remove_file(p);
        }
        let stderr_text = stderr_task.await.unwrap_or_default();
        let _ = ev_tx.send(AgentChatEvent::Error(if stderr_text.is_empty() {
            "Failed to initialize Claude Code stream-json session.".into()
        } else {
            stderr_text
        }));
        let _ = ev_tx.send(AgentChatEvent::Done { exit_code: -1 });
        return;
    }

    let user_msg = serde_json::json!({
        "type": "user",
        "message": {
            "role": "user",
            "content": prompt_text,
        }
    });
    let user_msg_line = serialize_line(user_msg);

    let mut lines = BufReader::new(stdout).lines();
    let mut parser_state = ParserState::default();
    let mut pending_permissions: HashMap<String, ClaudePendingPermission> = HashMap::new();
    let mut session_allowed_tools: HashSet<String> = HashSet::new();
    let mut user_sent = false;
    let mut cancelled = false;
    let mut got_result = false;
    let init_deadline = tokio::time::sleep(Duration::from_secs(5));
    tokio::pin!(init_deadline);

    loop {
        tokio::select! {
            _ = &mut init_deadline, if !user_sent => {
                user_sent = true;
                let _ = stdin.write_all(user_msg_line.as_bytes()).await;
                let _ = stdin.flush().await;
            }
            Some(decision) = permission_rx.recv() => {
                if let Some(pending) = pending_permissions.remove(&decision.request_id) {
                    if decision.choice_id == "allow_session" || decision.choice_id == "allow_always" {
                        session_allowed_tools.insert(pending.tool_name.clone());
                    }
                    let reply = pending.reply_for(&decision.choice_id);
                    let _ = stdin.write_all(serialize_line(reply).as_bytes()).await;
                    let _ = stdin.flush().await;
                }
            }
            _ = &mut cancel_rx => {
                cancelled = true;
                for (req_key, pending) in pending_permissions.drain() {
                    let _ = stdin
                        .write_all(serialize_line(pending.reply_for("deny")).as_bytes())
                        .await;
                    let _ = ev_tx.send(AgentChatEvent::PermissionResolved { request_id: req_key });
                }
                let interrupt = serde_json::json!({
                    "type": "control_request",
                    "request_id": "tvx-interrupt",
                    "request": { "subtype": "interrupt" }
                });
                let _ = stdin.write_all(serialize_line(interrupt).as_bytes()).await;
                let _ = stdin.flush().await;
                let _ = tokio::time::timeout(Duration::from_millis(350), lines.next_line()).await;
                break;
            }
            next = lines.next_line() => {
                let Ok(Some(line)) = next else { break };
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }

                if trimmed.starts_with('{')
                    && let Ok(val) = serde_json::from_str::<Value>(trimmed)
                {
                    match val.get("type").and_then(Value::as_str) {
                        Some("control_response") => {
                            let resp_id = val
                                .pointer("/response/request_id")
                                .and_then(Value::as_str);
                            if resp_id == Some("tvx-init") && !user_sent {
                                user_sent = true;
                                if stdin.write_all(user_msg_line.as_bytes()).await.is_err()
                                    || stdin.flush().await.is_err()
                                {
                                    break;
                                }
                            }
                            continue;
                        }
                        Some("control_request") => {
                            match claude_permission_route(
                                &val,
                                req.permission_mode,
                                &session_allowed_tools,
                            ) {
                                ClaudePermissionRoute::Reply(reply) => {
                                    let _ = stdin
                                        .write_all(serialize_line(reply).as_bytes())
                                        .await;
                                    let _ = stdin.flush().await;
                                }
                                ClaudePermissionRoute::Ask(prompt, pending) => {
                                    pending_permissions.insert(prompt.request_id.clone(), pending);
                                    let _ = ev_tx.send(AgentChatEvent::PermissionRequest(prompt));
                                }
                            }
                            continue;
                        }
                        Some("control_cancel_request") => {
                            if let Some(cid) = val.get("request_id").and_then(Value::as_str) {
                                let key = format!("claude:{cid}");
                                if pending_permissions.remove(&key).is_some() {
                                    let _ = ev_tx.send(AgentChatEvent::PermissionResolved {
                                        request_id: key,
                                    });
                                }
                            }
                            continue;
                        }
                        Some("result") => {
                            got_result = true;
                        }
                        _ => {}
                    }
                }

                for ev in parse_harness_line("claude-code", &line, &mut parser_state) {
                    if ev_tx.send(ev).is_err() {
                        drop(stdin);
                        let _ = child.start_kill();
                        let _ = child.wait().await;
                        if let Some(p) = temp_mcp_cfg.take() {
                            let _ = std::fs::remove_file(p);
                        }
                        return;
                    }
                }

                if got_result {
                    break;
                }
            }
        }
    }

    // Close stdin so Claude exits cleanly after finishing the turn and flushes session state.
    drop(stdin);
    let exit_code = if cancelled {
        let _ = child.start_kill();
        let _ = child.wait().await;
        130
    } else {
        match tokio::time::timeout(Duration::from_secs(3), child.wait()).await {
            Ok(Ok(status)) => status.code().unwrap_or(0),
            _ => {
                let _ = child.start_kill();
                let _ = child.wait().await;
                if got_result { 0 } else { -1 }
            }
        }
    };

    if let Some(p) = temp_mcp_cfg.take() {
        let _ = std::fs::remove_file(p);
    }

    if cancelled {
        let _ = ev_tx.send(AgentChatEvent::Error("Cancelled by user.".into()));
    } else {
        let stderr_text = stderr_task.await.unwrap_or_default();
        if (exit_code != 0 || !parser_state.emitted_any_text) && !stderr_text.is_empty() {
            let _ = ev_tx.send(AgentChatEvent::Error(stderr_text));
        }
    }
    let _ = ev_tx.send(AgentChatEvent::Done { exit_code });
}

fn configure_structured_child_env(cmd: &mut tokio::process::Command, req: &AgentChatTurnRequest) {
    if let Some(cwd) = &req.cwd
        && cwd.is_dir()
    {
        cmd.current_dir(cwd);
    }
    let mut path_entries: Vec<PathBuf> = Vec::new();
    // Direct-SSH guard: `ssh`/`scp`/`sftp` shims (→ `tvx`) first on PATH for broker-backed
    // sessions, so the agent cannot reach Vault hosts around the broker with the user's keys.
    let has_broker_token = req
        .extra_env
        .iter()
        .any(|(k, v)| k == crate::agent::ENV_AGENT_TOKEN && !v.is_empty());
    if has_broker_token
        && let Some(tvx_bin) = find_sibling_tvx_binary()
        && let Some(guard_dir) = crate::agent::ssh_guard::ensure_guard_shims(&tvx_bin)
    {
        cmd.env(crate::agent::ssh_guard::ENV_GUARD_DIR, &guard_dir);
        path_entries.push(guard_dir);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        path_entries.push(dir.to_path_buf());
    }
    if let Some(bin_dir) = req.binary_path.parent()
        && !bin_dir.as_os_str().is_empty()
    {
        path_entries.push(bin_dir.to_path_buf());
    }
    if let Some(existing_path) = std::env::var_os("PATH") {
        path_entries.extend(std::env::split_paths(&existing_path));
    }
    if let Ok(joined) = std::env::join_paths(path_entries) {
        cmd.env("PATH", joined);
    }
    for (k, v) in &req.extra_env {
        cmd.env(k, v);
    }
}

fn build_effective_structured_prompt(req: &AgentChatTurnRequest) -> String {
    let mut prompt = req.prompt.clone();
    if !req.attachments.is_empty() {
        prompt.push_str("\n\nAttached files (inspect directly if relevant):\n");
        for p in &req.attachments {
            prompt.push_str(&format!("- {}\n", p.display()));
        }
    }
    let prompt = prepend_live_context(req.live_context.as_deref(), prompt);
    if req.resume_session_id.is_none()
        && let Some(ctx) = req.system_context.as_deref()
        && !ctx.trim().is_empty()
    {
        return format!(
            "[Termivex Context]\n{}\n\n[User Request]\n{}",
            ctx.trim(),
            prompt
        );
    }
    prompt
}

/// Events from an ACP `session/update` that belong to the current turn.
///
/// `session/load` makes the agent replay the entire conversation as `session/update`
/// notifications *before* it answers the load request (ACP spec; verified on omp 19.4.3).
/// Until our prompt has been sent, that replay is history the UI already shows, so only
/// catalog updates (slash commands) are kept.
pub fn acp_turn_events(val: &Value, prompt_sent: bool) -> Vec<AgentChatEvent> {
    let events = parse_acp_session_update(val);
    if prompt_sent {
        return events;
    }
    events
        .into_iter()
        .filter(|e| matches!(e, AgentChatEvent::CommandsUpdate(_)))
        .collect()
}

/// Parse a single ACP JSON-RPC notification (`session/update`) into `AgentChatEvent`s.
pub fn parse_acp_session_update(val: &Value) -> Vec<AgentChatEvent> {
    let mut out = Vec::new();
    let Some(update) = val.pointer("/params/update") else {
        return out;
    };
    let kind = update
        .get("sessionUpdate")
        .and_then(Value::as_str)
        .unwrap_or("");
    match kind {
        "agent_message_chunk" => {
            if let Some(txt) = update
                .pointer("/content/text")
                .or_else(|| update.get("text"))
                .and_then(Value::as_str)
                && !txt.is_empty()
            {
                out.push(AgentChatEvent::TextDelta(txt.to_string()));
            }
        }
        "agent_thought_chunk" => {
            if let Some(txt) = update
                .pointer("/content/text")
                .or_else(|| update.get("text"))
                .and_then(Value::as_str)
                && !txt.is_empty()
            {
                out.push(AgentChatEvent::ThinkingDelta(txt.to_string()));
            }
        }
        "tool_call" => {
            let id = update
                .get("toolCallId")
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_string();
            let name = update
                .get("title")
                .or_else(|| update.get("kind"))
                .and_then(Value::as_str)
                .unwrap_or("Tool")
                .to_string();
            let summary = summarize_tool_input(update.get("rawInput"));
            out.push(AgentChatEvent::ToolStart { id, name, summary });
        }
        "tool_call_update" => {
            let id = update
                .get("toolCallId")
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_string();
            let status = update.get("status").and_then(Value::as_str).unwrap_or("");
            if matches!(status, "completed" | "failed" | "error") {
                let preview = extract_content_preview(
                    update.get("rawOutput").or_else(|| update.get("content")),
                );
                out.push(AgentChatEvent::ToolEnd {
                    id,
                    name: String::new(),
                    output_preview: preview,
                    is_error: status != "completed",
                });
            }
        }
        "usage_update" => {
            let used = update.get("used").and_then(Value::as_u64).unwrap_or(0);
            let size = update.get("size").and_then(Value::as_u64).unwrap_or(0);
            if used > 0 || size > 0 {
                out.push(AgentChatEvent::Usage {
                    input_tokens: used,
                    output_tokens: 0,
                    context_window: size,
                });
            }
        }
        "available_commands_update" => {
            if let Ok(raw) = serde_json::to_string(val) {
                let mut src = crate::agent::commands::sources::AcpSource::new("acp");
                use crate::agent::commands::sources::CommandCatalogSource as _;
                if let Some(cmds) = src.observe_line(&raw) {
                    out.push(AgentChatEvent::CommandsUpdate(cmds));
                }
            }
        }
        _ => {}
    }
    out
}

/// Generic ACP JSON-RPC stdio chat turn (`omp --mode acp`, `opencode acp`, `agy acp`, etc.).
async fn run_acp_chat_turn(
    req: AgentChatTurnRequest,
    ev_tx: mpsc::UnboundedSender<AgentChatEvent>,
    mut cancel_rx: oneshot::Receiver<()>,
    mut permission_rx: mpsc::UnboundedReceiver<PermissionDecision>,
) {
    use tokio::io::AsyncWriteExt as _;

    let acp_args: Vec<&str> = match req.harness_id.as_str() {
        "omp" => vec!["--mode", "acp"],
        _ => vec!["acp"],
    };

    let mut cmd = tokio::process::Command::new(&req.binary_path);
    cmd.args(&acp_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    configure_structured_child_env(&mut cmd, &req);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = ev_tx.send(AgentChatEvent::Error(format!(
                "Failed to launch ACP harness `{}`: {e}",
                req.binary_path.display()
            )));
            let _ = ev_tx.send(AgentChatEvent::Done { exit_code: -1 });
            return;
        }
    };

    let Some(mut stdin) = child.stdin.take() else {
        let _ = ev_tx.send(AgentChatEvent::Done { exit_code: -1 });
        return;
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = ev_tx.send(AgentChatEvent::Done { exit_code: -1 });
        return;
    };

    let cwd_str = req
        .cwd
        .as_deref()
        .and_then(|p| p.to_str())
        .unwrap_or(".")
        .to_string();

    let mut mcp_servers = Vec::new();
    if let Some(tvx_bin) = find_sibling_tvx_binary() {
        let env_arr: Vec<Value> = req
            .extra_env
            .iter()
            .filter(|(k, _)| {
                k == crate::agent::ENV_AGENT_TOKEN || k == crate::agent::ENV_BROKER_ADDR
            })
            .map(|(k, v)| serde_json::json!({ "name": k, "value": v }))
            .collect();
        mcp_servers.push(serde_json::json!({
            "name": "termivex",
            "command": tvx_bin.to_string_lossy(),
            "args": ["mcp"],
            "env": env_arr
        }));
    }

    let init_req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": 1,
            "clientCapabilities": {},
            "clientInfo": { "name": "termivex", "version": env!("CARGO_PKG_VERSION") }
        }
    });
    let _ = stdin.write_all(format!("{init_req}\n").as_bytes()).await;

    let session_req = if let Some(sid) = req.resume_session_id.as_deref().filter(|s| !s.is_empty())
    {
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/load",
            "params": { "sessionId": sid, "cwd": cwd_str, "mcpServers": mcp_servers }
        })
    } else {
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/new",
            "params": { "cwd": cwd_str, "mcpServers": mcp_servers }
        })
    };
    let _ = stdin.write_all(format!("{session_req}\n").as_bytes()).await;
    let _ = stdin.flush().await;

    let mut lines = BufReader::new(stdout).lines();
    let mut active_session_id: Option<String> = req.resume_session_id.clone();
    let mut prompt_sent = false;
    let mut exit_code = 0;
    let mut pending_permissions: HashMap<String, PendingPermission> = HashMap::new();

    loop {
        tokio::select! {
            Some(decision) = permission_rx.recv() => {
                if let Some(pending) = pending_permissions.remove(&decision.request_id) {
                    let reply = pending.reply_for(&decision.choice_id);
                    let _ = stdin.write_all(format!("{reply}\n").as_bytes()).await;
                    let _ = stdin.flush().await;
                }
            }
            _ = &mut cancel_rx => {
                // ACP: pending permission requests must be answered `cancelled` after session/cancel.
                for (_, pending) in pending_permissions.drain() {
                    let reply = pending.reply_for("");
                    let _ = stdin.write_all(format!("{reply}\n").as_bytes()).await;
                }
                if let Some(ref sid) = active_session_id {
                    let cancel_notif = serde_json::json!({
                        "jsonrpc": "2.0",
                        "method": "session/cancel",
                        "params": { "sessionId": sid }
                    });
                    let _ = stdin.write_all(format!("{cancel_notif}\n").as_bytes()).await;
                    let _ = stdin.flush().await;
                }
                let _ = child.start_kill();
                exit_code = 130;
                break;
            }
            next = lines.next_line() => {
                let Ok(Some(line)) = next else { break };
                let trimmed = line.trim();
                if !trimmed.starts_with('{') { continue; }
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else { continue };

                if val.get("method").and_then(Value::as_str) == Some("session/request_permission")
                    && val.get("id").is_some()
                {
                    match acp_permission_route(&val, req.permission_mode) {
                        PermissionRoute::Reply(reply) => {
                            let _ = stdin.write_all(format!("{reply}\n").as_bytes()).await;
                            let _ = stdin.flush().await;
                        }
                        PermissionRoute::Ask(prompt, pending) => {
                            pending_permissions.insert(prompt.request_id.clone(), pending);
                            let _ = ev_tx.send(AgentChatEvent::PermissionRequest(prompt));
                        }
                    }
                    continue;
                }

                if val.get("id").and_then(Value::as_u64) == Some(2) {
                    if let Some(err) = val.get("error") {
                        if req.resume_session_id.is_some() && !prompt_sent {
                            let new_req = serde_json::json!({
                                "jsonrpc": "2.0",
                                "id": 20,
                                "method": "session/new",
                                "params": { "cwd": cwd_str, "mcpServers": mcp_servers }
                            });
                            let _ = stdin.write_all(format!("{new_req}\n").as_bytes()).await;
                            let _ = stdin.flush().await;
                            continue;
                        }
                        let msg = err
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("ACP session error");
                        let _ = ev_tx.send(AgentChatEvent::Error(msg.to_string()));
                        exit_code = 1;
                        break;
                    }
                    if let Some(sid) = val.pointer("/result/sessionId").and_then(Value::as_str) {
                        active_session_id = Some(sid.to_string());
                        let _ = ev_tx.send(AgentChatEvent::SessionId(sid.to_string()));
                    }
                }

                if val.get("id").and_then(Value::as_u64) == Some(20)
                    && let Some(sid) = val.pointer("/result/sessionId").and_then(Value::as_str)
                {
                    active_session_id = Some(sid.to_string());
                    let _ = ev_tx.send(AgentChatEvent::SessionId(sid.to_string()));
                }

                if !prompt_sent
                    && matches!(val.get("id").and_then(Value::as_u64), Some(2 | 20))
                    && let Some(ref sid) = active_session_id
                {
                    if let Some(m) = req.model.as_deref().filter(|s| !s.trim().is_empty()) {
                        let set_model = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": 3,
                            "method": "session/set_config_option",
                            "params": { "sessionId": sid, "configId": "model", "value": m }
                        });
                        let _ = stdin.write_all(format!("{set_model}\n").as_bytes()).await;
                    }
                    let text_prompt = build_effective_structured_prompt(&req);
                    let prompt_req = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": 4,
                        "method": "session/prompt",
                        "params": {
                            "sessionId": sid,
                            "prompt": [{ "type": "text", "text": text_prompt }]
                        }
                    });
                    let _ = stdin.write_all(format!("{prompt_req}\n").as_bytes()).await;
                    let _ = stdin.flush().await;
                    prompt_sent = true;
                    continue;
                }

                if val.get("method").and_then(Value::as_str) == Some("session/update") {
                    for ev in acp_turn_events(&val, prompt_sent) {
                        let _ = ev_tx.send(ev);
                    }
                    continue;
                }

                if val.get("id").and_then(Value::as_u64) == Some(4) {
                    if let Some(err) = val.get("error") {
                        let msg = err
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("ACP prompt failed");
                        let _ = ev_tx.send(AgentChatEvent::Error(msg.to_string()));
                        exit_code = 1;
                    }
                    break;
                }
            }
        }
    }

    drop(stdin);
    let _ = child.start_kill();
    let _ = child.wait().await;
    let _ = ev_tx.send(AgentChatEvent::Done { exit_code });
}

/// Pi structured JSON-RPC chat turn (`pi --mode rpc`).
async fn run_pi_rpc_chat_turn(
    req: AgentChatTurnRequest,
    ev_tx: mpsc::UnboundedSender<AgentChatEvent>,
    mut cancel_rx: oneshot::Receiver<()>,
) {
    use tokio::io::AsyncWriteExt as _;

    let mut args = vec!["--mode".to_string(), "rpc".to_string()];
    let resuming = if let Some(sid) = req.resume_session_id.as_deref().filter(|s| !s.is_empty()) {
        // `--session-id` opens the cwd's session with this id, or creates it (verified pi 1.8.0;
        // `--session` hard-fails on an unknown id).
        args.push("--session-id".into());
        args.push(sid.to_string());
        true
    } else {
        false
    };
    if let Some(m) = req.model.as_deref().filter(|s| !s.trim().is_empty()) {
        args.push("--model".into());
        if !m.contains(':') {
            args.push(format!("{m}:{}", req.effort.as_str()));
        } else {
            args.push(m.into());
        }
    }
    if !resuming
        && let Some(ctx) = req
            .system_context
            .as_deref()
            .filter(|s| !s.trim().is_empty())
    {
        args.push("--append-system-prompt".into());
        args.push(ctx.to_string());
    }

    let mut cmd = tokio::process::Command::new(&req.binary_path);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    configure_structured_child_env(&mut cmd, &req);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = ev_tx.send(AgentChatEvent::Error(format!(
                "Failed to launch Pi RPC `{}`: {e}",
                req.binary_path.display()
            )));
            let _ = ev_tx.send(AgentChatEvent::Done { exit_code: -1 });
            return;
        }
    };

    let Some(mut stdin) = child.stdin.take() else {
        let _ = ev_tx.send(AgentChatEvent::Done { exit_code: -1 });
        return;
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = ev_tx.send(AgentChatEvent::Done { exit_code: -1 });
        return;
    };

    let mut prompt_text = req.prompt.clone();
    if !req.attachments.is_empty() {
        prompt_text.push_str("\n\nAttached files:\n");
        for p in &req.attachments {
            prompt_text.push_str(&format!("- {}\n", p.display()));
        }
    }
    let prompt_text = prepend_live_context(req.live_context.as_deref(), prompt_text);
    // `get_state` reports the persisted `sessionId` so the next turn can `--session` resume it.
    let state_cmd = serde_json::json!({ "id": "tvx-state", "type": "get_state" });
    let _ = stdin.write_all(format!("{state_cmd}\n").as_bytes()).await;
    let prompt_cmd = serde_json::json!({
        "id": "tvx-prompt-1",
        "type": "prompt",
        "message": prompt_text
    });
    let _ = stdin.write_all(format!("{prompt_cmd}\n").as_bytes()).await;
    let _ = stdin.flush().await;

    let mut lines = BufReader::new(stdout).lines();
    let mut parser_state = ParserState::default();
    let mut exit_code = 0;

    loop {
        tokio::select! {
            _ = &mut cancel_rx => {
                let abort_cmd = serde_json::json!({ "id": "tvx-abort", "type": "abort" });
                let _ = stdin.write_all(format!("{abort_cmd}\n").as_bytes()).await;
                let _ = stdin.flush().await;
                let _ = child.start_kill();
                exit_code = 130;
                break;
            }
            next = lines.next_line() => {
                let Ok(Some(line)) = next else { break };
                let trimmed = line.trim();
                if !trimmed.starts_with('{') { continue; }
                if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                    if val.get("id").and_then(Value::as_str) == Some("tvx-state") {
                        if let Some(sid) = val.pointer("/data/sessionId").and_then(Value::as_str)
                            && !sid.is_empty()
                        {
                            let _ = ev_tx.send(AgentChatEvent::SessionId(sid.to_string()));
                        }
                        continue;
                    }
                    if val.get("type").and_then(Value::as_str) == Some("response")
                        && val.get("command").and_then(Value::as_str) == Some("prompt")
                        && val.get("success").and_then(Value::as_bool) == Some(false)
                    {
                        let msg = val
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("Pi RPC prompt failed");
                        let _ = ev_tx.send(AgentChatEvent::Error(msg.to_string()));
                        exit_code = 1;
                        break;
                    }
                    for ev in parse_harness_line("pi", trimmed, &mut parser_state) {
                        let _ = ev_tx.send(ev);
                    }
                    if val.get("type").and_then(Value::as_str) == Some("agent_end") {
                        break;
                    }
                }
            }
        }
    }

    drop(stdin);
    let _ = child.start_kill();
    let _ = child.wait().await;
    let _ = ev_tx.send(AgentChatEvent::Done { exit_code });
}

/// Per-turn state for the `codex app-server` notification parser.
#[derive(Debug, Default)]
pub struct CodexAppServerState {
    /// Active turn id (needed for `turn/interrupt`).
    pub turn_id: Option<String>,
    /// Exit code once `turn/completed` arrived (`0` ok, `1` failed, `130` interrupted).
    pub finished: Option<i32>,
    delta_items: std::collections::HashSet<String>,
    last_text_item: Option<String>,
    /// `fileChange` item id → changed paths, shown in edit approval prompts.
    pub file_change_paths: HashMap<String, String>,
}

impl CodexAppServerState {
    fn text_chunk(&mut self, item_id: &str, text: &str) -> String {
        let sep = match &self.last_text_item {
            Some(prev) if prev != item_id => "\n\n",
            _ => "",
        };
        self.last_text_item = Some(item_id.to_string());
        format!("{sep}{text}")
    }
}

/// Map one `codex app-server` (v2 protocol) server notification onto `AgentChatEvent`s.
///
/// Shapes verified against `codex app-server generate-json-schema` (codex-cli 0.174.0).
pub fn parse_codex_app_server_notification(
    val: &Value,
    state: &mut CodexAppServerState,
) -> Vec<AgentChatEvent> {
    let mut out = Vec::new();
    let method = val.get("method").and_then(Value::as_str).unwrap_or("");
    let params = val.get("params").cloned().unwrap_or(Value::Null);
    let pstr = |ptr: &str| params.pointer(ptr).and_then(Value::as_str).unwrap_or("");

    match method {
        "item/agentMessage/delta" => {
            let delta = pstr("/delta");
            if !delta.is_empty() {
                let item_id = pstr("/itemId").to_string();
                state.delta_items.insert(item_id.clone());
                out.push(AgentChatEvent::TextDelta(state.text_chunk(&item_id, delta)));
            }
        }
        "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
            let delta = pstr("/delta");
            if !delta.is_empty() {
                out.push(AgentChatEvent::ThinkingDelta(delta.to_string()));
            }
        }
        "item/started" | "item/completed" => {
            let Some(item) = params.get("item") else {
                return out;
            };
            let started = method == "item/started";
            let itype = item.get("type").and_then(Value::as_str).unwrap_or("");
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("item")
                .to_string();
            let status = item.get("status").and_then(Value::as_str).unwrap_or("");
            let status_failed = matches!(status, "failed" | "declined");

            let tool: Option<(String, String)> = match itype {
                "commandExecution" => Some((
                    "Shell".into(),
                    truncate_chars(
                        item.get("command").and_then(Value::as_str).unwrap_or(""),
                        120,
                    ),
                )),
                "fileChange" => {
                    let paths: Vec<&str> = item
                        .get("changes")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(|c| c.get("path").and_then(Value::as_str))
                                .collect()
                        })
                        .unwrap_or_default();
                    if started && !paths.is_empty() {
                        state
                            .file_change_paths
                            .insert(id.clone(), truncate_chars(&paths.join("\n"), 1500));
                    }
                    Some(("Edit".into(), truncate_chars(&paths.join(", "), 120)))
                }
                "mcpToolCall" => Some((
                    format!(
                        "{}.{}",
                        item.get("server").and_then(Value::as_str).unwrap_or("mcp"),
                        item.get("tool").and_then(Value::as_str).unwrap_or("tool")
                    ),
                    summarize_tool_input(item.get("arguments")),
                )),
                "dynamicToolCall" => Some((
                    item.get("tool")
                        .and_then(Value::as_str)
                        .unwrap_or("tool")
                        .to_string(),
                    summarize_tool_input(item.get("arguments")),
                )),
                "webSearch" => Some((
                    "WebSearch".into(),
                    truncate_chars(item.get("query").and_then(Value::as_str).unwrap_or(""), 120),
                )),
                _ => None,
            };

            if let Some((name, summary)) = tool {
                if started {
                    out.push(AgentChatEvent::ToolStart { id, name, summary });
                } else {
                    let (preview, is_error) = match itype {
                        "commandExecution" => (
                            truncate_chars(
                                item.get("aggregatedOutput")
                                    .and_then(Value::as_str)
                                    .unwrap_or(""),
                                240,
                            ),
                            status_failed
                                || item
                                    .get("exitCode")
                                    .and_then(Value::as_i64)
                                    .is_some_and(|c| c != 0),
                        ),
                        "mcpToolCall" => {
                            let err = item
                                .pointer("/error/message")
                                .and_then(Value::as_str)
                                .map(|s| truncate_chars(s, 240));
                            let has_err = err.is_some();
                            (
                                err.unwrap_or_else(|| extract_content_preview(item.get("result"))),
                                status_failed || has_err,
                            )
                        }
                        _ => (String::new(), status_failed),
                    };
                    out.push(AgentChatEvent::ToolEnd {
                        id,
                        name,
                        output_preview: preview,
                        is_error,
                    });
                }
            } else if itype == "agentMessage" && !started && !state.delta_items.contains(&id) {
                // No streamed deltas for this message (e.g. delivered whole): emit it once.
                if let Some(text) = item.get("text").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    out.push(AgentChatEvent::TextDelta(state.text_chunk(&id, text)));
                }
            }
        }
        "thread/tokenUsage/updated" => {
            let last = params.pointer("/tokenUsage/last");
            let n = |k: &str| {
                last.and_then(|l| l.get(k))
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
            };
            out.push(AgentChatEvent::Usage {
                input_tokens: n("inputTokens"),
                output_tokens: n("outputTokens"),
                context_window: params
                    .pointer("/tokenUsage/modelContextWindow")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            });
        }
        "serverRequest/resolved" => {
            if let Some(rid) = params.get("requestId") {
                out.push(AgentChatEvent::PermissionResolved {
                    request_id: jsonrpc_id_key("codex", rid),
                });
            }
        }
        "model/rerouted" => {
            let to = pstr("/toModel");
            if !to.is_empty() {
                out.push(AgentChatEvent::Model(to.to_string()));
            }
        }
        "turn/started" => {
            let tid = pstr("/turn/id");
            if !tid.is_empty() {
                state.turn_id = Some(tid.to_string());
            }
        }
        "turn/completed" => {
            match pstr("/turn/status") {
                "failed" => {
                    let msg = params
                        .pointer("/turn/error/message")
                        .and_then(Value::as_str)
                        .unwrap_or("Codex turn failed");
                    out.push(AgentChatEvent::Error(msg.to_string()));
                    state.finished = Some(1);
                }
                "interrupted" => state.finished = Some(130),
                _ => state.finished = Some(0),
            };
        }
        "error" => {
            let will_retry = params
                .get("willRetry")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !will_retry {
                let msg = params
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("Codex error");
                out.push(AgentChatEvent::Error(msg.to_string()));
            }
        }
        _ => {}
    }
    out
}

/// Codex `(sandbox, approvalPolicy)` for a Termivex permission mode.
///
/// - Ask: `untrusted` — every command outside Codex's known-safe read-only set asks first.
/// - Accept Edits: `on-request` — sandboxed workspace edits run, escalations ask
///   (file-change approvals are auto-accepted by [`codex_permission_route`]).
/// - Full Access: `never` with `danger-full-access`.
pub fn codex_policy_for_mode(mode: AgentPermissionMode) -> (&'static str, &'static str) {
    match mode {
        AgentPermissionMode::Ask => ("workspace-write", "untrusted"),
        AgentPermissionMode::AcceptEdits => ("workspace-write", "on-request"),
        AgentPermissionMode::FullAccess => ("danger-full-access", "never"),
    }
}

/// Codex structured JSON-RPC chat turn over `codex app-server` (v2 thread/turn protocol):
/// `initialize` → `initialized` → `thread/start` | `thread/resume` → `turn/start`,
/// cancelled with `turn/interrupt`. The Termivex MCP server is injected per thread through
/// `config.mcp_servers`, and the broker token reaches it via `env_vars` (never argv).
/// Approval requests become [`AgentChatEvent::PermissionRequest`]s answered via `permission_rx`.
async fn run_codex_app_server_chat_turn(
    req: AgentChatTurnRequest,
    ev_tx: mpsc::UnboundedSender<AgentChatEvent>,
    mut cancel_rx: oneshot::Receiver<()>,
    mut permission_rx: mpsc::UnboundedReceiver<PermissionDecision>,
) {
    use tokio::io::AsyncWriteExt as _;

    const ID_INIT: u64 = 1;
    const ID_THREAD: u64 = 2;
    const ID_THREAD_FALLBACK: u64 = 3;
    const ID_TURN: u64 = 4;

    let mut cmd = tokio::process::Command::new(&req.binary_path);
    cmd.arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    configure_structured_child_env(&mut cmd, &req);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = ev_tx.send(AgentChatEvent::Error(format!(
                "Failed to launch `{} app-server`: {e}",
                req.binary_path.display()
            )));
            let _ = ev_tx.send(AgentChatEvent::Done { exit_code: -1 });
            return;
        }
    };
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.start_kill();
        let _ = ev_tx.send(AgentChatEvent::Done { exit_code: -1 });
        return;
    };
    let stderr_task = child.stderr.take().map(|err| {
        tokio::spawn(async move {
            let mut collected = String::new();
            let mut reader = BufReader::new(err).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if collected.len() < 4000 && !line.trim().is_empty() {
                    collected.push_str(line.trim());
                    collected.push('\n');
                }
            }
            collected
        })
    });

    let cwd_str = req
        .cwd
        .as_deref()
        .filter(|p| p.is_dir())
        .and_then(|p| p.to_str())
        .map(str::to_string);

    let mut config = serde_json::Map::new();
    if let Some(tvx_bin) = find_sibling_tvx_binary() {
        let forwarded: Vec<&str> = req
            .extra_env
            .iter()
            .map(|(k, _)| k.as_str())
            .filter(|k| *k == crate::agent::ENV_AGENT_TOKEN || *k == crate::agent::ENV_BROKER_ADDR)
            .collect();
        config.insert(
            "mcp_servers".into(),
            serde_json::json!({
                "termivex": {
                    "command": tvx_bin.to_string_lossy(),
                    "args": ["mcp"],
                    "env_vars": forwarded
                }
            }),
        );
    }
    let (sandbox, approval_policy) = codex_policy_for_mode(req.permission_mode);
    let mut thread_params = serde_json::json!({
        "cwd": cwd_str,
        "approvalPolicy": approval_policy,
        "sandbox": sandbox,
        "config": Value::Object(config),
    });
    if let Some(m) = req.model.as_deref().filter(|s| !s.trim().is_empty()) {
        thread_params["model"] = Value::String(m.to_string());
    }
    let mut start_params = thread_params.clone();
    if let Some(ctx) = req
        .system_context
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        start_params["developerInstructions"] = Value::String(ctx.trim().to_string());
    }
    let resume_id = req
        .resume_session_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let send = |v: Value| format!("{v}\n");
    let init = serde_json::json!({
        "jsonrpc": "2.0", "id": ID_INIT, "method": "initialize",
        "params": { "clientInfo": { "name": "termivex", "title": "Termivex", "version": env!("CARGO_PKG_VERSION") } }
    });
    let _ = stdin.write_all(send(init).as_bytes()).await;
    let _ = stdin
        .write_all(
            send(serde_json::json!({ "jsonrpc": "2.0", "method": "initialized" })).as_bytes(),
        )
        .await;
    let thread_req = match &resume_id {
        Some(tid) => {
            let mut p = thread_params.clone();
            p["threadId"] = Value::String(tid.clone());
            serde_json::json!({ "jsonrpc": "2.0", "id": ID_THREAD, "method": "thread/resume", "params": p })
        }
        None => {
            serde_json::json!({ "jsonrpc": "2.0", "id": ID_THREAD, "method": "thread/start", "params": start_params })
        }
    };
    let _ = stdin.write_all(send(thread_req).as_bytes()).await;
    let _ = stdin.flush().await;

    // Prompt: images go as `localImage` inputs, other attachments are listed in the text.
    let mut prompt_text = prepend_live_context(req.live_context.as_deref(), req.prompt.clone());
    let mut image_inputs = Vec::new();
    let mut other_files = Vec::new();
    for p in &req.attachments {
        if is_image_path(p) {
            image_inputs
                .push(serde_json::json!({ "type": "localImage", "path": p.display().to_string() }));
        } else {
            other_files.push(p);
        }
    }
    if !other_files.is_empty() {
        prompt_text.push_str("\n\nAttached files (inspect directly if relevant):\n");
        for p in other_files {
            prompt_text.push_str(&format!("- {}\n", p.display()));
        }
    }
    let mut input = vec![serde_json::json!({ "type": "text", "text": prompt_text })];
    input.extend(image_inputs);
    let effort = match req.effort {
        AgentEffortLevel::Low => "low",
        AgentEffortLevel::Medium => "medium",
        AgentEffortLevel::High => "high",
        AgentEffortLevel::Max => "xhigh",
    };

    let mut lines = BufReader::new(stdout).lines();
    let mut state = CodexAppServerState::default();
    let mut thread_id: Option<String> = None;
    let mut exit_code = 0;
    let mut got_any_output = false;
    let mut pending_permissions: HashMap<String, PendingPermission> = HashMap::new();

    loop {
        tokio::select! {
            Some(decision) = permission_rx.recv() => {
                if let Some(pending) = pending_permissions.remove(&decision.request_id) {
                    let reply = pending.reply_for(&decision.choice_id);
                    let _ = stdin.write_all(send(reply).as_bytes()).await;
                    let _ = stdin.flush().await;
                }
            }
            _ = &mut cancel_rx => {
                for (_, pending) in pending_permissions.drain() {
                    let _ = stdin.write_all(send(pending.reply_for("")).as_bytes()).await;
                }
                if let (Some(tid), Some(turn)) = (&thread_id, &state.turn_id) {
                    let interrupt = serde_json::json!({
                        "jsonrpc": "2.0", "id": 99, "method": "turn/interrupt",
                        "params": { "threadId": tid, "turnId": turn }
                    });
                    let _ = stdin.write_all(send(interrupt).as_bytes()).await;
                    let _ = stdin.flush().await;
                    // Give Codex a moment to record the interruption in the rollout.
                    let _ = tokio::time::timeout(Duration::from_millis(400), lines.next_line()).await;
                }
                exit_code = 130;
                break;
            }
            next = lines.next_line() => {
                let Ok(Some(line)) = next else { break };
                let trimmed = line.trim();
                if !trimmed.starts_with('{') { continue; }
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else { continue };
                got_any_output = true;
                let id = val.get("id").and_then(Value::as_u64);
                let is_request = val.get("method").is_some() && val.get("id").is_some();

                if is_request {
                    match codex_permission_route(&val, req.permission_mode, &state) {
                        PermissionRoute::Reply(reply) => {
                            let _ = stdin.write_all(send(reply).as_bytes()).await;
                            let _ = stdin.flush().await;
                        }
                        PermissionRoute::Ask(prompt, pending) => {
                            pending_permissions.insert(prompt.request_id.clone(), pending);
                            let _ = ev_tx.send(AgentChatEvent::PermissionRequest(prompt));
                        }
                    }
                    continue;
                }

                if matches!(id, Some(ID_THREAD | ID_THREAD_FALLBACK)) {
                    if let Some(err) = val.get("error") {
                        if id == Some(ID_THREAD) && resume_id.is_some() {
                            // Stale/unknown thread: start a fresh one instead of failing the turn.
                            let fresh = serde_json::json!({
                                "jsonrpc": "2.0", "id": ID_THREAD_FALLBACK,
                                "method": "thread/start", "params": start_params
                            });
                            let _ = stdin.write_all(send(fresh).as_bytes()).await;
                            let _ = stdin.flush().await;
                            continue;
                        }
                        let msg = err.get("message").and_then(Value::as_str).unwrap_or("Codex thread error");
                        let _ = ev_tx.send(AgentChatEvent::Error(msg.to_string()));
                        exit_code = 1;
                        break;
                    }
                    let Some(tid) = val.pointer("/result/thread/id").and_then(Value::as_str) else {
                        continue;
                    };
                    thread_id = Some(tid.to_string());
                    let _ = ev_tx.send(AgentChatEvent::SessionId(tid.to_string()));
                    if let Some(m) = val.pointer("/result/model").and_then(Value::as_str)
                        && !m.is_empty()
                    {
                        let _ = ev_tx.send(AgentChatEvent::Model(m.to_string()));
                    }
                    let mut turn_params = serde_json::json!({
                        "threadId": tid,
                        "input": input,
                        "effort": effort,
                        "approvalPolicy": approval_policy,
                    });
                    if let Some(m) = req.model.as_deref().filter(|s| !s.trim().is_empty()) {
                        turn_params["model"] = Value::String(m.to_string());
                    }
                    let turn = serde_json::json!({
                        "jsonrpc": "2.0", "id": ID_TURN, "method": "turn/start", "params": turn_params
                    });
                    let _ = stdin.write_all(send(turn).as_bytes()).await;
                    let _ = stdin.flush().await;
                    continue;
                }

                if id == Some(ID_TURN) {
                    if let Some(err) = val.get("error") {
                        let msg = err.get("message").and_then(Value::as_str).unwrap_or("Codex turn/start failed");
                        let _ = ev_tx.send(AgentChatEvent::Error(msg.to_string()));
                        exit_code = 1;
                        break;
                    }
                    if let Some(turn) = val.pointer("/result/turn/id").and_then(Value::as_str) {
                        state.turn_id = Some(turn.to_string());
                    }
                    continue;
                }

                if id.is_some() {
                    continue; // e.g. initialize / interrupt responses
                }

                for ev in parse_codex_app_server_notification(&val, &mut state) {
                    if let AgentChatEvent::PermissionResolved { request_id } = &ev {
                        pending_permissions.remove(request_id);
                    }
                    let _ = ev_tx.send(ev);
                }
                if let Some(code) = state.finished {
                    exit_code = code;
                    break;
                }
            }
        }
    }

    drop(stdin);
    let _ = child.start_kill();
    let _ = child.wait().await;
    let stderr = match stderr_task {
        Some(task) => task.await.unwrap_or_default(),
        None => String::new(),
    };
    // Stream ended before `turn/completed` (crash, auth failure, bad flag): surface why.
    if exit_code == 0 && state.finished.is_none() {
        let msg = if !stderr.trim().is_empty() {
            truncate_chars(stderr.trim(), 1200)
        } else if got_any_output {
            "Codex app-server exited before the turn completed.".to_string()
        } else {
            "Codex app-server produced no output.".to_string()
        };
        let _ = ev_tx.send(AgentChatEvent::Error(msg));
        exit_code = 1;
    }
    let _ = ev_tx.send(AgentChatEvent::Done { exit_code });
}

#[derive(Debug, Default)]
pub struct ParserState {
    pub emitted_stream_deltas: bool,
    pub emitted_any_text: bool,
    pub last_session_id: Option<String>,
    pub last_model: Option<String>,
    pub last_input_tokens: u64,
    pub last_output_tokens: u64,
    pub last_context_window: u64,
}

/// Parse one stdout line from a harness into zero or more normalized `AgentChatEvent`s.
pub fn parse_harness_line(
    harness_id: &str,
    line: &str,
    state: &mut ParserState,
) -> Vec<AgentChatEvent> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        if !trimmed.starts_with("{\"") {
            state.emitted_any_text = true;
            return vec![AgentChatEvent::TextDelta(format!("{line}\n"))];
        }
        return Vec::new();
    };

    let mut events = Vec::new();

    if let Some(sid) = extract_str(
        &val,
        &["session_id", "sessionID", "conversation_id", "thread_id"],
    ) && state.last_session_id.as_deref() != Some(sid)
    {
        state.last_session_id = Some(sid.to_string());
        events.push(AgentChatEvent::SessionId(sid.to_string()));
    }

    if let Some(model) = val
        .get("model")
        .and_then(Value::as_str)
        .or_else(|| val.pointer("/message/model").and_then(Value::as_str))
        && !model.is_empty()
        && !(model.starts_with('<') && model.ends_with('>'))
        && state.last_model.as_deref() != Some(model)
    {
        state.last_model = Some(model.to_string());
        events.push(AgentChatEvent::Model(model.to_string()));
    }

    // Extract live token usage whenever present in any harness payload
    if let Some((in_tok, out_tok, ctx_win)) = extract_usage(&val, state) {
        events.push(AgentChatEvent::Usage {
            input_tokens: in_tok,
            output_tokens: out_tok,
            context_window: ctx_win,
        });
    }

    match harness_id {
        "claude-code" | "antigravity-cli" => parse_claude_or_agy(&val, state, &mut events),
        "codex" => parse_codex(&val, state, &mut events),
        "opencode" => parse_opencode(&val, state, &mut events),
        "pi" | "omp" => parse_pi_family(&val, state, &mut events),
        _ => parse_generic_json(&val, state, &mut events),
    }

    events
}

fn extract_usage(val: &Value, state: &mut ParserState) -> Option<(u64, u64, u64)> {
    // Ignore subagent / sidechain frames (`parent_tool_use_id != null`) so they never distort main context
    if val.get("parent_tool_use_id").is_some_and(|v| !v.is_null()) {
        return None;
    }

    let ev_type = val.get("type").and_then(Value::as_str).unwrap_or("");

    // Select contextWindow from `modelUsage`, preferring the main thread's active response model
    if let Some(mu) = val.get("modelUsage").and_then(Value::as_object) {
        let mut best_cw = 0u64;
        if let Some(main_model) = state.last_model.as_deref()
            && let Some(entry) = mu.get(main_model)
            && let Some(cw) = entry.get("contextWindow").and_then(Value::as_u64)
            && cw > 0
        {
            best_cw = cw;
        }
        if best_cw == 0 {
            for entry in mu.values() {
                if let Some(cw) = entry.get("contextWindow").and_then(Value::as_u64)
                    && cw > best_cw
                {
                    best_cw = cw;
                }
            }
        }
        if best_cw > 0 {
            state.last_context_window = best_cw;
        }
    }

    // Never guess a bogus 200k default before the CLI reports the true window (e.g. 1M vs 200k)
    let ctx_win = state.last_context_window;

    // On Claude `result` events, `val.usage` is the CUMULATIVE sum across all tool-calling rounds.
    // Keep the real single-turn `last_input_tokens` and only refresh `context_window`!
    if ev_type == "result" && state.last_input_tokens > 0 {
        return Some((state.last_input_tokens, state.last_output_tokens, ctx_win));
    }

    let u = val
        .pointer("/message/usage")
        .or_else(|| val.pointer("/event/message/usage"))
        .or_else(|| val.get("usage"))
        .or_else(|| val.pointer("/part/tokens"))?;

    let input = u
        .get("input_tokens")
        .or_else(|| u.get("input"))
        .or_else(|| u.get("prompt_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_read = u
        .get("cache_read_input_tokens")
        .or_else(|| u.get("cached_input_tokens"))
        .or_else(|| u.pointer("/cache/read"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_create = u
        .get("cache_creation_input_tokens")
        .or_else(|| u.pointer("/cache/write"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let output = u
        .get("output_tokens")
        .or_else(|| u.get("output"))
        .or_else(|| u.get("completion_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);

    let total_in = input + cache_read + cache_create;
    if total_in == 0 && output == 0 {
        None
    } else {
        state.last_input_tokens = total_in;
        state.last_output_tokens = output;
        Some((total_in, output, ctx_win))
    }
}

fn parse_claude_or_agy(val: &Value, state: &mut ParserState, out: &mut Vec<AgentChatEvent>) {
    let ev_type = val.get("type").and_then(Value::as_str).unwrap_or("");
    match ev_type {
        "stream_event" => {
            if let Some(ev) = val.get("event") {
                let inner_type = ev.get("type").and_then(Value::as_str).unwrap_or("");
                match inner_type {
                    "content_block_delta" => {
                        if let Some(delta) = ev.get("delta") {
                            let dtype = delta.get("type").and_then(Value::as_str).unwrap_or("");
                            if dtype == "text_delta"
                                && let Some(txt) = delta.get("text").and_then(Value::as_str)
                                && !txt.is_empty()
                            {
                                state.emitted_stream_deltas = true;
                                state.emitted_any_text = true;
                                out.push(AgentChatEvent::TextDelta(txt.to_string()));
                            } else if dtype == "thinking_delta"
                                && let Some(th) = delta.get("thinking").and_then(Value::as_str)
                                && !th.is_empty()
                            {
                                out.push(AgentChatEvent::ThinkingDelta(th.to_string()));
                            }
                        }
                    }
                    "content_block_start" => {
                        if let Some(cb) = ev.get("content_block")
                            && cb.get("type").and_then(Value::as_str) == Some("tool_use")
                        {
                            let id = cb
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("tool")
                                .to_string();
                            let name = cb
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("tool")
                                .to_string();
                            let summary = summarize_tool_input(cb.get("input"));
                            out.push(AgentChatEvent::ToolStart { id, name, summary });
                        }
                    }
                    _ => {}
                }
            }
        }
        "assistant" => {
            if let Some(blocks) = val.pointer("/message/content").and_then(Value::as_array) {
                for b in blocks {
                    match b.get("type").and_then(Value::as_str).unwrap_or("") {
                        "text" => {
                            if !state.emitted_stream_deltas
                                && let Some(t) = b.get("text").and_then(Value::as_str)
                                && !t.is_empty()
                            {
                                state.emitted_any_text = true;
                                out.push(AgentChatEvent::TextDelta(t.to_string()));
                            }
                        }
                        "tool_use" => {
                            let id = b
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("tool")
                                .to_string();
                            let name = b
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("tool")
                                .to_string();
                            let summary = summarize_tool_input(b.get("input"));
                            out.push(AgentChatEvent::ToolStart { id, name, summary });
                        }
                        _ => {}
                    }
                }
            } else if let Some(txt) = val.get("text").and_then(Value::as_str)
                && !txt.is_empty()
                && !state.emitted_stream_deltas
            {
                state.emitted_any_text = true;
                out.push(AgentChatEvent::TextDelta(txt.to_string()));
            }
        }
        "user" => {
            if let Some(blocks) = val.pointer("/message/content").and_then(Value::as_array) {
                for b in blocks {
                    if b.get("type").and_then(Value::as_str) == Some("tool_result") {
                        let id = b
                            .get("tool_use_id")
                            .and_then(Value::as_str)
                            .unwrap_or("tool")
                            .to_string();
                        let is_error = b.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                        let preview = extract_content_preview(b.get("content"));
                        out.push(AgentChatEvent::ToolEnd {
                            id,
                            name: String::new(),
                            output_preview: preview,
                            is_error,
                        });
                    }
                }
            }
        }
        "message" | "delta" | "text" | "content" => {
            let role = val
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("assistant");
            if role == "assistant" {
                let txt = val
                    .get("delta")
                    .and_then(Value::as_str)
                    .or_else(|| val.get("text").and_then(Value::as_str))
                    .or_else(|| val.get("content").and_then(Value::as_str));
                if let Some(t) = txt
                    && !t.is_empty()
                {
                    state.emitted_stream_deltas = true;
                    state.emitted_any_text = true;
                    out.push(AgentChatEvent::TextDelta(t.to_string()));
                }
            }
        }
        "tool_use" | "tool_call" => {
            let id = extract_str(val, &["tool_id", "id", "call_id"])
                .unwrap_or("tool")
                .to_string();
            let name = extract_str(val, &["tool_name", "name", "tool"])
                .unwrap_or("tool")
                .to_string();
            let summary = summarize_tool_input(
                val.get("parameters")
                    .or_else(|| val.get("input"))
                    .or_else(|| val.get("arguments")),
            );
            out.push(AgentChatEvent::ToolStart { id, name, summary });
        }
        "tool_result" => {
            let id = extract_str(val, &["tool_id", "tool_use_id", "id", "call_id"])
                .unwrap_or("tool")
                .to_string();
            let name = extract_str(val, &["tool_name", "name"])
                .unwrap_or("")
                .to_string();
            let is_error = val
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(val.get("status").and_then(Value::as_str) == Some("error"));
            let preview = extract_content_preview(
                val.get("output")
                    .or_else(|| val.get("result"))
                    .or_else(|| val.get("content")),
            );
            out.push(AgentChatEvent::ToolEnd {
                id,
                name,
                output_preview: preview,
                is_error,
            });
        }
        "system" => {
            let sub = val.get("subtype").and_then(Value::as_str).unwrap_or("");
            if (sub == "init" || sub == "commands_changed")
                && let Ok(line) = serde_json::to_string(val)
            {
                let mut src = crate::agent::commands::sources::ClaudeStreamJsonSource::new();
                use crate::agent::commands::sources::CommandCatalogSource as _;
                if let Some(cmds) = src.observe_line(&line)
                    && !cmds.is_empty()
                {
                    out.push(AgentChatEvent::CommandsUpdate(cmds));
                }
            }
        }
        "result" => {
            let is_error = val
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if let Some(res_text) = val
                .get("result")
                .and_then(Value::as_str)
                .or_else(|| val.get("response").and_then(Value::as_str))
                && !res_text.is_empty()
            {
                if is_error {
                    out.push(AgentChatEvent::Error(res_text.to_string()));
                } else if !state.emitted_any_text {
                    state.emitted_any_text = true;
                    out.push(AgentChatEvent::ReplaceText(res_text.to_string()));
                }
            }
        }
        "error" => {
            let msg = val
                .pointer("/error/message")
                .and_then(Value::as_str)
                .or_else(|| val.get("message").and_then(Value::as_str))
                .unwrap_or("Agent reported an error");
            out.push(AgentChatEvent::Error(msg.to_string()));
        }
        _ => {}
    }
}

fn parse_codex(val: &Value, state: &mut ParserState, out: &mut Vec<AgentChatEvent>) {
    let ev_type = val.get("type").and_then(Value::as_str).unwrap_or("");
    match ev_type {
        "item.started" | "item.updated" | "item.completed" => {
            if let Some(item) = val.get("item") {
                let itype = item.get("type").and_then(Value::as_str).unwrap_or("");
                let id = item
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("item")
                    .to_string();
                match itype {
                    "agent_message" => {
                        if let Some(text) = item.get("text").and_then(Value::as_str)
                            && !text.is_empty()
                        {
                            state.emitted_any_text = true;
                            out.push(AgentChatEvent::ReplaceText(text.to_string()));
                        }
                    }
                    "reasoning" => {
                        if ev_type == "item.completed"
                            && let Some(text) = item.get("text").and_then(Value::as_str)
                            && !text.is_empty()
                        {
                            out.push(AgentChatEvent::ThinkingDelta(text.to_string()));
                        }
                    }
                    "command_execution" => {
                        let cmd = item
                            .get("command")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        if ev_type == "item.started" {
                            out.push(AgentChatEvent::ToolStart {
                                id,
                                name: "Shell".into(),
                                summary: truncate_chars(&cmd, 120),
                            });
                        } else if ev_type == "item.completed" {
                            let exit = item.get("exit_code").and_then(Value::as_i64).unwrap_or(0);
                            let preview = item
                                .get("aggregated_output")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            out.push(AgentChatEvent::ToolEnd {
                                id,
                                name: "Shell".into(),
                                output_preview: truncate_chars(preview, 240),
                                is_error: exit != 0,
                            });
                        }
                    }
                    "mcp_tool_call" | "file_change" | "web_search" => {
                        let name = item
                            .get("tool")
                            .and_then(Value::as_str)
                            .unwrap_or(itype)
                            .to_string();
                        if ev_type == "item.started" {
                            out.push(AgentChatEvent::ToolStart {
                                id,
                                name,
                                summary: summarize_tool_input(item.get("arguments")),
                            });
                        } else if ev_type == "item.completed" {
                            let is_error =
                                item.get("status").and_then(Value::as_str) == Some("failed");
                            out.push(AgentChatEvent::ToolEnd {
                                id,
                                name,
                                output_preview: extract_content_preview(item.get("result")),
                                is_error,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        "error" | "turn.failed" => {
            let msg = val
                .pointer("/error/message")
                .and_then(Value::as_str)
                .or_else(|| val.get("message").and_then(Value::as_str))
                .unwrap_or("Codex turn failed");
            out.push(AgentChatEvent::Error(msg.to_string()));
        }
        _ => {}
    }
}

fn parse_opencode(val: &Value, state: &mut ParserState, out: &mut Vec<AgentChatEvent>) {
    let ev_type = val.get("type").and_then(Value::as_str).unwrap_or("");
    let part = val.get("part");
    match ev_type {
        "text" => {
            let txt = part
                .and_then(|p| p.get("text").and_then(Value::as_str))
                .or_else(|| val.get("text").and_then(Value::as_str));
            if let Some(t) = txt
                && !t.is_empty()
            {
                state.emitted_any_text = true;
                out.push(AgentChatEvent::TextDelta(t.to_string()));
            }
        }
        "reasoning" => {
            if let Some(t) = part.and_then(|p| p.get("text").and_then(Value::as_str))
                && !t.is_empty()
            {
                out.push(AgentChatEvent::ThinkingDelta(t.to_string()));
            }
        }
        "tool_use" => {
            if let Some(p) = part {
                let id = p
                    .get("callID")
                    .or_else(|| p.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string();
                let name = p
                    .get("tool")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string();
                let status = p
                    .pointer("/state/status")
                    .and_then(Value::as_str)
                    .unwrap_or("completed");
                let summary = summarize_tool_input(p.pointer("/state/input"));
                out.push(AgentChatEvent::ToolStart {
                    id: id.clone(),
                    name: name.clone(),
                    summary,
                });
                if matches!(status, "completed" | "error") {
                    let preview = extract_content_preview(
                        p.pointer("/state/output")
                            .or_else(|| p.pointer("/state/error")),
                    );
                    out.push(AgentChatEvent::ToolEnd {
                        id,
                        name,
                        output_preview: preview,
                        is_error: status == "error",
                    });
                }
            }
        }
        "error" => {
            let msg = val
                .pointer("/error/message")
                .and_then(Value::as_str)
                .or_else(|| val.get("message").and_then(Value::as_str))
                .unwrap_or("OpenCode error");
            out.push(AgentChatEvent::Error(msg.to_string()));
        }
        _ => {}
    }
}

fn parse_pi_family(val: &Value, state: &mut ParserState, out: &mut Vec<AgentChatEvent>) {
    let ev_type = val.get("type").and_then(Value::as_str).unwrap_or("");
    match ev_type {
        "message_update" => {
            if let Some(ame) = val.get("assistantMessageEvent") {
                match ame.get("type").and_then(Value::as_str).unwrap_or("") {
                    "text_delta" => {
                        if let Some(d) = ame.get("delta").and_then(Value::as_str)
                            && !d.is_empty()
                        {
                            state.emitted_stream_deltas = true;
                            state.emitted_any_text = true;
                            out.push(AgentChatEvent::TextDelta(d.to_string()));
                        }
                    }
                    "thinking_delta" => {
                        if let Some(d) = ame.get("delta").and_then(Value::as_str)
                            && !d.is_empty()
                        {
                            out.push(AgentChatEvent::ThinkingDelta(d.to_string()));
                        }
                    }
                    _ => {}
                }
            }
        }
        "message_end" => {
            if !state.emitted_stream_deltas
                && val.pointer("/message/role").and_then(Value::as_str) == Some("assistant")
                && let Some(content) = val.pointer("/message/content").and_then(Value::as_array)
            {
                let mut combined = String::new();
                for block in content {
                    if block.get("type").and_then(Value::as_str) == Some("text")
                        && let Some(t) = block.get("text").and_then(Value::as_str)
                    {
                        combined.push_str(t);
                    }
                }
                if !combined.is_empty() {
                    state.emitted_any_text = true;
                    out.push(AgentChatEvent::ReplaceText(combined));
                }
            }
        }
        "tool_execution_start" => {
            let id = extract_str(val, &["toolCallId", "id"])
                .unwrap_or("tool")
                .to_string();
            let name = extract_str(val, &["toolName", "name"])
                .unwrap_or("tool")
                .to_string();
            let summary = summarize_tool_input(val.get("args").or_else(|| val.get("input")));
            out.push(AgentChatEvent::ToolStart { id, name, summary });
        }
        "tool_execution_end" => {
            let id = extract_str(val, &["toolCallId", "id"])
                .unwrap_or("tool")
                .to_string();
            let name = extract_str(val, &["toolName", "name"])
                .unwrap_or("")
                .to_string();
            let is_error = val.get("isError").and_then(Value::as_bool).unwrap_or(false);
            let preview = extract_content_preview(val.get("result"));
            out.push(AgentChatEvent::ToolEnd {
                id,
                name,
                output_preview: preview,
                is_error,
            });
        }
        "error" => {
            let msg = val
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Agent error");
            out.push(AgentChatEvent::Error(msg.to_string()));
        }
        _ => {}
    }
}

fn parse_generic_json(val: &Value, state: &mut ParserState, out: &mut Vec<AgentChatEvent>) {
    if let Some(txt) = extract_str(val, &["delta", "text", "content", "result"])
        && !txt.is_empty()
    {
        state.emitted_any_text = true;
        out.push(AgentChatEvent::TextDelta(txt.to_string()));
    }
}

fn extract_str<'a>(val: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        if let Some(s) = val.get(*k).and_then(Value::as_str)
            && !s.is_empty()
        {
            return Some(s);
        }
    }
    None
}

fn summarize_tool_input(input: Option<&Value>) -> String {
    let Some(v) = input else {
        return String::new();
    };
    if let Some(s) = v.as_str() {
        return truncate_chars(s, 120);
    }
    if let Some(obj) = v.as_object() {
        for key in [
            "command",
            "cmd",
            "path",
            "file_path",
            "query",
            "pattern",
            "host",
        ] {
            if let Some(s) = obj.get(key).and_then(Value::as_str) {
                return truncate_chars(s, 120);
            }
        }
        if let Ok(compact) = serde_json::to_string(obj)
            && compact != "{}"
        {
            return truncate_chars(&compact, 120);
        }
    }
    String::new()
}

fn extract_content_preview(val: Option<&Value>) -> String {
    let Some(v) = val else {
        return String::new();
    };
    if let Some(s) = v.as_str() {
        return truncate_chars(s.trim(), 220);
    }
    if let Some(arr) = v.as_array() {
        let mut buf = String::new();
        for item in arr {
            if let Some(t) = item.get("text").and_then(Value::as_str) {
                if !buf.is_empty() {
                    buf.push(' ');
                }
                buf.push_str(t.trim());
            }
        }
        return truncate_chars(&buf, 220);
    }
    if let Some(obj) = v.as_object()
        && let Some(content) = obj.get("content")
    {
        return extract_content_preview(Some(content));
    }
    String::new()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let clean = s.replace('\r', "");
    if clean.chars().count() <= max_chars {
        clean
    } else {
        let mut out: String = clean.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_commands_for_all_six_harnesses_with_model_effort_permissions_and_files() {
        let mk = |id: &str, resume: Option<&str>, perm: AgentPermissionMode| AgentChatTurnRequest {
            harness_id: id.into(),
            binary_path: PathBuf::from(id),
            prompt: "check uptime".into(),
            resume_session_id: resume.map(String::from),
            model: Some("opus".into()),
            effort: AgentEffortLevel::High,
            permission_mode: perm,
            attachments: vec![PathBuf::from("/tmp/nginx.conf")],
            cwd: None,
            extra_env: vec![],
            system_context: Some("Active host: prod-1".into()),
            live_context: None,
        };

        let claude_ask = build_turn_command(&mk("claude-code", None, AgentPermissionMode::Ask));
        assert!(claude_ask.args.contains(&"stream-json".to_string()));
        assert!(claude_ask.args.contains(&"--allowedTools".to_string()));
        assert!(claude_ask.args.contains(&"Bash(tvx:*)".to_string()));
        assert!(claude_ask.args.contains(&"--effort".to_string()));
        assert!(claude_ask.args.contains(&"high".to_string()));
        assert_eq!(
            claude_ask
                .args
                .get(claude_ask.args.len() - 2)
                .map(String::as_str),
            Some("--")
        );

        let claude_full = build_turn_command(&mk(
            "claude-code",
            Some("sess-1"),
            AgentPermissionMode::FullAccess,
        ));
        assert!(claude_full.args.contains(&"--resume".to_string()));
        assert!(
            claude_full
                .args
                .contains(&"--dangerously-skip-permissions".to_string())
        );
        assert_eq!(
            claude_full
                .args
                .get(claude_full.args.len() - 2)
                .map(String::as_str),
            Some("--")
        );

        // Session MCP injection must merge `--allowedTools` into one comma-separated value
        // and keep `-- <prompt>` at the end so variadic flags never swallow the prompt.
        let mut ask_with_mcp = claude_ask.args.clone();
        inject_claude_session_mcp_args(
            &mut ask_with_mcp,
            Path::new("/tmp/tvx-mcp.json"),
            AgentPermissionMode::Ask,
        );
        assert_eq!(
            ask_with_mcp
                .iter()
                .filter(|a| a.as_str() == "--allowedTools")
                .count(),
            1
        );
        let allowed_idx = ask_with_mcp
            .iter()
            .position(|a| a == "--allowedTools")
            .unwrap();
        assert_eq!(
            ask_with_mcp[allowed_idx + 1],
            "Bash(tvx:*),mcp__termivex__*"
        );
        assert!(ask_with_mcp.contains(&"--mcp-config".to_string()));
        assert_eq!(
            ask_with_mcp.get(ask_with_mcp.len() - 2).map(String::as_str),
            Some("--")
        );
        assert!(ask_with_mcp.last().unwrap().starts_with("check uptime"));

        let mut full_with_mcp = claude_full.args.clone();
        inject_claude_session_mcp_args(
            &mut full_with_mcp,
            Path::new("/tmp/tvx-mcp.json"),
            AgentPermissionMode::FullAccess,
        );
        assert!(!full_with_mcp.contains(&"--allowedTools".to_string()));
        assert!(full_with_mcp.contains(&"--mcp-config".to_string()));
        assert_eq!(
            full_with_mcp
                .get(full_with_mcp.len() - 2)
                .map(String::as_str),
            Some("--")
        );

        let codex =
            build_turn_command(&mk("codex", Some("thr-9"), AgentPermissionMode::FullAccess));
        assert_eq!(codex.args[0], "exec");
        assert_eq!(codex.args[1], "resume");
        assert!(
            codex
                .args
                .contains(&"--dangerously-bypass-approvals-and-sandbox".to_string())
        );

        let oc = build_turn_command(&mk(
            "opencode",
            Some("oc-2"),
            AgentPermissionMode::AcceptEdits,
        ));
        assert_eq!(oc.args[0], "run");
        assert!(oc.args.contains(&"--auto".to_string()));
        assert!(oc.args.contains(&"-f".to_string()));

        let pi = build_turn_command(&mk("pi", None, AgentPermissionMode::Ask));
        assert!(pi.args.contains(&"opus:high".to_string()));

        let agy = build_turn_command(&mk(
            "antigravity-cli",
            Some("conv-7"),
            AgentPermissionMode::AcceptEdits,
        ));
        assert!(agy.args.contains(&"--conversation".to_string()));
        assert!(agy.args.contains(&"accept-edits".to_string()));
    }

    #[test]
    fn parses_streaming_events_and_token_usage_across_harnesses() {
        let mut st = ParserState::default();
        let evs = parse_harness_line(
            "claude-code",
            r#"{"type":"result","session_id":"c1","usage":{"input_tokens":1200,"cache_read_input_tokens":8800,"output_tokens":450},"modelUsage":{"claude-opus-5-5":{"contextWindow":200000}},"result":"Done"}"#,
            &mut st,
        );
        assert!(evs.contains(&AgentChatEvent::Usage {
            input_tokens: 10_000,
            output_tokens: 450,
            context_window: 200_000,
        }));

        let mut st = ParserState::default();
        let evs = parse_harness_line(
            "codex",
            r#"{"type":"turn.completed","usage":{"input_tokens":500,"cached_input_tokens":200,"output_tokens":100}}"#,
            &mut st,
        );
        assert!(evs.contains(&AgentChatEvent::Usage {
            input_tokens: 700,
            output_tokens: 100,
            context_window: 0,
        }));
    }

    #[test]
    fn parses_live_model_catalogs_from_claude_codex_and_omp() {
        let claude_json = r#"{"type":"control_response","response":{"subtype":"success","request_id":"tvx-models","response":{"models":[{"value":"default","resolvedModel":"claude-opus-5-5","displayName":"Default"},{"value":"opus","resolvedModel":"claude-opus-5-5","displayName":"Opus 5.5","description":"For complex work","supportedEffortLevels":["low","medium","high","max"]},{"value":"sonnet","resolvedModel":"claude-sonnet-5-5","displayName":"Sonnet 5.5","description":"Everyday tasks"}]}}}"#;
        let cm = parse_claude_models_response(claude_json);
        assert_eq!(cm.len(), 2);
        assert_eq!(cm[0].id, "claude-opus-5-5");
        assert_eq!(cm[0].label, "Opus 5.5");
        assert!(cm[0].is_default);
        assert_eq!(cm[0].effort_levels, vec!["low", "medium", "high", "max"]);

        let codex_json = r#"{"id":2,"result":{"data":[{"id":"gpt-6.2-sol","model":"gpt-6.2-sol","displayName":"GPT-6.2-Sol","description":"Fast coding","isDefault":true,"supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"high"}]}]}}"#;
        let xm = parse_codex_models_response(codex_json);
        assert_eq!(xm.len(), 1);
        assert_eq!(xm[0].id, "gpt-6.2-sol");
        assert_eq!(xm[0].label, "GPT-6.2-Sol");
        assert!(xm[0].is_default);

        let omp_json = r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s1","configOptions":[{"id":"model","currentValue":"ollama-cloud/beam","options":[{"value":"ollama-cloud/beam","name":"Beam 1.0","description":"ollama-cloud/beam"}]}]}}"#;
        let om = parse_omp_acp_models_response(omp_json);
        assert_eq!(om.len(), 1);
        assert_eq!(om[0].id, "ollama-cloud/beam");
        assert!(om[0].is_default);
    }

    #[test]
    fn codex_app_server_notifications_map_to_chat_events() {
        let mut st = CodexAppServerState::default();
        let parse = |st: &mut CodexAppServerState, raw: &str| {
            parse_codex_app_server_notification(&serde_json::from_str(raw).unwrap(), st)
        };

        assert!(parse(&mut st, r#"{"method":"turn/started","params":{"threadId":"t1","turn":{"id":"turn-1","items":[],"status":"inProgress"}}}"#).is_empty());
        assert_eq!(st.turn_id.as_deref(), Some("turn-1"));

        let ev = parse(
            &mut st,
            r#"{"method":"item/agentMessage/delta","params":{"delta":"Hel","itemId":"m1","threadId":"t1","turnId":"turn-1"}}"#,
        );
        assert_eq!(ev, vec![AgentChatEvent::TextDelta("Hel".into())]);
        // Completed message already streamed: no duplicate text.
        assert!(parse(&mut st, r#"{"method":"item/completed","params":{"item":{"type":"agentMessage","id":"m1","text":"Hello"},"threadId":"t1","turnId":"turn-1","completedAtMs":1}}"#).is_empty());

        let ev = parse(
            &mut st,
            r#"{"method":"item/started","params":{"item":{"type":"commandExecution","id":"c1","command":"ls -la","status":"inProgress"},"threadId":"t1","turnId":"turn-1","startedAtMs":1}}"#,
        );
        assert_eq!(
            ev,
            vec![AgentChatEvent::ToolStart {
                id: "c1".into(),
                name: "Shell".into(),
                summary: "ls -la".into()
            }]
        );
        let ev = parse(
            &mut st,
            r#"{"method":"item/completed","params":{"item":{"type":"commandExecution","id":"c1","command":"ls -la","status":"failed","exitCode":2,"aggregatedOutput":"nope"},"threadId":"t1","turnId":"turn-1","completedAtMs":2}}"#,
        );
        assert_eq!(
            ev,
            vec![AgentChatEvent::ToolEnd {
                id: "c1".into(),
                name: "Shell".into(),
                output_preview: "nope".into(),
                is_error: true
            }]
        );

        let ev = parse(
            &mut st,
            r#"{"method":"item/started","params":{"item":{"type":"mcpToolCall","id":"x1","server":"termivex","tool":"termivex_hosts","arguments":{},"status":"inProgress"},"threadId":"t1","turnId":"turn-1","startedAtMs":3}}"#,
        );
        assert!(
            matches!(&ev[0], AgentChatEvent::ToolStart { name, .. } if name == "termivex.termivex_hosts")
        );

        // A second, non-streamed agent message is separated from the first.
        let ev = parse(
            &mut st,
            r#"{"method":"item/completed","params":{"item":{"type":"agentMessage","id":"m2","text":"Done."},"threadId":"t1","turnId":"turn-1","completedAtMs":4}}"#,
        );
        assert_eq!(ev, vec![AgentChatEvent::TextDelta("\n\nDone.".into())]);

        let ev = parse(
            &mut st,
            r#"{"method":"thread/tokenUsage/updated","params":{"threadId":"t1","turnId":"turn-1","tokenUsage":{"last":{"inputTokens":1200,"cachedInputTokens":0,"outputTokens":30,"reasoningOutputTokens":0,"totalTokens":1230},"total":{"inputTokens":1200,"cachedInputTokens":0,"outputTokens":30,"reasoningOutputTokens":0,"totalTokens":1230},"modelContextWindow":272000}}}"#,
        );
        assert_eq!(
            ev,
            vec![AgentChatEvent::Usage {
                input_tokens: 1200,
                output_tokens: 30,
                context_window: 272000
            }]
        );

        // Retried errors are not surfaced; final ones are.
        assert!(parse(&mut st, r#"{"method":"error","params":{"error":{"message":"overloaded"},"threadId":"t1","turnId":"turn-1","willRetry":true}}"#).is_empty());
        assert_eq!(st.finished, None);

        let ev = parse(
            &mut st,
            r#"{"method":"turn/completed","params":{"threadId":"t1","turn":{"id":"turn-1","items":[],"status":"failed","error":{"message":"usage limit reached"}}}}"#,
        );
        assert_eq!(
            ev,
            vec![AgentChatEvent::Error("usage limit reached".into())]
        );
        assert_eq!(st.finished, Some(1));

        let mut st2 = CodexAppServerState::default();
        parse(
            &mut st2,
            r#"{"method":"turn/completed","params":{"threadId":"t1","turn":{"id":"turn-2","items":[],"status":"interrupted"}}}"#,
        );
        assert_eq!(st2.finished, Some(130));
    }

    #[test]
    fn codex_approvals_follow_permission_mode() {
        let st = CodexAppServerState::default();
        let cmd: Value = serde_json::from_str(
            r#"{"jsonrpc":"2.0","id":7,"method":"item/commandExecution/requestApproval","params":{"itemId":"c1","threadId":"t","turnId":"u","startedAtMs":1,"command":"rm -rf build","cwd":"/repo","reason":"clean build"}}"#,
        )
        .unwrap();
        let PermissionRoute::Ask(prompt, pending) =
            codex_permission_route(&cmd, AgentPermissionMode::Ask, &st)
        else {
            panic!("Ask mode must prompt for commands");
        };
        assert_eq!(prompt.request_id, "codex:7");
        assert_eq!(prompt.category, PermissionCategory::Command);
        assert!(prompt.detail.starts_with("rm -rf build"));
        assert_eq!(prompt.reason.as_deref(), Some("clean build"));
        let ids: Vec<&str> = prompt.choices.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["accept", "acceptForSession", "decline"]);
        assert_eq!(
            pending.reply_for("acceptForSession")["result"]["decision"],
            "acceptForSession"
        );
        assert_eq!(pending.reply_for("decline")["id"], 7);
        assert_eq!(pending.reply_for("")["result"]["decision"], "cancel");

        // Accept Edits still asks for commands, Full Access auto-accepts.
        assert!(matches!(
            codex_permission_route(&cmd, AgentPermissionMode::AcceptEdits, &st),
            PermissionRoute::Ask(..)
        ));
        let PermissionRoute::Reply(r) =
            codex_permission_route(&cmd, AgentPermissionMode::FullAccess, &st)
        else {
            panic!("Full Access must auto-reply");
        };
        assert_eq!(r["result"]["decision"], "accept");

        // File changes show the paths recorded from `item/started` and are auto-accepted in Accept Edits.
        let mut st = CodexAppServerState::default();
        parse_codex_app_server_notification(
            &serde_json::from_str(r#"{"method":"item/started","params":{"item":{"type":"fileChange","id":"f1","changes":[{"path":"src/a.rs","kind":{"type":"update"},"diff":""}],"status":"inProgress"},"threadId":"t","turnId":"u","startedAtMs":1}}"#).unwrap(),
            &mut st,
        );
        let fc: Value = serde_json::from_str(
            r#"{"id":"r2","method":"item/fileChange/requestApproval","params":{"itemId":"f1","threadId":"t","turnId":"u","startedAtMs":1}}"#,
        )
        .unwrap();
        let PermissionRoute::Ask(prompt, _) =
            codex_permission_route(&fc, AgentPermissionMode::Ask, &st)
        else {
            panic!("Ask mode must prompt for edits");
        };
        assert_eq!(prompt.request_id, "codex:r2");
        assert_eq!(prompt.detail, "src/a.rs");
        let PermissionRoute::Reply(r) =
            codex_permission_route(&fc, AgentPermissionMode::AcceptEdits, &st)
        else {
            panic!("Accept Edits must auto-accept file changes");
        };
        assert_eq!(r["result"]["decision"], "accept");

        // Server resolving a request withdraws the prompt.
        let ev = parse_codex_app_server_notification(
            &serde_json::from_str(
                r#"{"method":"serverRequest/resolved","params":{"requestId":7,"threadId":"t"}}"#,
            )
            .unwrap(),
            &mut st,
        );
        assert_eq!(
            ev,
            vec![AgentChatEvent::PermissionResolved {
                request_id: "codex:7".into()
            }]
        );

        // Unsupported interactive requests never hang the turn.
        let input: Value =
            serde_json::from_str(r#"{"id":9,"method":"item/tool/requestUserInput","params":{}}"#)
                .unwrap();
        let PermissionRoute::Reply(r) =
            codex_permission_route(&input, AgentPermissionMode::Ask, &st)
        else {
            panic!("unsupported request must be answered");
        };
        assert_eq!(r["error"]["code"], -32601);

        assert_eq!(
            codex_policy_for_mode(AgentPermissionMode::Ask),
            ("workspace-write", "untrusted")
        );
        assert_eq!(
            codex_policy_for_mode(AgentPermissionMode::FullAccess),
            ("danger-full-access", "never")
        );
    }

    #[test]
    fn acp_permission_requests_follow_permission_mode() {
        let req: Value = serde_json::from_str(
            r#"{"jsonrpc":"2.0","id":12,"method":"session/request_permission","params":{"sessionId":"s","toolCall":{"toolCallId":"tc1","title":"Write src/main.rs","kind":"edit","locations":[{"path":"/repo/src/main.rs"}]},"options":[{"optionId":"ok-always","name":"Always allow","kind":"allow_always"},{"optionId":"ok","name":"Allow","kind":"allow_once"},{"optionId":"no","name":"Reject","kind":"reject_once"}]}}"#,
        )
        .unwrap();
        let PermissionRoute::Ask(prompt, pending) =
            acp_permission_route(&req, AgentPermissionMode::Ask)
        else {
            panic!("Ask mode must prompt");
        };
        assert_eq!(prompt.request_id, "acp:12");
        assert_eq!(prompt.title, "Write src/main.rs");
        assert_eq!(prompt.category, PermissionCategory::Edit);
        assert_eq!(prompt.detail, "/repo/src/main.rs");
        assert_eq!(prompt.choices.len(), 3);
        assert_eq!(
            pending.reply_for("no")["result"]["outcome"]["optionId"],
            "no"
        );
        assert_eq!(
            pending.reply_for("")["result"]["outcome"]["outcome"],
            "cancelled"
        );

        // Accept Edits auto-picks the allow_once option (never "always") for edits.
        let PermissionRoute::Reply(r) =
            acp_permission_route(&req, AgentPermissionMode::AcceptEdits)
        else {
            panic!("Accept Edits must auto-allow edits");
        };
        assert_eq!(r["result"]["outcome"]["optionId"], "ok");

        let exec: Value = serde_json::from_str(
            r#"{"jsonrpc":"2.0","id":13,"method":"session/request_permission","params":{"sessionId":"s","toolCall":{"toolCallId":"tc2","kind":"execute","rawInput":{"command":["git","push"]}},"options":[{"optionId":"ok","name":"Allow","kind":"allow_once"},{"optionId":"no","name":"Reject","kind":"reject_once"}]}}"#,
        )
        .unwrap();
        let PermissionRoute::Ask(prompt, _) =
            acp_permission_route(&exec, AgentPermissionMode::AcceptEdits)
        else {
            panic!("Accept Edits must still ask for commands");
        };
        assert_eq!(prompt.title, "Run a command");
        assert_eq!(prompt.detail, "git push");
        assert!(matches!(
            acp_permission_route(&exec, AgentPermissionMode::FullAccess),
            PermissionRoute::Reply(_)
        ));
    }

    #[test]
    fn acp_session_load_history_replay_is_not_shown_as_the_new_answer() {
        // Shapes captured from `omp --mode acp` session/load replay (omp 19.4.3).
        let old_answer: Value = serde_json::from_str(
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"10 host, semuanya read-only"}}}}"#,
        )
        .unwrap();
        let old_thought: Value = serde_json::from_str(
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"User wants tvx hosts"}}}}"#,
        )
        .unwrap();
        let commands: Value = serde_json::from_str(
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"compact","description":"Compact"}]}}}"#,
        )
        .unwrap();

        assert!(acp_turn_events(&old_answer, false).is_empty());
        assert!(acp_turn_events(&old_thought, false).is_empty());
        assert!(matches!(
            acp_turn_events(&commands, false).as_slice(),
            [AgentChatEvent::CommandsUpdate(_)]
        ));
        // After our prompt is sent the same chunks are the live answer.
        assert!(matches!(
            acp_turn_events(&old_answer, true).as_slice(),
            [AgentChatEvent::TextDelta(t)] if t.contains("10 host")
        ));
    }

    #[test]
    fn claude_permission_route_handles_mcp_bash_session_and_deny() {
        let req: Value = serde_json::from_str(
            r#"{"type":"control_request","request_id":"req-42","request":{"subtype":"can_use_tool","tool_name":"mcp__cua-driver__list_windows","mcp_server":{"name":"cua-driver","source":"user"},"display_name":"List Windows","input":{"on_screen_only":true},"permission_suggestions":[{"type":"addRules","rules":[{"toolName":"mcp__cua-driver__list_windows"}],"behavior":"allow","destination":"localSettings"}],"server_policy_ask_only":false,"tool_use_id":"toolu_1"}}"#,
        )
        .unwrap();

        let empty = HashSet::new();
        let ClaudePermissionRoute::Ask(prompt, pending) =
            claude_permission_route(&req, AgentPermissionMode::Ask, &empty)
        else {
            panic!("Ask mode must show interactive approval card");
        };
        assert_eq!(prompt.request_id, "claude:req-42");
        assert_eq!(prompt.category, PermissionCategory::Other);
        assert_eq!(prompt.title, "Allow cua-driver: List Windows");
        assert!(prompt.detail.contains("mcp__cua-driver__list_windows"));
        assert!(prompt.detail.contains("on_screen_only"));
        let choice_ids: Vec<&str> = prompt.choices.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            choice_ids,
            vec!["allow_once", "allow_session", "allow_always", "deny"]
        );

        let once = pending.reply_for("allow_once");
        assert_eq!(once["type"], "control_response");
        assert_eq!(once["response"]["request_id"], "req-42");
        assert_eq!(once["response"]["response"]["behavior"], "allow");
        assert_eq!(
            once["response"]["response"]["updatedInput"]["on_screen_only"],
            true
        );

        let session = pending.reply_for("allow_session");
        assert_eq!(
            session["response"]["response"]["updatedPermissions"][0]["destination"],
            "session"
        );

        let always = pending.reply_for("allow_always");
        assert_eq!(
            always["response"]["response"]["updatedPermissions"][0]["destination"],
            "localSettings"
        );

        let deny = pending.reply_for("deny");
        assert_eq!(deny["response"]["response"]["behavior"], "deny");

        // Once allowed for the session, subsequent calls auto-approve.
        let mut allowed = HashSet::new();
        allowed.insert("mcp__cua-driver__list_windows".to_string());
        let ClaudePermissionRoute::Reply(auto) =
            claude_permission_route(&req, AgentPermissionMode::Ask, &allowed)
        else {
            panic!("Session-allowed tool must auto-approve");
        };
        assert_eq!(auto["response"]["response"]["behavior"], "allow");

        // FullAccess also auto-approves.
        assert!(matches!(
            claude_permission_route(&req, AgentPermissionMode::FullAccess, &empty),
            ClaudePermissionRoute::Reply(_)
        ));

        // Bash prompt maps cleanly to Command category.
        let bash_req: Value = serde_json::from_str(
            r#"{"type":"control_request","request_id":"req-99","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"systemctl status nginx","description":"Check nginx service status"}}}"#,
        )
        .unwrap();
        let ClaudePermissionRoute::Ask(bp, _) =
            claude_permission_route(&bash_req, AgentPermissionMode::Ask, &empty)
        else {
            panic!("Bash must ask in Ask mode");
        };
        assert_eq!(bp.category, PermissionCategory::Command);
        assert_eq!(bp.title, "Run shell command");
        assert_eq!(bp.detail, "systemctl status nginx");
        assert_eq!(bp.reason.as_deref(), Some("Check nginx service status"));
    }

    #[test]
    fn claude_stream_json_invocation_uses_stdin_protocol_and_permission_prompt_tool() {
        let req = AgentChatTurnRequest {
            harness_id: "claude-code".into(),
            binary_path: PathBuf::from("claude"),
            prompt: "cek layar aku".into(),
            resume_session_id: None,
            model: Some("opus".into()),
            effort: AgentEffortLevel::High,
            permission_mode: AgentPermissionMode::Ask,
            attachments: vec![],
            cwd: None,
            extra_env: vec![],
            system_context: None,
            live_context: None,
        };
        let (args, prompt) =
            build_claude_stream_json_invocation(&req, Some(Path::new("/tmp/tvx-mcp.json")));
        assert_eq!(prompt, "cek layar aku");
        assert!(!args.contains(&"cek layar aku".to_string()));
        assert!(!args.contains(&"--".to_string()));
        assert!(
            args.windows(2)
                .any(|w| w == ["--input-format", "stream-json"])
        );
        assert!(
            args.windows(2)
                .any(|w| w == ["--output-format", "stream-json"])
        );
        assert!(
            args.windows(2)
                .any(|w| w == ["--permission-prompt-tool", "stdio"])
        );
        assert!(
            args.windows(2)
                .any(|w| w == ["--allowedTools", "Bash(tvx:*),mcp__termivex__*"])
        );
        assert!(
            args.windows(2)
                .any(|w| w == ["--mcp-config", "/tmp/tvx-mcp.json"])
        );
    }

    #[test]
    fn live_context_is_prepended_on_both_fresh_and_resumed_turns() {
        let req = AgentChatTurnRequest {
            harness_id: "claude-code".into(),
            binary_path: PathBuf::from("claude"),
            prompt: "bisa lihat aku sedang buka apa?".into(),
            resume_session_id: Some("sess-prev".into()),
            model: None,
            effort: AgentEffortLevel::Medium,
            permission_mode: AgentPermissionMode::Ask,
            attachments: vec![],
            cwd: None,
            extra_env: vec![],
            system_context: Some("Static system context".into()),
            live_context: Some("Active tab: Akiko (akiko@187.53.137.4:22)".into()),
        };
        let (_args, claude_prompt) = build_claude_stream_json_invocation(&req, None);
        assert!(claude_prompt.contains("<termivex_live_context>"));
        assert!(claude_prompt.contains("Active tab: Akiko"));
        assert!(claude_prompt.ends_with("bisa lihat aku sedang buka apa?"));

        let acp_prompt = build_effective_structured_prompt(&req);
        assert!(acp_prompt.contains("<termivex_live_context>"));
        assert!(acp_prompt.contains("Active tab: Akiko"));
        assert!(!acp_prompt.contains("Static system context"));
    }

    #[test]
    fn dedupes_antigravity_tiered_models_and_resolves_effort_ids() {
        let raw = vec![
            (
                "gemini-4-hydrogen-high".into(),
                "Gemini 4 Hydrogen (High)".into(),
            ),
            (
                "gemini-4-hydrogen-xhigh".into(),
                "Gemini 4 Hydrogen (XHigh)".into(),
            ),
            (
                "gemini-4-hydrogen-medium".into(),
                "Gemini 4 Hydrogen (Medium)".into(),
            ),
            (
                "gemini-4-hydrogen-low".into(),
                "Gemini 4 Hydrogen (Low)".into(),
            ),
            (
                "gemini-4-carbon-medium".into(),
                "Gemini 4 Carbon (Medium)".into(),
            ),
            ("gemini-4-carbon-low".into(), "Gemini 4 Carbon (Low)".into()),
            (
                "gemini-pro-orchestrator-neon".into(),
                "Orchestrator (Neon)".into(),
            ),
        ];
        let deduped = dedupe_antigravity_models(raw);
        assert_eq!(deduped.len(), 3);
        assert_eq!(deduped[0].id, "gemini-4-hydrogen");
        assert_eq!(deduped[0].label, "Gemini 4 Hydrogen");
        assert_eq!(
            deduped[0].effort_levels,
            vec!["low", "medium", "high", "max"]
        );

        assert_eq!(deduped[1].id, "gemini-4-carbon");
        assert_eq!(deduped[1].effort_levels, vec!["low", "medium"]);

        assert_eq!(deduped[2].id, "gemini-pro-orchestrator-neon");
        assert_eq!(deduped[2].label, "Orchestrator (Neon)");
        assert!(deduped[2].effort_levels.is_empty());

        assert_eq!(
            resolve_antigravity_model_id("gemini-4-hydrogen", AgentEffortLevel::Max, &deduped),
            "gemini-4-hydrogen-xhigh"
        );
        assert_eq!(
            resolve_antigravity_model_id("gemini-4-hydrogen", AgentEffortLevel::Medium, &deduped),
            "gemini-4-hydrogen-medium"
        );
        // Model without Max falls back cleanly to a supported tier.
        assert_eq!(
            resolve_antigravity_model_id("gemini-4-carbon", AgentEffortLevel::Max, &deduped),
            "gemini-4-carbon-medium"
        );
        // Single-tier model returns unchanged.
        assert_eq!(
            resolve_antigravity_model_id(
                "gemini-pro-orchestrator-neon",
                AgentEffortLevel::Low,
                &deduped
            ),
            "gemini-pro-orchestrator-neon"
        );
    }
}
