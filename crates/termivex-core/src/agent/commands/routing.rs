//! Submission routing & trigger-token parsing for the shared Slash Command picker.
//!
//! Routing table:
//! - Host command -> `RoutedCommand::Host(action)` (NEVER sent as chat text)
//! - Agent-reported command -> `RoutedCommand::SendText(invoke + args)`
//! - Skill -> `RoutedCommand::SendText(prefixed_skill + args)` (e.g. `/deploy`, `$deploy`, `/skill:deploy`)
//! - Text-driven command -> `RoutedCommand::SendText(original)` (e.g. `/goal ship v1`)
//! - Unknown `/word` -> `RoutedCommand::SendText(original)` (let the harness decide)
//! - `/` not at index 0 -> normal chat message, picker never opens

use crate::agent::commands::{CommandCatalog, HostAction, Invocation, SlashCommand};

/// Active picker query parsed from the composer input when the caret is inside the first token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveSlashQuery {
    pub trigger: char,
    pub query: String,
}

/// Detect whether the slash picker should open for `input` given whether `$` triggers skills.
/// Opens ONLY when `input` starts with `/` (or `$` if `allow_dollar`) and has no whitespace yet
/// (i.e. user is typing the first token).
pub fn parse_active_slash_query(input: &str, allow_dollar: bool) -> Option<ActiveSlashQuery> {
    let mut chars = input.chars();
    let trigger = chars.next()?;
    let valid_trigger = trigger == '/' || (allow_dollar && trigger == '$');
    if !valid_trigger {
        return None;
    }
    let rest = &input[trigger.len_utf8()..];
    if rest.chars().any(char::is_whitespace) {
        return None;
    }
    Some(ActiveSlashQuery {
        trigger,
        query: rest.to_string(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutedCommand {
    Host(HostAction),
    SendText(String),
}

/// Apply an optional user-supplied argument to a HostAction when applicable.
pub fn bind_host_action_args(action: &HostAction, args: &str) -> HostAction {
    let trimmed = args.trim();
    let arg_opt = if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    };
    match action {
        HostAction::ModelPicker(_) => HostAction::ModelPicker(arg_opt),
        HostAction::SetEffort(_) => HostAction::SetEffort(arg_opt),
        HostAction::SetPlanMode(_) => HostAction::SetPlanMode(arg_opt),
        other => other.clone(),
    }
}

/// Route a submitted composer string against the active harness's `CommandCatalog`.
pub fn route_submitted_input(input: &str, catalog: &CommandCatalog) -> RoutedCommand {
    let trimmed = input.trim();
    let Some(trigger) = trimmed.chars().next() else {
        return RoutedCommand::SendText(String::new());
    };
    if trigger != '/' && trigger != '$' {
        return RoutedCommand::SendText(trimmed.to_string());
    }

    let after_trigger = &trimmed[trigger.len_utf8()..];
    let (token, args) = match after_trigger.find(char::is_whitespace) {
        Some(pos) => (&after_trigger[..pos], after_trigger[pos..].trim()),
        None => (after_trigger, ""),
    };
    if token.is_empty() {
        return RoutedCommand::SendText(trimmed.to_string());
    }

    let matched = catalog
        .commands
        .iter()
        .find(|c| c.trigger == trigger && c.name.eq_ignore_ascii_case(token));

    match matched {
        Some(cmd) => route_picked_command(cmd, args),
        None => RoutedCommand::SendText(trimmed.to_string()),
    }
}

/// Route an explicitly picked command item (from Enter/Click in the picker) with optional args.
pub fn route_picked_command(cmd: &SlashCommand, args: &str) -> RoutedCommand {
    match &cmd.invoke {
        Invocation::Host(action) => RoutedCommand::Host(bind_host_action_args(action, args)),
        Invocation::Text(template) => {
            let args_clean = args.trim();
            if args_clean.is_empty() {
                RoutedCommand::SendText(template.clone())
            } else {
                RoutedCommand::SendText(format!("{template} {args_clean}"))
            }
        }
    }
}
