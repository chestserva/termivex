//! Defensive disk scanner for `SKILL.md` skill directories and `.claude/commands/**/*.md`.
//!
//! Enforces strict safety caps:
//! - never follows symlinks (`symlink_metadata`)
//! - max directory depth: 24
//! - max scanned files: 1,000
//! - max file size: 256 KB

use crate::agent::commands::{CommandOwner, Invocation, SlashCommand, sanitize_command};
use crate::agent::manifest::CommandProfile;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub const MAX_SCAN_DEPTH: usize = 24;
pub const MAX_SCAN_FILES: usize = 1_000;
pub const MAX_SKILL_FILE_BYTES: u64 = 256 * 1024;

/// Return the current user's home directory, if resolvable.
pub fn default_home_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedSkill {
    pub name: String,
    pub description: Option<String>,
    pub path: PathBuf,
}

/// Resolve all existing skill roots for a harness profile, respecting `skips_shared_skill_roots`
/// and `reads_skill_roots_of`.
pub fn resolve_skill_roots(
    harness_id: &str,
    profile: &CommandProfile,
    all_profiles: &HashMap<String, CommandProfile>,
    home_dir: Option<&Path>,
    project_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let mut raw_roots: Vec<PathBuf> = Vec::new();

    // Helper to expand `~` or `$CLAUDE_CONFIG_DIR`
    let expand_home = |pattern: &str| -> Option<PathBuf> {
        if harness_id == "claude-code"
            && pattern.starts_with("~/.claude")
            && let Ok(cfg_dir) = std::env::var("CLAUDE_CONFIG_DIR")
            && !cfg_dir.trim().is_empty()
        {
            let rest = pattern
                .trim_start_matches("~/.claude")
                .trim_start_matches('/');
            return Some(if rest.is_empty() {
                PathBuf::from(cfg_dir)
            } else {
                PathBuf::from(cfg_dir).join(rest)
            });
        }
        if let Some(rest) = pattern.strip_prefix("~/") {
            return home_dir.map(|h| h.join(rest));
        }
        Some(PathBuf::from(pattern))
    };

    // 1. Project-level roots first (project skills win on collision)
    if let Some(proj) = project_dir {
        for rel in &profile.skill_roots_project {
            raw_roots.push(proj.join(rel));
        }
        for other_id in &profile.reads_skill_roots_of {
            if let Some(other) = all_profiles.get(other_id) {
                for rel in &other.skill_roots_project {
                    raw_roots.push(proj.join(rel));
                }
            }
        }
        if !profile.skips_shared_skill_roots {
            raw_roots.push(proj.join(".agents/skills"));
        }
    }

    // 2. Home-level roots
    for home_pat in &profile.skill_roots_home {
        if let Some(p) = expand_home(home_pat) {
            raw_roots.push(p);
        }
    }
    for other_id in &profile.reads_skill_roots_of {
        if let Some(other) = all_profiles.get(other_id) {
            for home_pat in &other.skill_roots_home {
                if let Some(p) = expand_home(home_pat) {
                    raw_roots.push(p);
                }
            }
        }
    }
    if !profile.skips_shared_skill_roots
        && let Some(h) = home_dir
    {
        raw_roots.push(h.join(".agents/skills"));
    }

    // Deduplicate while preserving priority order; keep only existing non-symlink dirs
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut out: Vec<PathBuf> = Vec::new();
    for root in raw_roots {
        if let Ok(meta) = fs::symlink_metadata(&root)
            && meta.is_dir()
            && !meta.file_type().is_symlink()
            && seen.insert(root.clone())
        {
            out.push(root);
        }
    }
    out
}

/// Compute a lightweight mtime fingerprint across skill & command roots for cache invalidation.
pub fn compute_roots_fingerprint(roots: &[PathBuf]) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(roots.len());
    for root in roots {
        let mtime = fs::symlink_metadata(root)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        parts.push(format!("{}={mtime}", root.display()));
    }
    parts.join("|")
}

/// Scan `SKILL.md` files under the given roots, enforcing symlink/depth/count/size caps.
pub fn scan_skill_roots(roots: &[PathBuf]) -> Vec<ScannedSkill> {
    let mut skills: Vec<ScannedSkill> = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();
    let mut visited_files: usize = 0;

    for root in roots {
        if visited_files >= MAX_SCAN_FILES {
            break;
        }
        let mut stack: Vec<(PathBuf, usize)> = vec![(root.clone(), 0)];
        while let Some((dir, depth)) = stack.pop() {
            if depth > MAX_SCAN_DEPTH || visited_files >= MAX_SCAN_FILES {
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            let mut sorted: Vec<PathBuf> =
                entries.filter_map(|e| e.ok().map(|de| de.path())).collect();
            sorted.sort();

            for path in sorted {
                if visited_files >= MAX_SCAN_FILES {
                    break;
                }
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                // Never follow symlinks
                if meta.file_type().is_symlink() {
                    continue;
                }
                if meta.is_dir() {
                    if depth < MAX_SCAN_DEPTH {
                        stack.push((path, depth + 1));
                    }
                    continue;
                }
                if !meta.is_file() {
                    continue;
                }
                visited_files += 1;

                let is_skill_md = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("SKILL.md"));
                if !is_skill_md || meta.len() > MAX_SKILL_FILE_BYTES {
                    continue;
                }

                let Ok(content) = fs::read_to_string(&path) else {
                    continue;
                };
                let (fm_name, fm_desc) = parse_frontmatter(&content);
                let fallback_name = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_string();
                let name = fm_name.unwrap_or(fallback_name).trim().to_string();
                if name.is_empty() || name.chars().any(char::is_whitespace) {
                    continue;
                }
                if seen_names.insert(name.to_ascii_lowercase()) {
                    skills.push(ScannedSkill {
                        name,
                        description: fm_desc.or_else(|| first_body_summary(&content)),
                        path,
                    });
                }
            }
        }
    }

    skills
}

/// Claude Code fallback scanner: scans `<project>/.claude/commands/**/*.md` and
/// `~/.claude/commands/**/*.md`, converting nested paths into `a:b` command names.
pub fn scan_claude_commands_fallback(
    home_dir: Option<&Path>,
    project_dir: Option<&Path>,
) -> Vec<SlashCommand> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(proj) = project_dir {
        roots.push(proj.join(".claude/commands"));
    }
    if let Ok(cfg_dir) = std::env::var("CLAUDE_CONFIG_DIR")
        && !cfg_dir.trim().is_empty()
    {
        roots.push(PathBuf::from(cfg_dir).join("commands"));
    } else if let Some(h) = home_dir {
        roots.push(h.join(".claude/commands"));
    }

    let mut out: Vec<SlashCommand> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut visited_files: usize = 0;

    for root in roots {
        let Ok(root_meta) = fs::symlink_metadata(&root) else {
            continue;
        };
        if !root_meta.is_dir() || root_meta.file_type().is_symlink() {
            continue;
        }
        let mut stack: Vec<(PathBuf, usize)> = vec![(root.clone(), 0)];
        while let Some((dir, depth)) = stack.pop() {
            if depth > MAX_SCAN_DEPTH || visited_files >= MAX_SCAN_FILES {
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            let mut sorted: Vec<PathBuf> =
                entries.filter_map(|e| e.ok().map(|de| de.path())).collect();
            sorted.sort();

            for path in sorted {
                if visited_files >= MAX_SCAN_FILES {
                    break;
                }
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                if meta.is_dir() {
                    if depth < MAX_SCAN_DEPTH {
                        stack.push((path, depth + 1));
                    }
                    continue;
                }
                if !meta.is_file() || meta.len() > MAX_SKILL_FILE_BYTES {
                    continue;
                }
                visited_files += 1;

                let is_md = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("md"));
                if !is_md {
                    continue;
                }

                let Ok(rel) = path.strip_prefix(&root) else {
                    continue;
                };
                let rel_no_ext = rel.with_extension("");
                let name = rel_no_ext
                    .components()
                    .filter_map(|c| c.as_os_str().to_str())
                    .collect::<Vec<_>>()
                    .join(":");
                if name.is_empty() || !seen.insert(name.to_ascii_lowercase()) {
                    continue;
                }
                let Ok(content) = fs::read_to_string(&path) else {
                    continue;
                };
                let (_, fm_desc) = parse_frontmatter(&content);
                let hint = parse_frontmatter_field(&content, "argument-hint")
                    .or_else(|| parse_frontmatter_field(&content, "argumentHint"));
                if let Some(cmd) = sanitize_command(SlashCommand {
                    name: name.clone(),
                    trigger: '/',
                    description: fm_desc.or_else(|| first_body_summary(&content)),
                    argument_hint: hint,
                    owner: CommandOwner::Agent,
                    builtin: false,
                    invoke: Invocation::Text(format!("/{name}")),
                }) {
                    out.push(cmd);
                }
            }
        }
    }

    out
}

/// Extract simple YAML frontmatter `name` and `description` fields from markdown.
pub fn parse_frontmatter(content: &str) -> (Option<String>, Option<String>) {
    (
        parse_frontmatter_field(content, "name"),
        parse_frontmatter_field(content, "description"),
    )
}

fn parse_frontmatter_field(content: &str, key: &str) -> Option<String> {
    let trimmed = content.trim_start_matches('\u{feff}');
    let rest = trimmed
        .strip_prefix("---\n")
        .or_else(|| trimmed.strip_prefix("---\r\n"))?;
    let end = rest.find("\n---").or_else(|| rest.find("\r\n---"))?;
    let yaml = &rest[..end];
    let prefix = format!("{key}:");

    for line in yaml.lines() {
        let l = line.trim();
        if let Some(after) = l.strip_prefix(&prefix) {
            let val = after
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .trim()
                .to_string();
            if !val.is_empty() && val != "|" && val != ">" {
                return Some(val);
            }
        }
    }
    None
}

fn first_body_summary(content: &str) -> Option<String> {
    let trimmed = content.trim_start_matches('\u{feff}');
    let body = if let Some(rest) = trimmed
        .strip_prefix("---\n")
        .or_else(|| trimmed.strip_prefix("---\r\n"))
        && let Some(end) = rest.find("\n---")
    {
        &rest[end + 4..]
    } else {
        trimmed
    };
    for line in body.lines() {
        let clean = line.trim().trim_start_matches('#').trim();
        if !clean.is_empty() {
            return Some(clean.to_string());
        }
    }
    None
}
