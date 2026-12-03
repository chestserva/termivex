//! PuTTY session importer supporting both:
//! 1. Windows Registry `.reg` exports (UTF-8 and UTF-16 LE/BE BOM) under
//!    `HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\<URL-encoded-name>`
//! 2. Linux / macOS `~/.putty/sessions/` directories (one URL-encoded file per session).

use crate::error::{AppError, AppResult};
use crate::importer::ssh_config::{current_os_user, inspect_key_path_warning};
use crate::importer::{ImportCandidate, ImportSkipped, ParsedSource};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const PUTTY_REG_PREFIX: &str = r"\software\simontatham\putty\sessions\";

pub fn default_putty_sessions_dir() -> Option<PathBuf> {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .filter(|s| !s.is_empty())?;
    let p = PathBuf::from(home).join(".putty").join("sessions");
    if p.is_dir() { Some(p) } else { None }
}

/// Parse either a PuTTY `.reg` export file or a `~/.putty/sessions/` directory.
pub fn parse_for_import(path: &Path) -> AppResult<ParsedSource> {
    if path.is_dir() {
        parse_putty_sessions_dir(path)
    } else if path.is_file() {
        let bytes = std::fs::read(path)?;
        let text = decode_text_with_bom(&bytes)?;
        if text.contains("Registry Editor") || text.to_ascii_lowercase().contains(PUTTY_REG_PREFIX)
        {
            Ok(parse_putty_reg_str(&text))
        } else {
            // Single Linux `~/.putty/sessions/<name>` file
            let raw_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("PuTTY Session");
            let session_name = percent_decode(raw_name);
            let mut out = ParsedSource::default();
            parse_unix_session_file(&session_name, &text, &mut out);
            Ok(out)
        }
    } else {
        Err(AppError::NotFound(format!(
            "PuTTY path not found: {}",
            path.display()
        )))
    }
}

fn parse_putty_sessions_dir(dir: &Path) -> AppResult<ParsedSource> {
    let mut out = ParsedSource::default();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    entries.sort();

    for file in entries {
        let raw_name = file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        if raw_name.is_empty() {
            continue;
        }
        let session_name = percent_decode(&raw_name);
        match std::fs::read_to_string(&file) {
            Ok(content) => parse_unix_session_file(&session_name, &content, &mut out),
            Err(e) => out.warnings.push(format!(
                "Could not read PuTTY session '{}': {e}",
                file.display()
            )),
        }
    }

    Ok(out)
}

fn parse_unix_session_file(session_name: &str, content: &str, out: &mut ParsedSource) {
    let mut kv: HashMap<String, String> = HashMap::new();
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            kv.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    emit_putty_session(session_name, &kv, false, out);
}

/// Pure parser for Windows Registry `.reg` exports (after decoding BOM).
pub fn parse_putty_reg_str(content: &str) -> ParsedSource {
    let mut out = ParsedSource::default();
    let mut current_session: Option<String> = None;
    let mut kv: HashMap<String, String> = HashMap::new();

    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            if let Some(name) = current_session.take() {
                emit_putty_session(&name, &kv, true, &mut out);
                kv.clear();
            }
            let section = &line[1..line.len() - 1];
            let lower = section.to_ascii_lowercase();
            if let Some(pos) = lower.find(PUTTY_REG_PREFIX) {
                let encoded = &section[pos + PUTTY_REG_PREFIX.len()..];
                if !encoded.is_empty() && !encoded.contains('\\') {
                    current_session = Some(percent_decode(encoded));
                }
            }
            continue;
        }

        if current_session.is_some()
            && let Some((k_raw, v_raw)) = line.split_once('=')
        {
            let key = unescape_reg_string(k_raw.trim());
            let val = v_raw.trim();
            if let Some(hex) = val.strip_prefix("dword:") {
                kv.insert(key, format!("dword:{hex}"));
            } else {
                kv.insert(key, unescape_reg_string(val));
            }
        }
    }

    if let Some(name) = current_session.take() {
        emit_putty_session(&name, &kv, true, &mut out);
    }

    out
}

fn emit_putty_session(
    session_name: &str,
    kv: &HashMap<String, String>,
    is_reg: bool,
    out: &mut ParsedSource,
) {
    if session_name.eq_ignore_ascii_case("Default Settings") {
        out.skipped.push(ImportSkipped {
            label: session_name.to_string(),
            reason: "PuTTY default template skipped".into(),
        });
        return;
    }

    let protocol = kv
        .get("Protocol")
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_else(|| "ssh".to_string());
    if !protocol.is_empty() && protocol != "ssh" {
        out.skipped.push(ImportSkipped {
            label: session_name.to_string(),
            reason: format!("Non-SSH protocol ({protocol})"),
        });
        return;
    }

    let raw_host = kv.get("HostName").map(|s| s.trim()).unwrap_or("");
    if raw_host.is_empty() {
        out.skipped.push(ImportSkipped {
            label: session_name.to_string(),
            reason: "Empty HostName".into(),
        });
        return;
    }

    // PuTTY HostName may optionally be formatted as `user@host`
    let (host_user, address) = match raw_host.split_once('@') {
        Some((u, h)) if !u.trim().is_empty() && !h.trim().is_empty() => {
            (Some(u.trim().to_string()), h.trim().to_string())
        }
        _ => (None, raw_host.to_string()),
    };

    let username = kv
        .get("UserName")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(host_user)
        .unwrap_or_else(current_os_user);

    let port = kv
        .get("PortNumber")
        .and_then(|v| {
            if is_reg {
                let hex = v.strip_prefix("dword:").unwrap_or(v);
                u32::from_str_radix(hex.trim(), 16).ok()
            } else {
                v.trim().parse::<u32>().ok()
            }
        })
        .and_then(|p| u16::try_from(p).ok())
        .filter(|&p| p > 0)
        .unwrap_or(22);

    let key_path = kv
        .get("PublicKeyFile")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let key_warning = key_path.as_deref().and_then(inspect_key_path_warning);
    if let Some(ref w) = key_warning {
        out.warnings.push(format!("{session_name}: {w}"));
    }

    out.candidates.push(ImportCandidate {
        source_id: format!("putty:{session_name}"),
        label: session_name.to_string(),
        address,
        port,
        username,
        group_name: None,
        tags: vec!["putty".to_string()],
        identity_file_path: key_path,
        proxy_jump: None,
        proxy_command: None,
        password: None,
        key_warning,
    });
}

fn decode_text_with_bom(bytes: &[u8]) -> AppResult<String> {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        String::from_utf16(&units)
            .map_err(|e| AppError::InvalidInput(format!("Invalid UTF-16 LE .reg file: {e}")))
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_be_bytes(c))
            .collect();
        String::from_utf16(&units)
            .map_err(|e| AppError::InvalidInput(format!("Invalid UTF-16 BE .reg file: {e}")))
    } else if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        Ok(String::from_utf8_lossy(rest).into_owned())
    } else {
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }
}

fn unescape_reg_string(raw: &str) -> String {
    let inner = if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        &raw[1..raw.len() - 1]
    } else {
        raw
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_putty_reg_utf16le_with_escaped_paths_and_hex_ports() {
        let reg = "\
Windows Registry Editor Version 5.00\r\n\
\r\n\
[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\Default%20Settings]\r\n\
\"HostName\"=\"\"\r\n\
\"Protocol\"=\"ssh\"\r\n\
\r\n\
[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\Prod%20Web%20%231]\r\n\
\"HostName\"=\"192.168.10.20\"\r\n\
\"PortNumber\"=dword:000008ae\r\n\
\"Protocol\"=\"ssh\"\r\n\
\"UserName\"=\"deploy\"\r\n\
\"PublicKeyFile\"=\"C:\\\\Users\\\\ops\\\\.ssh\\\\prod.ppk\"\r\n\
\r\n\
[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\Legacy%20Switch]\r\n\
\"HostName\"=\"10.0.0.254\"\r\n\
\"Protocol\"=\"telnet\"\r\n\
";

        // Encode as UTF-16 LE with BOM (exactly how Windows regedit exports .reg files)
        let mut utf16_bytes = vec![0xFFu8, 0xFEu8];
        for unit in reg.encode_utf16() {
            utf16_bytes.extend_from_slice(&unit.to_le_bytes());
        }

        let dir = std::env::temp_dir().join(format!("termivex-putty-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let reg_path = dir.join("sessions.reg");
        std::fs::write(&reg_path, &utf16_bytes).unwrap();

        let parsed = parse_for_import(&reg_path).unwrap();
        assert_eq!(parsed.candidates.len(), 1);
        assert_eq!(parsed.skipped.len(), 2); // Default Settings + telnet

        let host = &parsed.candidates[0];
        assert_eq!(host.label, "Prod Web #1");
        assert_eq!(host.address, "192.168.10.20");
        assert_eq!(host.port, 2222); // 0x08ae
        assert_eq!(host.username, "deploy");
        assert_eq!(
            host.identity_file_path.as_deref(),
            Some(r"C:\Users\ops\.ssh\prod.ppk")
        );
        assert!(host.key_warning.as_deref().unwrap().contains("puttygen"));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn parses_unix_putty_sessions_directory() {
        let dir = std::env::temp_dir().join(format!("termivex-putty-dir-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        std::fs::write(
            dir.join("Staging%20API"),
            "HostName=ops@staging.internal\nPortNumber=2202\nProtocol=ssh\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("Default%20Settings"),
            "HostName=\nPortNumber=22\nProtocol=ssh\n",
        )
        .unwrap();

        let parsed = parse_for_import(&dir).unwrap();
        assert_eq!(parsed.candidates.len(), 1);
        assert_eq!(parsed.candidates[0].label, "Staging API");
        assert_eq!(parsed.candidates[0].address, "staging.internal");
        assert_eq!(parsed.candidates[0].username, "ops");
        assert_eq!(parsed.candidates[0].port, 2202);

        let _ = std::fs::remove_dir_all(dir);
    }
}
