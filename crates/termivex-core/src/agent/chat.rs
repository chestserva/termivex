//! Multi-harness headless streaming chat engine.
//!
//! Spawns the user's own installed CLI agent harness (`claude`, `codex`, `opencode`,
//! `pi`, `omp`, `agy`, or custom CLI) with Termivex Agent Broker environment variables
//! injected, parses each harness's native NDJSON stream into normalized `AgentChatEvent`s,
//! and supports immediate cancellation (Stop button / global Kill Switch).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone)]
pub struct AgentChatTurnRequest {
    pub harness_id: String,
    pub binary_path: PathBuf,
    pub prompt: String,
    pub resume_session_id: Option<String>,
    pub cwd: Option<PathBuf>,
    pub extra_env: Vec<(String, String)>,
    pub system_context: Option<String>,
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
    Error(String),
    Done {
        exit_code: i32,
    },
}

/// Handle to a running chat turn allowing immediate cancellation.
pub struct RunningChatTurn {
    pub events: mpsc::UnboundedReceiver<AgentChatEvent>,
    cancel_tx: Option<oneshot::Sender<()>>,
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
    ) {
        (self.events, self.cancel_tx)
    }
}

/// Build the exact CLI invocation for a single native-chat turn on any supported harness.
pub fn build_turn_command(req: &AgentChatTurnRequest) -> AgentChatCommandSpec {
    let effective_prompt = match (&req.system_context, &req.resume_session_id) {
        (Some(ctx), None) if !ctx.trim().is_empty() && req.harness_id != "claude-code" => {
            format!(
                "[Termivex Context]\n{}\n\n[User Request]\n{}",
                ctx.trim(),
                req.prompt
            )
        }
        _ => req.prompt.clone(),
    };

    let mut args: Vec<String> = Vec::new();
    match req.harness_id.as_str() {
        "claude-code" => {
            args.push("-p".into());
            args.push("--output-format".into());
            args.push("stream-json".into());
            args.push("--verbose".into());
            args.push("--include-partial-messages".into());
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
            args.push(req.prompt.clone());
        }
        "codex" => {
            args.push("exec".into());
            if let Some(sid) = req.resume_session_id.as_deref().filter(|s| !s.is_empty()) {
                args.push("resume".into());
                args.push(sid.into());
            }
            args.push("--json".into());
            args.push("--skip-git-repo-check".into());
            args.push(effective_prompt);
        }
        "opencode" => {
            args.push("run".into());
            args.push("--format".into());
            args.push("json".into());
            if let Some(sid) = req.resume_session_id.as_deref().filter(|s| !s.is_empty()) {
                args.push("--session".into());
                args.push(sid.into());
            }
            args.push(effective_prompt);
        }
        "pi" | "omp" => {
            args.push("--mode".into());
            args.push("json".into());
            args.push("-p".into());
            args.push(effective_prompt);
        }
        "antigravity-cli" => {
            args.push("-p".into());
            args.push("--output-format".into());
            args.push("stream-json".into());
            if let Some(sid) = req.resume_session_id.as_deref().filter(|s| !s.is_empty()) {
                args.push("--conversation".into());
                args.push(sid.into());
            }
            args.push(effective_prompt);
        }
        _ => {
            // Custom CLI agent fallback: pass prompt directly
            args.push(effective_prompt);
        }
    }

    AgentChatCommandSpec {
        program: req.binary_path.clone(),
        args,
    }
}

/// Spawn a streaming headless chat turn on the Tokio runtime.
pub fn spawn_chat_turn(req: AgentChatTurnRequest) -> RunningChatTurn {
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();

    tokio::spawn(async move {
        let spec = build_turn_command(&req);
        let mut cmd = tokio::process::Command::new(&spec.program);
        cmd.args(&spec.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        if let Some(cwd) = &req.cwd
            && cwd.is_dir()
        {
            cmd.current_dir(cwd);
        }

        // Prepend the binary's parent dir AND Termivex's binary dir (for `tvx`) onto PATH
        let mut path_entries: Vec<PathBuf> = Vec::new();
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            path_entries.push(dir.to_path_buf());
        }
        if let Some(bin_dir) = spec.program.parent()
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
    }
}

#[derive(Debug, Default)]
pub struct ParserState {
    pub emitted_stream_deltas: bool,
    pub emitted_any_text: bool,
    pub last_session_id: Option<String>,
    pub last_model: Option<String>,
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
        // Plain text fallback (custom CLI agents or non-JSON harness messages)
        if !trimmed.starts_with("{\"") {
            state.emitted_any_text = true;
            return vec![AgentChatEvent::TextDelta(format!("{line}\n"))];
        }
        return Vec::new();
    };

    let mut events = Vec::new();

    // Capture session / conversation / thread ID regardless of event type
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
        && state.last_model.as_deref() != Some(model)
    {
        state.last_model = Some(model.to_string());
        events.push(AgentChatEvent::Model(model.to_string()));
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
            // Antigravity CLI stream-json variants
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
    fn builds_commands_for_all_six_harnesses_and_resume() {
        let mk = |id: &str, resume: Option<&str>| AgentChatTurnRequest {
            harness_id: id.into(),
            binary_path: PathBuf::from(id),
            prompt: "check uptime".into(),
            resume_session_id: resume.map(String::from),
            cwd: None,
            extra_env: vec![],
            system_context: Some("Active host: prod-1".into()),
        };

        let claude = build_turn_command(&mk("claude-code", None));
        assert!(claude.args.contains(&"stream-json".to_string()));
        assert!(claude.args.contains(&"--append-system-prompt".to_string()));

        let claude_res = build_turn_command(&mk("claude-code", Some("sess-1")));
        assert!(claude_res.args.contains(&"--resume".to_string()));
        assert!(claude_res.args.contains(&"sess-1".to_string()));

        let codex = build_turn_command(&mk("codex", Some("thr-9")));
        assert_eq!(codex.args[0], "exec");
        assert_eq!(codex.args[1], "resume");
        assert_eq!(codex.args[2], "thr-9");
        assert!(codex.args.contains(&"--json".to_string()));

        let oc = build_turn_command(&mk("opencode", Some("oc-2")));
        assert_eq!(oc.args[0], "run");
        assert!(oc.args.contains(&"--session".to_string()));

        let pi = build_turn_command(&mk("pi", None));
        assert_eq!(pi.args[..3], ["--mode", "json", "-p"]);

        let omp = build_turn_command(&mk("omp", None));
        assert_eq!(omp.args[..3], ["--mode", "json", "-p"]);

        let agy = build_turn_command(&mk("antigravity-cli", Some("conv-7")));
        assert!(agy.args.contains(&"--conversation".to_string()));
        assert!(agy.args.contains(&"conv-7".to_string()));
    }

    #[test]
    fn parses_streaming_events_across_claude_codex_opencode_pi_and_agy() {
        // Claude stream_event + tool_use
        let mut st = ParserState::default();
        let evs = parse_harness_line(
            "claude-code",
            r#"{"type":"stream_event","session_id":"c1","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hello "}}}"#,
            &mut st,
        );
        assert!(evs.contains(&AgentChatEvent::SessionId("c1".into())));
        assert!(evs.contains(&AgentChatEvent::TextDelta("Hello ".into())));

        // Codex JSONL
        let mut st = ParserState::default();
        let evs = parse_harness_line(
            "codex",
            r#"{"type":"thread.started","thread_id":"t-42"}"#,
            &mut st,
        );
        assert_eq!(evs, vec![AgentChatEvent::SessionId("t-42".into())]);
        let evs = parse_harness_line(
            "codex",
            r#"{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"All good"}}"#,
            &mut st,
        );
        assert_eq!(evs, vec![AgentChatEvent::ReplaceText("All good".into())]);

        // OpenCode JSON
        let mut st = ParserState::default();
        let evs = parse_harness_line(
            "opencode",
            r#"{"type":"text","sessionID":"oc-9","part":{"text":"Nginx is active"}}"#,
            &mut st,
        );
        assert!(evs.contains(&AgentChatEvent::SessionId("oc-9".into())));
        assert!(evs.contains(&AgentChatEvent::TextDelta("Nginx is active".into())));

        // Pi / omp JSON
        let mut st = ParserState::default();
        let evs = parse_harness_line(
            "pi",
            r#"{"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"CPU 12%"}}"#,
            &mut st,
        );
        assert_eq!(evs, vec![AgentChatEvent::TextDelta("CPU 12%".into())]);
        let evs = parse_harness_line(
            "omp",
            r#"{"type":"tool_execution_start","toolCallId":"tc1","toolName":"bash","args":{"command":"tvx hosts"}}"#,
            &mut st,
        );
        assert_eq!(
            evs,
            vec![AgentChatEvent::ToolStart {
                id: "tc1".into(),
                name: "bash".into(),
                summary: "tvx hosts".into(),
            }]
        );

        // Antigravity CLI stream-json
        let mut st = ParserState::default();
        let evs = parse_harness_line(
            "antigravity-cli",
            r#"{"type":"message","conversation_id":"agy-5","role":"assistant","delta":"Checking server..."}"#,
            &mut st,
        );
        assert!(evs.contains(&AgentChatEvent::SessionId("agy-5".into())));
        assert!(evs.contains(&AgentChatEvent::TextDelta("Checking server...".into())));
    }
}
