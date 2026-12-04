//! Pluggable per-transport command catalog sources (`CommandCatalogSource`):
//! - `ClaudeStreamJsonSource`: `control_request: initialize` + live `system/init` & `commands_changed`
//! - `AcpSource` + `AcpDialect`: generic ACP `available_commands_update` (omp, opencode, agy, goose, kimi, cursor, etc.)
//! - `PiRpcSource`: `pi --mode rpc` `get_commands` (`data.commands[]`, preserving `skill:` prefix)
//! - `CodexAppServerSource`: `codex app-server` `skills/list` (`result.data[].skills[]` -> `$name`)
//! - `NoSource`: custom CLI agents

use crate::agent::commands::{CommandOwner, Invocation, SlashCommand, sanitize_command};
use serde_json::Value;
use std::collections::HashMap;

/// Pluggable parser/observer for a transport's command catalog messages.
pub trait CommandCatalogSource: Send + Sync {
    /// Parse a single stdout NDJSON line; return `Some(commands)` when a catalog update arrived.
    fn observe_line(&mut self, line: &str) -> Option<Vec<SlashCommand>>;

    /// Parse multi-line stdout captured during an at-rest probe.
    fn parse_probe_output(&mut self, stdout: &str) -> Vec<SlashCommand> {
        let mut latest: Vec<SlashCommand> = Vec::new();
        for line in stdout.lines() {
            if let Some(cmds) = self.observe_line(line) {
                latest = cmds;
            }
        }
        latest
    }
}

// ---------------------------------------------------------------------------
// A. Claude Code (stream-json: control initialize + system/init / commands_changed)
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct ClaudeStreamJsonSource {
    descriptors: HashMap<String, SlashCommand>,
    ordered_names: Vec<String>,
}

impl ClaudeStreamJsonSource {
    pub fn new() -> Self {
        Self::default()
    }

    fn normalize_claude_name(&self, raw: &str) -> String {
        let clean = raw.trim().trim_start_matches('/');
        if let Some(bare) = clean.strip_prefix("anthropic-skills:")
            && self.descriptors.contains_key(&bare.to_ascii_lowercase())
        {
            return bare.to_string();
        }
        clean.to_string()
    }

    fn snapshot(&self) -> Vec<SlashCommand> {
        self.ordered_names
            .iter()
            .filter_map(|k| self.descriptors.get(k).cloned())
            .collect()
    }
}

impl CommandCatalogSource for ClaudeStreamJsonSource {
    fn observe_line(&mut self, line: &str) -> Option<Vec<SlashCommand>> {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            return None;
        }
        let v: Value = serde_json::from_str(trimmed).ok()?;
        let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("");

        // 1. At-rest `control_response` for `initialize`
        if kind == "control_response" {
            let cmds_arr = v
                .pointer("/response/response/commands")
                .or_else(|| v.pointer("/response/commands"))
                .and_then(|c| c.as_array())?;

            self.descriptors.clear();
            self.ordered_names.clear();
            for item in cmds_arr {
                let raw_name = item.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let name = raw_name.trim().trim_start_matches('/').to_string();
                if name.is_empty() {
                    continue;
                }
                let mut desc = item
                    .get("description")
                    .and_then(|d| d.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if let Some(ending) = item.get("descriptionEnding").and_then(|e| e.as_str())
                    && !ending.is_empty()
                    && desc.ends_with(ending)
                {
                    desc = desc[..desc.len() - ending.len()].trim().to_string();
                }
                let hint = item
                    .get("argumentHint")
                    .or_else(|| item.get("argument_hint"))
                    .and_then(|h| h.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let builtin = item
                    .get("builtin")
                    .and_then(|b| b.as_bool())
                    .unwrap_or(false);
                let owner = if builtin {
                    CommandOwner::Agent
                } else {
                    CommandOwner::Skill
                };
                if let Some(cmd) = sanitize_command(SlashCommand {
                    name: name.clone(),
                    trigger: '/',
                    description: (!desc.is_empty()).then_some(desc),
                    argument_hint: hint,
                    owner,
                    builtin,
                    invoke: Invocation::Text(format!("/{name}")),
                }) {
                    let key = cmd.name.to_ascii_lowercase();
                    if !self.descriptors.contains_key(&key) {
                        self.ordered_names.push(key.clone());
                    }
                    self.descriptors.insert(key, cmd);
                }
            }
            return Some(self.snapshot());
        }

        // 2. Live `system` messages with subtype `init` or `commands_changed`
        if kind == "system" {
            let sub = v.get("subtype").and_then(|s| s.as_str()).unwrap_or("");
            if sub != "init" && sub != "commands_changed" {
                return None;
            }
            let slash_arr = v.get("slash_commands").and_then(|a| a.as_array());
            let skills_arr = v.get("skills").and_then(|a| a.as_array());
            if slash_arr.is_none() && skills_arr.is_none() {
                return None;
            }

            let mut updated = false;
            if let Some(arr) = slash_arr {
                for entry in arr {
                    let Some(raw) = entry.as_str() else {
                        continue;
                    };
                    let name = self.normalize_claude_name(raw);
                    let key = name.to_ascii_lowercase();
                    if !self.descriptors.contains_key(&key)
                        && let Some(cmd) = sanitize_command(SlashCommand {
                            name: name.clone(),
                            trigger: '/',
                            description: None,
                            argument_hint: None,
                            owner: CommandOwner::Agent,
                            builtin: true,
                            invoke: Invocation::Text(format!("/{name}")),
                        })
                    {
                        self.ordered_names.push(key.clone());
                        self.descriptors.insert(key, cmd);
                        updated = true;
                    }
                }
            }
            if let Some(arr) = skills_arr {
                for entry in arr {
                    let Some(raw) = entry.as_str() else {
                        continue;
                    };
                    let name = self.normalize_claude_name(raw);
                    let key = name.to_ascii_lowercase();
                    if !self.descriptors.contains_key(&key)
                        && let Some(cmd) = sanitize_command(SlashCommand {
                            name: name.clone(),
                            trigger: '/',
                            description: None,
                            argument_hint: None,
                            owner: CommandOwner::Skill,
                            builtin: false,
                            invoke: Invocation::Text(format!("/{name}")),
                        })
                    {
                        self.ordered_names.push(key.clone());
                        self.descriptors.insert(key, cmd);
                        updated = true;
                    }
                }
            }
            if updated || !self.ordered_names.is_empty() {
                return Some(self.snapshot());
            }
        }

        None
    }
}

// ---------------------------------------------------------------------------
// B. Generic ACP (`available_commands_update`) + lightweight per-agent dialect
// ---------------------------------------------------------------------------

/// Lightweight per-agent normalization & filtering hook for ACP harnesses.
#[derive(Debug, Clone)]
pub struct AcpDialect {
    pub harness_id: String,
}

impl AcpDialect {
    pub fn for_harness(harness_id: impl Into<String>) -> Self {
        Self {
            harness_id: harness_id.into(),
        }
    }

    /// Normalize a raw ACP command name & decide whether to keep it.
    pub fn normalize(&self, raw_name: &str) -> Option<String> {
        let name = raw_name.trim().trim_start_matches('/');
        if name.is_empty() {
            return None;
        }
        // Dialect-specific filtering can be added here while keeping every dialect tiny
        Some(name.to_string())
    }
}

#[derive(Debug, Clone)]
pub struct AcpSource {
    dialect: AcpDialect,
}

impl AcpSource {
    pub fn new(harness_id: impl Into<String>) -> Self {
        Self {
            dialect: AcpDialect::for_harness(harness_id),
        }
    }
}

impl CommandCatalogSource for AcpSource {
    fn observe_line(&mut self, line: &str) -> Option<Vec<SlashCommand>> {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            return None;
        }
        let v: Value = serde_json::from_str(trimmed).ok()?;

        // Standard ACP envelope: `params.update.sessionUpdate == "available_commands_update"`
        // Also tolerate flat `params.sessionUpdate` in case an agent dialect flattens it.
        let update_obj = v
            .pointer("/params/update")
            .or_else(|| v.pointer("/params"))?;
        let update_kind = update_obj
            .get("sessionUpdate")
            .and_then(|s| s.as_str())
            .unwrap_or("");
        if update_kind != "available_commands_update" {
            return None;
        }

        let arr = update_obj
            .get("availableCommands")
            .and_then(|c| c.as_array())?;

        // Every `available_commands_update` replaces the previous list
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            let Some(raw_name) = item.get("name").and_then(|n| n.as_str()) else {
                continue;
            };
            let Some(name) = self.dialect.normalize(raw_name) else {
                continue;
            };
            let desc = item
                .get("description")
                .and_then(|d| d.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let hint = item
                .pointer("/input/hint")
                .and_then(|h| h.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            if let Some(cmd) = sanitize_command(SlashCommand {
                name: name.clone(),
                trigger: '/',
                description: desc,
                argument_hint: hint,
                owner: CommandOwner::Agent,
                builtin: true,
                invoke: Invocation::Text(format!("/{name}")),
            }) {
                out.push(cmd);
            }
        }
        Some(out)
    }
}

// ---------------------------------------------------------------------------
// C. Pi (`pi --mode rpc` -> `get_commands`)
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct PiRpcSource;

impl CommandCatalogSource for PiRpcSource {
    fn observe_line(&mut self, line: &str) -> Option<Vec<SlashCommand>> {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            return None;
        }
        let v: Value = serde_json::from_str(trimmed).ok()?;
        let is_get_commands = v
            .get("command")
            .and_then(|c| c.as_str())
            .is_some_and(|c| c == "get_commands");
        let cmds_arr = if is_get_commands {
            v.pointer("/data/commands")
                .or_else(|| v.get("commands"))
                .and_then(|a| a.as_array())?
        } else {
            // Also accept bare `{ "commands": [...] }` test shapes
            v.get("commands").and_then(|a| a.as_array())?
        };

        let mut out = Vec::with_capacity(cmds_arr.len());
        for item in cmds_arr {
            let Some(raw_name) = item.get("name").and_then(|n| n.as_str()) else {
                continue;
            };
            let clean = raw_name.trim().trim_start_matches('/');
            if clean.is_empty() {
                continue;
            }
            let source_kind = item.get("source").and_then(|s| s.as_str()).unwrap_or("");
            let is_skill = source_kind.eq_ignore_ascii_case("skill") || clean.starts_with("skill:");
            // Real Pi v1.8.0 already prefixes skill names as `skill:<name>`; avoid double prefixing!
            let name = if is_skill && !clean.starts_with("skill:") {
                format!("skill:{clean}")
            } else {
                clean.to_string()
            };
            let desc = item
                .get("description")
                .and_then(|d| d.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            if let Some(cmd) = sanitize_command(SlashCommand {
                name: name.clone(),
                trigger: '/',
                description: desc,
                argument_hint: None,
                owner: if is_skill {
                    CommandOwner::Skill
                } else {
                    CommandOwner::Agent
                },
                builtin: !is_skill,
                invoke: Invocation::Text(format!("/{name}")),
            }) {
                out.push(cmd);
            }
        }
        Some(out)
    }
}

// ---------------------------------------------------------------------------
// D. Codex (`codex app-server` -> `skills/list` -> `$name`)
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct CodexAppServerSource;

impl CommandCatalogSource for CodexAppServerSource {
    fn observe_line(&mut self, line: &str) -> Option<Vec<SlashCommand>> {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            return None;
        }
        let v: Value = serde_json::from_str(trimmed).ok()?;
        let data = v.pointer("/result/data").and_then(|d| d.as_array())?;

        let mut out = Vec::new();
        for bucket in data {
            let Some(skills_arr) = bucket.get("skills").and_then(|s| s.as_array()) else {
                continue;
            };
            for item in skills_arr {
                let Some(raw_name) = item.get("name").and_then(|n| n.as_str()) else {
                    continue;
                };
                let name = raw_name.trim().trim_start_matches(['$', '/']).to_string();
                if name.is_empty() {
                    continue;
                }
                let desc = item
                    .get("description")
                    .and_then(|d| d.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                if let Some(cmd) = sanitize_command(SlashCommand {
                    name: name.clone(),
                    trigger: '$',
                    description: desc,
                    argument_hint: None,
                    owner: CommandOwner::Skill,
                    builtin: false,
                    invoke: Invocation::Text(format!("${name}")),
                }) {
                    out.push(cmd);
                }
            }
        }
        if out.is_empty() { None } else { Some(out) }
    }
}

// ---------------------------------------------------------------------------
// E. NoSource (custom CLI agents)
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct NoSource;

impl CommandCatalogSource for NoSource {
    fn observe_line(&mut self, _line: &str) -> Option<Vec<SlashCommand>> {
        None
    }
}

/// Construct the appropriate `CommandCatalogSource` for a manifest `source` string.
pub fn source_for_profile(harness_id: &str, source_name: &str) -> Box<dyn CommandCatalogSource> {
    match source_name {
        "claude-initialize" => Box::new(ClaudeStreamJsonSource::new()),
        "acp" => Box::new(AcpSource::new(harness_id)),
        "pi-rpc" => Box::new(PiRpcSource),
        "codex-app-server" => Box::new(CodexAppServerSource),
        _ => Box::new(NoSource),
    }
}
