//! Environment hygiene for processes Termivex spawns.
//!
//! When Termivex itself is launched from another agent host's terminal (Orca, Claude Code,
//! …), it inherits that host's per-pane identity: hook ports, tokens, pane/worktree ids.
//! Harnesses that Termivex then runs (chat turns, probes, local PTY shells) would load the
//! host's agent extensions and report *their* activity to it, e.g. an OS notification
//! "termivex / <branch> - OMP finished" branded with the other app. Termivex is not a
//! session of that host, so these variables are dropped at startup.

/// Prefixes of variables that identify a foreign agent host session.
const FOREIGN_HOST_PREFIXES: &[&str] = &["ORCA_"];

/// Exact variables that mark a foreign agent session.
/// `CLAUDECODE` makes `claude` refuse to start as a "nested" session.
const FOREIGN_HOST_VARS: &[&str] = &["CLAUDECODE"];

/// True when `key` belongs to another agent host's session and must not reach Termivex children.
pub fn is_foreign_agent_host_var(key: &str) -> bool {
    FOREIGN_HOST_PREFIXES.iter().any(|p| key.starts_with(p)) || FOREIGN_HOST_VARS.contains(&key)
}

/// Names of foreign agent-host variables present in the current process environment.
pub fn foreign_agent_host_vars() -> Vec<String> {
    std::env::vars_os()
        .filter_map(|(k, _)| k.into_string().ok())
        .filter(|k| is_foreign_agent_host_var(k))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_only_foreign_host_identity() {
        assert!(is_foreign_agent_host_var("ORCA_AGENT_HOOK_PORT"));
        assert!(is_foreign_agent_host_var("ORCA_PANE_KEY"));
        assert!(is_foreign_agent_host_var("CLAUDECODE"));
        // User configuration for the harnesses themselves must survive.
        assert!(!is_foreign_agent_host_var("CLAUDE_CODE_USE_BEDROCK"));
        assert!(!is_foreign_agent_host_var("ANTHROPIC_API_KEY"));
        assert!(!is_foreign_agent_host_var("TVX_AGENT_TOKEN"));
        assert!(!is_foreign_agent_host_var("PATH"));
        assert!(!is_foreign_agent_host_var("ORCAS"));
    }
}
