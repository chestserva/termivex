//! OpenSSH client configuration (`~/.ssh/config`) parser with full `Include`,
//! wildcard inheritance (first-match-wins), negation (`!pattern`), quoting,
//! comments, `ProxyJump`, `ProxyCommand`, and `IdentityFile` support.

use crate::error::AppResult;
use crate::importer::{ImportCandidate, ImportSkipped, ParsedSource};
use crate::pty_manager::SshConfigHost;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const MAX_INCLUDE_DEPTH: usize = 16;

#[derive(Debug, Clone, Default)]
struct HostRule {
    patterns: Vec<String>,
    hostname: Option<String>,
    user: Option<String>,
    port: Option<u16>,
    identity_file: Option<String>,
    proxy_jump: Option<String>,
    proxy_command: Option<String>,
    source_path: String,
}

#[derive(Debug, Clone)]
pub struct ResolvedSshConfigHost {
    pub alias: String,
    pub hostname: String,
    pub user: Option<String>,
    pub port: u16,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
    pub proxy_command: Option<String>,
    pub is_cloudflare: bool,
    pub config_path: String,
}

/// Parse a user's default `~/.ssh/config` into `SshConfigHost` entries for the Hosts view.
pub fn parse_user_ssh_config_hosts() -> AppResult<Vec<SshConfigHost>> {
    let Some(config_path) = default_ssh_config_path() else {
        return Ok(Vec::new());
    };
    if !config_path.exists() {
        return Ok(Vec::new());
    }
    let ssh_dir = config_path.parent().map(Path::to_path_buf);
    let (resolved, _) = parse_ssh_config_file(&config_path, ssh_dir.as_deref())?;
    Ok(resolved
        .into_iter()
        .map(|h| SshConfigHost {
            alias: h.alias,
            hostname: h.hostname,
            user: h.user,
            port: h.port,
            identity_file: h.identity_file,
            proxy_command: h.proxy_command,
            is_cloudflare: h.is_cloudflare,
            config_path: h.config_path,
        })
        .collect())
}

pub fn default_ssh_config_path() -> Option<PathBuf> {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()
        .filter(|s| !s.is_empty())?;
    Some(PathBuf::from(home).join(".ssh").join("config"))
}

/// Parse an OpenSSH config file (following `Include` directives) into unified import candidates.
pub fn parse_for_import(path: &Path) -> AppResult<ParsedSource> {
    let base_ssh_dir = default_ssh_config_path()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .or_else(|| path.parent().map(Path::to_path_buf));

    let (resolved, mut skipped) = parse_ssh_config_file(path, base_ssh_dir.as_deref())?;
    let default_user = current_os_user();
    let mut warnings = Vec::new();

    let candidates = resolved
        .into_iter()
        .map(|h| {
            let mut tags = vec!["ssh-config".to_string()];
            if h.is_cloudflare {
                tags.push("cloudflare".to_string());
            }
            let key_warning = h
                .identity_file
                .as_deref()
                .and_then(inspect_key_path_warning);
            if let Some(ref w) = key_warning {
                warnings.push(format!("{}: {w}", h.alias));
            }
            ImportCandidate {
                source_id: format!("sshcfg:{}", h.alias),
                label: h.alias,
                address: h.hostname,
                port: h.port,
                username: h.user.unwrap_or_else(|| default_user.clone()),
                group_name: None,
                tags,
                identity_file_path: h.identity_file,
                proxy_jump: h.proxy_jump,
                proxy_command: h.proxy_command,
                password: None,
                key_warning,
            }
        })
        .collect();

    // Sort skipped deterministically only if needed; preserve discovery order
    skipped.dedup_by(|a, b| a.label == b.label && a.reason == b.reason);

    Ok(ParsedSource {
        candidates,
        skipped,
        warnings,
    })
}

pub fn parse_ssh_config_file(
    path: &Path,
    base_ssh_dir: Option<&Path>,
) -> AppResult<(Vec<ResolvedSshConfigHost>, Vec<ImportSkipped>)> {
    let mut rules = Vec::new();
    let mut skipped = Vec::new();
    let mut visited = HashSet::new();
    collect_rules_from_file(
        path,
        base_ssh_dir,
        0,
        &mut visited,
        &mut rules,
        &mut skipped,
    )?;
    Ok((resolve_rules(&rules), skipped))
}

/// Pure string parser (no filesystem `Include` expansion) for fast fixture testing.
pub fn parse_ssh_config_str(
    content: &str,
    source_path: &str,
) -> (Vec<ResolvedSshConfigHost>, Vec<ImportSkipped>) {
    let mut rules = Vec::new();
    let mut skipped = Vec::new();
    let mut visited = HashSet::new();
    collect_rules_from_str(
        content,
        Path::new(source_path),
        None,
        0,
        &mut visited,
        &mut rules,
        &mut skipped,
        false,
    );
    (resolve_rules(&rules), skipped)
}

fn collect_rules_from_file(
    path: &Path,
    base_ssh_dir: Option<&Path>,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    rules: &mut Vec<HostRule>,
    skipped: &mut Vec<ImportSkipped>,
) -> AppResult<()> {
    if depth > MAX_INCLUDE_DEPTH {
        return Ok(());
    }
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canonical) {
        return Ok(());
    }
    let content = std::fs::read_to_string(path)?;
    collect_rules_from_str(
        &content,
        path,
        base_ssh_dir,
        depth,
        visited,
        rules,
        skipped,
        true,
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn collect_rules_from_str(
    content: &str,
    current_file: &Path,
    base_ssh_dir: Option<&Path>,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    rules: &mut Vec<HostRule>,
    skipped: &mut Vec<ImportSkipped>,
    follow_includes: bool,
) {
    let source_path = current_file.to_string_lossy().to_string();
    let mut current: Option<HostRule> = None;
    let mut in_match_block = false;

    for raw_line in content.lines() {
        let stripped = strip_inline_comment(raw_line);
        let line = stripped.trim();
        if line.is_empty() {
            continue;
        }
        let Some((key, val)) = split_directive(line) else {
            continue;
        };

        match key.as_str() {
            "include" => {
                if let Some(prev) = current.take() {
                    rules.push(prev);
                }
                in_match_block = false;
                if follow_includes && depth < MAX_INCLUDE_DEPTH {
                    let tokens = split_args(val);
                    for pattern in tokens {
                        for inc_path in expand_include_paths(&pattern, current_file, base_ssh_dir) {
                            let _ = collect_rules_from_file(
                                &inc_path,
                                base_ssh_dir,
                                depth + 1,
                                visited,
                                rules,
                                skipped,
                            );
                        }
                    }
                }
            }
            "match" => {
                if let Some(prev) = current.take() {
                    rules.push(prev);
                }
                in_match_block = true;
                skipped.push(ImportSkipped {
                    label: format!("Match {val}"),
                    reason: "Conditional Match blocks are not imported as standalone hosts".into(),
                });
            }
            "host" => {
                if let Some(prev) = current.take() {
                    rules.push(prev);
                }
                in_match_block = false;
                let patterns = split_args(val);
                if !patterns.is_empty() {
                    current = Some(HostRule {
                        patterns,
                        source_path: source_path.clone(),
                        ..Default::default()
                    });
                }
            }
            _ => {
                if in_match_block {
                    continue;
                }
                let rule = current.get_or_insert_with(|| HostRule {
                    patterns: vec!["*".to_string()],
                    source_path: source_path.clone(),
                    ..Default::default()
                });
                let cleaned = unquote_single_value(val);
                match key.as_str() {
                    "hostname" if rule.hostname.is_none() => {
                        rule.hostname = Some(cleaned);
                    }
                    "user" if rule.user.is_none() => {
                        rule.user = Some(cleaned);
                    }
                    "port" if rule.port.is_none() => {
                        if let Ok(p) = cleaned.parse::<u16>() {
                            rule.port = Some(p);
                        }
                    }
                    "identityfile" if rule.identity_file.is_none() => {
                        rule.identity_file = Some(cleaned);
                    }
                    "proxyjump"
                        if rule.proxy_jump.is_none() && !cleaned.eq_ignore_ascii_case("none") =>
                    {
                        rule.proxy_jump = Some(cleaned);
                    }
                    "proxycommand"
                        if rule.proxy_command.is_none()
                            && !cleaned.eq_ignore_ascii_case("none") =>
                    {
                        rule.proxy_command = Some(val.trim().to_string());
                    }
                    _ => {}
                }
            }
        }
    }

    if let Some(prev) = current.take() {
        rules.push(prev);
    }
}

fn resolve_rules(rules: &[HostRule]) -> Vec<ResolvedSshConfigHost> {
    let mut concrete_aliases: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for rule in rules {
        for pat in &rule.patterns {
            if pat.starts_with('!') || pat.contains('*') || pat.contains('?') {
                continue;
            }
            let lower = pat.to_ascii_lowercase();
            if seen.insert(lower) {
                concrete_aliases.push((pat.clone(), rule.source_path.clone()));
            }
        }
    }

    let mut out = Vec::with_capacity(concrete_aliases.len());
    for (alias, primary_source) in concrete_aliases {
        let mut hostname: Option<String> = None;
        let mut user: Option<String> = None;
        let mut port: Option<u16> = None;
        let mut identity_file: Option<String> = None;
        let mut proxy_jump: Option<String> = None;
        let mut proxy_command: Option<String> = None;

        for rule in rules {
            if !host_patterns_match(&rule.patterns, &alias) {
                continue;
            }
            if hostname.is_none() {
                hostname = rule.hostname.clone();
            }
            if user.is_none() {
                user = rule.user.clone();
            }
            if port.is_none() {
                port = rule.port;
            }
            if identity_file.is_none() {
                identity_file = rule.identity_file.clone();
            }
            if proxy_jump.is_none() {
                proxy_jump = rule.proxy_jump.clone();
            }
            if proxy_command.is_none() {
                proxy_command = rule.proxy_command.clone();
            }
        }

        let resolved_host = hostname
            .map(|h| h.replace("%h", &alias))
            .unwrap_or_else(|| alias.clone());
        let is_cloudflare = proxy_command
            .as_deref()
            .is_some_and(|c| c.to_ascii_lowercase().contains("cloudflared"));

        out.push(ResolvedSshConfigHost {
            alias,
            hostname: resolved_host,
            user,
            port: port.unwrap_or(22),
            identity_file,
            proxy_jump,
            proxy_command,
            is_cloudflare,
            config_path: primary_source,
        });
    }

    out
}

/// Evaluate OpenSSH `Host` pattern list: matches if at least one positive pattern matches
/// and NO negated (`!`) pattern matches.
fn host_patterns_match(patterns: &[String], alias: &str) -> bool {
    let mut matched_positive = false;
    for pat in patterns {
        if let Some(neg) = pat.strip_prefix('!') {
            if wildcard_match(neg, alias) {
                return false;
            }
        } else if wildcard_match(pat, alias) {
            matched_positive = true;
        }
    }
    matched_positive
}

/// Case-insensitive glob matcher supporting `*` and `?`.
pub(crate) fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_idx, mut match_idx) = (None, 0usize);

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn expand_include_paths(
    raw_pattern: &str,
    current_file: &Path,
    base_ssh_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    let expanded = if let Some(rest) = raw_pattern
        .strip_prefix("~/")
        .or_else(|| raw_pattern.strip_prefix("~\\"))
    {
        if !home.is_empty() {
            PathBuf::from(&home).join(rest)
        } else {
            PathBuf::from(raw_pattern)
        }
    } else {
        let p = PathBuf::from(raw_pattern);
        if p.is_absolute() {
            p
        } else if let Some(parent) = current_file.parent() {
            let rel_to_current = parent.join(&p);
            if rel_to_current.exists() || rel_to_current.parent().is_some_and(|d| d.is_dir()) {
                rel_to_current
            } else if let Some(ssh_dir) = base_ssh_dir {
                ssh_dir.join(&p)
            } else {
                rel_to_current
            }
        } else if let Some(ssh_dir) = base_ssh_dir {
            ssh_dir.join(p)
        } else {
            p
        }
    };

    let pat_str = expanded.to_string_lossy();
    if !pat_str.contains('*') && !pat_str.contains('?') {
        return if expanded.is_file() {
            vec![expanded]
        } else {
            Vec::new()
        };
    }

    // Simple single-level glob on filename inside parent directory (covers `config.d/*`, `*.conf`)
    let Some(dir) = expanded.parent() else {
        return Vec::new();
    };
    let Some(file_pat) = expanded.file_name().and_then(|n| n.to_str()) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut matched: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| wildcard_match(file_pat, name))
        })
        .collect();
    matched.sort();
    matched
}

fn strip_inline_comment(line: &str) -> &str {
    let mut in_quotes = false;
    for (idx, ch) in line.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            '#' if !in_quotes => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn split_directive(line: &str) -> Option<(String, &str)> {
    let mut split_at = None;
    for (idx, ch) in line.char_indices() {
        if ch.is_whitespace() || ch == '=' {
            split_at = Some(idx);
            break;
        }
    }
    let idx = split_at?;
    let key = line[..idx].trim().to_ascii_lowercase();
    let rest = line[idx..].trim_start();
    let val = rest.strip_prefix('=').unwrap_or(rest).trim();
    if key.is_empty() || val.is_empty() {
        None
    } else {
        Some((key, val))
    }
}

fn split_args(val: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;

    for ch in val.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    args
}

fn unquote_single_value(val: &str) -> String {
    let trimmed = val.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        trimmed[1..trimmed.len() - 1].to_string()
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn current_os_user() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "root".to_string())
}

pub(crate) fn inspect_key_path_warning(raw_path: &str) -> Option<String> {
    let lower = raw_path.to_ascii_lowercase();
    if lower.ends_with(".ppk") {
        return Some(
            "PuTTY .ppk key detected — convert to OpenSSH PEM via `puttygen key.ppk -O private-openssh -o key.pem`".into(),
        );
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    let expanded = if let Some(rest) = raw_path
        .strip_prefix("~/")
        .or_else(|| raw_path.strip_prefix("~\\"))
    {
        if !home.is_empty() {
            PathBuf::from(&home).join(rest)
        } else {
            PathBuf::from(raw_path)
        }
    } else {
        PathBuf::from(raw_path)
    };
    if !expanded.exists() {
        return Some(format!("Key file not found on disk: {raw_path}"));
    }
    if let Ok(pem) = std::fs::read_to_string(&expanded)
        && crate::crypto::inspect_private_key(&pem, None).is_err()
    {
        return Some(
            "Key appears passphrase-protected or unreadable — link by path or import manually into Keychain".into(),
        );
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wildcards_negation_comments_quoting_and_precedence() {
        let cfg = r#"
            # Global comment
            Host prod-web-01 prod-web-02 # multi-alias
                HostName 10.0.1.10
                Port=2222
                IdentityFile "/home/ops/my keys/prod_ed25519"
                ProxyJump bastion

            Host bastion
                HostName 203.0.113.5
                User jumpuser

            Host prod-* !prod-web-02
                User deploy

            Host *
                User fallback
                Port 2200
                IdentityFile ~/.ssh/id_default
        "#;

        let (hosts, _) = parse_ssh_config_str(cfg, "/tmp/config");
        assert_eq!(hosts.len(), 3);

        let web1 = hosts.iter().find(|h| h.alias == "prod-web-01").unwrap();
        assert_eq!(web1.hostname, "10.0.1.10");
        assert_eq!(web1.port, 2222); // first-match-wins over Host *
        assert_eq!(web1.user.as_deref(), Some("deploy")); // matched prod-*
        assert_eq!(
            web1.identity_file.as_deref(),
            Some("/home/ops/my keys/prod_ed25519")
        );
        assert_eq!(web1.proxy_jump.as_deref(), Some("bastion"));

        let web2 = hosts.iter().find(|h| h.alias == "prod-web-02").unwrap();
        // Negated from `prod-* !prod-web-02`, so falls through to `Host *`
        assert_eq!(web2.user.as_deref(), Some("fallback"));

        let bastion = hosts.iter().find(|h| h.alias == "bastion").unwrap();
        assert_eq!(bastion.hostname, "203.0.113.5");
        assert_eq!(bastion.user.as_deref(), Some("jumpuser"));
        assert_eq!(bastion.port, 2200); // inherited from Host *
        assert_eq!(bastion.identity_file.as_deref(), Some("~/.ssh/id_default"));
    }

    #[test]
    fn follows_recursive_includes_and_guards_cycles() {
        let dir = std::env::temp_dir().join(format!("termivex-sshcfg-{}", uuid::Uuid::new_v4()));
        let sub = dir.join("config.d");
        std::fs::create_dir_all(&sub).unwrap();

        let main_cfg = dir.join("config");
        let inc_a = sub.join("a.conf");
        let inc_b = sub.join("b.conf");

        std::fs::write(
            &main_cfg,
            "Include config.d/*.conf\n\nHost main-box\n  HostName 10.1.1.1\n",
        )
        .unwrap();
        std::fs::write(
            &inc_a,
            "Include ../config\nHost alpha\n  HostName 10.1.1.2\n  User alice\n",
        )
        .unwrap();
        std::fs::write(
            &inc_b,
            "Host beta\n  HostName 10.1.1.3\n  ProxyCommand cloudflared access ssh --hostname %h\n",
        )
        .unwrap();

        let (hosts, _) = parse_ssh_config_file(&main_cfg, Some(&dir)).unwrap();
        let names: Vec<&str> = hosts.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(names, vec!["alpha", "beta", "main-box"]);

        let beta = hosts.iter().find(|h| h.alias == "beta").unwrap();
        assert!(beta.is_cloudflare);
        assert_eq!(
            beta.proxy_command.as_deref(),
            Some("cloudflared access ssh --hostname %h")
        );

        let _ = std::fs::remove_dir_all(dir);
    }
}
