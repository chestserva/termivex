//! WindTerm `user.sessions` JSON array importer.
//!
//! Verified schema (flat-keyed JSON objects inside a top-level array):
//! - `session.protocol`: `"SSH"` (non-SSH protocols like `"Telnet"`, `"Serial"`, `"Shell"` skipped)
//! - `session.label`: display name
//! - `session.target`: `"host"` or `"user@host"`
//! - `session.port`: integer port (default 22)
//! - `session.group`: folder/group path (mapped to Termivex `HostGroup`)

use crate::error::{AppError, AppResult};
use crate::importer::ssh_config::{current_os_user, inspect_key_path_warning};
use crate::importer::{ImportCandidate, ImportSkipped, ParsedSource};
use serde_json::Value;
use std::path::Path;

pub fn parse_for_import(path: &Path) -> AppResult<ParsedSource> {
    let bytes = std::fs::read(path)?;
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    let text = std::str::from_utf8(stripped)
        .map_err(|e| AppError::InvalidInput(format!("WindTerm sessions file is not UTF-8: {e}")))?;
    parse_windterm_json_str(text)
}

pub fn parse_windterm_json_str(content: &str) -> AppResult<ParsedSource> {
    let root: Value = serde_json::from_str(content)
        .map_err(|e| AppError::InvalidInput(format!("Invalid WindTerm user.sessions JSON: {e}")))?;
    let items = root.as_array().ok_or_else(|| {
        AppError::InvalidInput(
            "Expected a JSON array of session objects in WindTerm user.sessions".into(),
        )
    })?;

    let mut out = ParsedSource::default();
    let default_user = current_os_user();

    for (idx, item) in items.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            continue;
        };

        let label = get_str(obj, "session.label")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Session {}", idx + 1));

        let protocol = get_str(obj, "session.protocol").unwrap_or_default();
        if !protocol.eq_ignore_ascii_case("ssh") {
            out.skipped.push(ImportSkipped {
                label,
                reason: format!(
                    "Non-SSH protocol ({})",
                    if protocol.is_empty() {
                        "unknown"
                    } else {
                        &protocol
                    }
                ),
            });
            continue;
        }

        let raw_target = get_str(obj, "session.target").unwrap_or_default();
        if raw_target.is_empty() {
            out.skipped.push(ImportSkipped {
                label,
                reason: "Empty session.target".into(),
            });
            continue;
        }

        let (target_user, address) = match raw_target.split_once('@') {
            Some((u, h)) if !u.trim().is_empty() && !h.trim().is_empty() => {
                (Some(u.trim().to_string()), h.trim().to_string())
            }
            _ => (None, raw_target.trim().to_string()),
        };

        let username = target_user
            .or_else(|| get_str(obj, "session.user").filter(|s| !s.is_empty()))
            .or_else(|| get_str(obj, "ssh.user").filter(|s| !s.is_empty()))
            .unwrap_or_else(|| default_user.clone());

        let port = obj
            .get("session.port")
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
            })
            .and_then(|p| u16::try_from(p).ok())
            .filter(|&p| p > 0)
            .unwrap_or(22);

        let group_name = get_str(obj, "session.group")
            .map(|g| {
                g.split(['/', '\\'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" / ")
            })
            .filter(|s| !s.is_empty());

        let key_path = get_str(obj, "ssh.privateKey")
            .or_else(|| get_str(obj, "session.privateKey"))
            .filter(|s| !s.is_empty());
        let key_warning = key_path.as_deref().and_then(inspect_key_path_warning);
        if let Some(ref w) = key_warning {
            out.warnings.push(format!("{label}: {w}"));
        }

        let uuid = get_str(obj, "session.uuid").unwrap_or_else(|| format!("{idx}"));

        out.candidates.push(ImportCandidate {
            source_id: format!("windterm:{uuid}"),
            label,
            address,
            port,
            username,
            group_name,
            tags: vec!["windterm".to_string()],
            identity_file_path: key_path,
            proxy_jump: None,
            proxy_command: None,
            password: None,
            key_warning,
        });
    }

    Ok(out)
}

fn get_str(obj: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    obj.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windterm_sessions_and_skips_non_ssh() {
        let sample = r#"[
            {
                "session.group": "Production/Web",
                "session.label": "Web Node 01",
                "session.port": 2222,
                "session.protocol": "SSH",
                "session.target": "deploy@10.0.0.15",
                "session.uuid": "a1b2c3d4"
            },
            {
                "session.group": "",
                "session.label": "Bare Host",
                "session.port": 22,
                "session.protocol": "SSH",
                "session.target": "10.0.0.20",
                "session.uuid": "b2c3d4e5"
            },
            {
                "session.label": "Local Shell",
                "session.protocol": "Shell",
                "session.target": "/bin/zsh",
                "session.uuid": "c3d4e5f6"
            },
            {
                "session.label": "Router Serial",
                "session.protocol": "Serial",
                "session.target": "COM3",
                "session.uuid": "d4e5f6a7"
            }
        ]"#;

        let parsed = parse_windterm_json_str(sample).unwrap();
        assert_eq!(parsed.candidates.len(), 2);
        assert_eq!(parsed.skipped.len(), 2);

        let web = &parsed.candidates[0];
        assert_eq!(web.label, "Web Node 01");
        assert_eq!(web.address, "10.0.0.15");
        assert_eq!(web.username, "deploy");
        assert_eq!(web.port, 2222);
        assert_eq!(web.group_name.as_deref(), Some("Production / Web"));

        let bare = &parsed.candidates[1];
        assert_eq!(bare.label, "Bare Host");
        assert_eq!(bare.address, "10.0.0.20");
        assert_eq!(bare.port, 22);
        assert_eq!(bare.group_name, None);
    }
}
