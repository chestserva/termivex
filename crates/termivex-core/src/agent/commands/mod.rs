//! Universal Slash Command catalog, per-transport discovery sources, skill folder scanner,
//! bounded/orphan-safe probing, and submission routing for all Termivex AI agent harnesses.
//!
//! Architecture follows a single shared catalog + pluggable sources + data-driven profiles
//! (`agents/harnesses.toml` `[harnesses.commands]`), inspired by Orca's native-chat command
//! catalog (MIT license, `github.com/stablyai/orca`).

pub mod mcp;
pub mod probe;
pub mod routing;
pub mod skills;
pub mod sources;

use crate::agent::manifest::CommandProfile;
use crate::fuzzy::fuzzy_score;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_CATALOG_ENTRIES: usize = 1_024;
pub const MAX_NAME_LEN: usize = 200;
pub const MAX_DESCRIPTION_LEN: usize = 200;
pub const MAX_HINT_LEN: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandOwner {
    Host,
    Agent,
    Skill,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostAction {
    NewChat,
    ClearChat,
    ModelPicker(Option<String>),
    SetEffort(Option<String>),
    SetPlanMode(Option<String>),
    OpenMcpPanel,
    StopTurn,
    ShowHosts,
    OpenAccess,
    OpenAudit,
    KillSwitch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Invocation {
    /// Handled directly by Termivex UI/broker; never sent as chat text.
    Host(HostAction),
    /// Sent as the user message text (e.g. `"/review"`, `"$deploy"`, `"/skill:foo"`).
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlashCommand {
    /// Command name as displayed, without leading trigger (`/` or `$`).
    pub name: String,
    /// Trigger character (`'/'` or `'$'`).
    pub trigger: char,
    pub description: Option<String>,
    pub argument_hint: Option<String>,
    pub owner: CommandOwner,
    pub builtin: bool,
    pub invoke: Invocation,
}

impl SlashCommand {
    /// Full display token including leading trigger (e.g. `"/review"`, `"$deploy"`, `"/skill:foo"`).
    pub fn display_token(&self) -> String {
        format!("{}{}", self.trigger, self.name)
    }
}

#[derive(Debug, Clone, Default)]
pub struct CommandCatalog {
    pub harness_id: String,
    pub skill_prefix: char,
    pub commands: Vec<SlashCommand>,
    pub loading: bool,
    pub fingerprint: String,
}

impl CommandCatalog {
    pub fn empty(harness_id: impl Into<String>, skill_prefix: char) -> Self {
        Self {
            harness_id: harness_id.into(),
            skill_prefix,
            commands: Vec::new(),
            loading: false,
            fingerprint: String::new(),
        }
    }

    /// Filter commands for a typed token (prefix matches first, then fuzzy on name + description).
    pub fn filter(&self, trigger: char, query: &str) -> Vec<&SlashCommand> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return self
                .commands
                .iter()
                .filter(|c| c.trigger == trigger)
                .collect();
        }

        let mut prefix_hits: Vec<(usize, &SlashCommand)> = Vec::new();
        let mut fuzzy_hits: Vec<(i64, usize, &SlashCommand)> = Vec::new();

        for (idx, cmd) in self.commands.iter().enumerate() {
            if cmd.trigger != trigger {
                continue;
            }
            let name_lc = cmd.name.to_ascii_lowercase();
            if name_lc.starts_with(&q) {
                prefix_hits.push((idx, cmd));
                continue;
            }
            let name_score = fuzzy_score(&q, &cmd.name);
            let desc_score = cmd
                .description
                .as_deref()
                .and_then(|d| fuzzy_score(&q, d))
                .map(|s| s / 2);
            let best = match (name_score, desc_score) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            };
            if let Some(score) = best {
                fuzzy_hits.push((score, idx, cmd));
            }
        }

        fuzzy_hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

        let mut out: Vec<&SlashCommand> = Vec::with_capacity(prefix_hits.len() + fuzzy_hits.len());
        for (_, cmd) in prefix_hits {
            out.push(cmd);
        }
        for (_, _, cmd) in fuzzy_hits {
            out.push(cmd);
        }
        out
    }
}

/// Safely truncate a string to at most `max_chars` Unicode scalar values.
pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        trimmed.chars().take(max_chars).collect()
    }
}

/// Sanitize a single command according to defensive limits (no whitespace in name, bounded lengths).
pub fn sanitize_command(mut cmd: SlashCommand) -> Option<SlashCommand> {
    let clean_name = cmd.name.trim().trim_start_matches(['/', '$']);
    if clean_name.is_empty()
        || clean_name.chars().count() > MAX_NAME_LEN
        || clean_name.chars().any(char::is_whitespace)
    {
        return None;
    }
    cmd.name = clean_name.to_string();
    cmd.description = cmd
        .description
        .map(|d| truncate_chars(&d, MAX_DESCRIPTION_LEN))
        .filter(|d| !d.is_empty());
    cmd.argument_hint = cmd
        .argument_hint
        .map(|h| truncate_chars(&h, MAX_HINT_LEN))
        .filter(|h| !h.is_empty());
    Some(cmd)
}

/// Build the fixed-order host-owned commands supported by this harness profile.
pub fn build_host_commands(profile: &CommandProfile) -> Vec<SlashCommand> {
    let supported: HashSet<&str> = profile.host_commands.iter().map(String::as_str).collect();
    let specs: &[(&str, &str, Option<&str>, HostAction)] = &[
        (
            "hosts",
            "List SSH hosts granted agent access in Termivex Vault",
            None,
            HostAction::ShowHosts,
        ),
        (
            "access",
            "Open Termivex Agent Host Permissions settings",
            None,
            HostAction::OpenAccess,
        ),
        (
            "audit",
            "Open the Termivex Agent Sessions & Audit Log",
            None,
            HostAction::OpenAudit,
        ),
        (
            "kill",
            "Trigger Emergency Kill Switch (revoke tokens & stop running agents)",
            None,
            HostAction::KillSwitch,
        ),
        (
            "new",
            "Start a new chat conversation",
            None,
            HostAction::NewChat,
        ),
        (
            "clear",
            "Clear the current chat and start a fresh session",
            None,
            HostAction::ClearChat,
        ),
        (
            "model",
            "Switch model or open the Model & Effort picker",
            Some("[model-id]"),
            HostAction::ModelPicker(None),
        ),
        (
            "effort",
            "Set reasoning effort (low, med, high, max)",
            Some("<low|med|high|max>"),
            HostAction::SetEffort(None),
        ),
        (
            "plan",
            "Switch permission mode (ask, accept-edits, full-access)",
            Some("[ask|accept-edits|full]"),
            HostAction::SetPlanMode(None),
        ),
        (
            "mcp",
            "Inspect and toggle connected MCP servers",
            None,
            HostAction::OpenMcpPanel,
        ),
        (
            "stop",
            "Stop the currently running agent turn",
            None,
            HostAction::StopTurn,
        ),
    ];

    let mut out = Vec::new();
    for (name, desc, hint, action) in specs {
        if supported.contains(*name) {
            out.push(SlashCommand {
                name: (*name).to_string(),
                trigger: '/',
                description: Some((*desc).to_string()),
                argument_hint: hint.map(ToString::to_string),
                owner: CommandOwner::Host,
                builtin: true,
                invoke: Invocation::Host(action.clone()),
            });
        }
    }
    out
}

/// Build text-driven prose commands declared in the harness profile (e.g. Codex `/goal`).
pub fn build_text_driven_commands(profile: &CommandProfile) -> Vec<SlashCommand> {
    profile
        .text_driven_commands
        .iter()
        .filter_map(|raw| {
            let name = raw.trim().trim_start_matches('/');
            if name.is_empty() {
                return None;
            }
            let desc = match name {
                "goal" => "Work iteratively until the goal is achieved",
                _ => "Prompt directive understood by the agent",
            };
            sanitize_command(SlashCommand {
                name: name.to_string(),
                trigger: '/',
                description: Some(desc.to_string()),
                argument_hint: Some("<goal>".to_string()),
                owner: CommandOwner::Agent,
                builtin: true,
                invoke: Invocation::Text(format!("/{name}")),
            })
        })
        .collect()
}

/// Merge host-owned commands, agent-reported commands, and scanned skills according to the
/// harness profile rules and defensive limits.
pub fn merge_catalog(
    harness_id: &str,
    profile: &CommandProfile,
    agent_reported: Vec<SlashCommand>,
    scanned_skills: Vec<skills::ScannedSkill>,
    fingerprint: String,
) -> CommandCatalog {
    let skill_trigger = profile.skill_prefix.chars().next().unwrap_or('/');
    let mut commands: Vec<SlashCommand> = Vec::new();
    let mut seen: HashSet<(char, String)> = HashSet::new();

    let mut push_unique = |cmd: SlashCommand| {
        if commands.len() >= MAX_CATALOG_ENTRIES {
            return;
        }
        if let Some(clean) = sanitize_command(cmd) {
            let key = (clean.trigger, clean.name.to_ascii_lowercase());
            if seen.insert(key) {
                commands.push(clean);
            }
        }
    };

    // 1. Host-owned commands first (fixed order)
    for host_cmd in build_host_commands(profile) {
        push_unique(host_cmd);
    }

    // 2. Text-driven commands (e.g. Codex `/goal`)
    for td_cmd in build_text_driven_commands(profile) {
        push_unique(td_cmd);
    }

    // 3. Agent-reported commands (drop collisions with Host)
    let had_agent_catalog = !agent_reported.is_empty();
    for agent_cmd in agent_reported {
        push_unique(agent_cmd);
    }

    // 4. Scanned skills (only if allowed by profile)
    let include_skills =
        !profile.disables_scanned_skills && (profile.keep_scanned_skills || !had_agent_catalog);
    if include_skills {
        for sk in scanned_skills {
            let prefixed_name = if !profile.skill_name_prefix.is_empty()
                && !sk.name.starts_with(&profile.skill_name_prefix)
            {
                format!("{}{}", profile.skill_name_prefix, sk.name)
            } else {
                sk.name.clone()
            };
            let invoke_text = format!("{skill_trigger}{prefixed_name}");
            push_unique(SlashCommand {
                name: prefixed_name,
                trigger: skill_trigger,
                description: sk.description,
                argument_hint: None,
                owner: CommandOwner::Skill,
                builtin: false,
                invoke: Invocation::Text(invoke_text),
            });
        }
    }

    CommandCatalog {
        harness_id: harness_id.to_string(),
        skill_prefix: skill_trigger,
        commands,
        loading: false,
        fingerprint,
    }
}
