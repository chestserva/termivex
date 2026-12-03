//! MobaXterm bookmarks importer (`.mxtsessions` and `MobaXterm.ini` `[Bookmarks*]` sections).
//!
//! Verified format:
//! - Sections `[Bookmarks]`, `[Bookmarks_1]`, ...
//! - `SubRep=Folder\SubFolder` sets the folder hierarchy (mapped to Termivex `HostGroup`)
//! - `ImgNum=41` is folder icon metadata (ignored)
//! - Session line: `Label= #<icon>#<proto>%<host>%<port>%<user>%...`
//!   where `<proto>` == `0` denotes SSH.

use crate::error::AppResult;
use crate::importer::ssh_config::current_os_user;
use crate::importer::{ImportCandidate, ImportSkipped, ParsedSource};
use std::path::Path;

pub fn parse_for_import(path: &Path) -> AppResult<ParsedSource> {
    let bytes = std::fs::read(path)?;
    let text = decode_utf8_or_cp1252(&bytes);
    Ok(parse_mxtsessions_str(&text))
}

pub fn parse_mxtsessions_str(content: &str) -> ParsedSource {
    let mut out = ParsedSource::default();
    let mut in_bookmarks_section = false;
    let mut current_group: Option<String> = None;
    let default_user = current_os_user();

    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let section = &line[1..line.len() - 1];
            let lower = section.to_ascii_lowercase();
            in_bookmarks_section = lower == "bookmarks" || lower.starts_with("bookmarks_");
            current_group = None;
            continue;
        }

        if !in_bookmarks_section {
            continue;
        }

        let Some((lhs, rhs)) = line.split_once('=') else {
            continue;
        };
        let key = lhs.trim();
        let val = rhs.trim();

        if key.eq_ignore_ascii_case("SubRep") {
            let cleaned = val.trim().replace('\\', " / ");
            current_group = if cleaned.is_empty() {
                None
            } else {
                Some(cleaned)
            };
            continue;
        }
        if key.eq_ignore_ascii_case("ImgNum") {
            continue;
        }

        // Session value format: `[prefix]#<icon>#<proto>%<host>%<port>%<user>%...#<font>...`
        let Some(first_hash) = val.find('#') else {
            continue;
        };
        let after_first = &val[first_hash + 1..];
        let Some((_icon, rest_after_icon)) = after_first.split_once('#') else {
            continue;
        };
        let proto_block = rest_after_icon.split('#').next().unwrap_or(rest_after_icon);
        let fields: Vec<&str> = proto_block.split('%').collect();
        if fields.len() < 3 {
            out.skipped.push(ImportSkipped {
                label: key.to_string(),
                reason: "Unrecognized MobaXterm session entry".into(),
            });
            continue;
        }

        let proto_code = fields[0].trim();
        if proto_code != "0" {
            out.skipped.push(ImportSkipped {
                label: key.to_string(),
                reason: format!("Non-SSH protocol ({})", moba_protocol_name(proto_code)),
            });
            continue;
        }

        let address = fields[1].trim();
        if address.is_empty() {
            out.skipped.push(ImportSkipped {
                label: key.to_string(),
                reason: "Empty hostname".into(),
            });
            continue;
        }

        let port = fields[2]
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .unwrap_or(22);

        let raw_user = fields.get(3).map(|s| s.trim()).unwrap_or("");
        let username = if raw_user.is_empty() || raw_user.eq_ignore_ascii_case("<default>") {
            default_user.clone()
        } else {
            raw_user.to_string()
        };

        let label = key.to_string();
        out.candidates.push(ImportCandidate {
            source_id: format!(
                "mobaxterm:{}:{}",
                current_group.as_deref().unwrap_or("root"),
                label
            ),
            label,
            address: address.to_string(),
            port,
            username,
            group_name: current_group.clone(),
            tags: vec!["mobaxterm".to_string()],
            identity_file_path: None,
            proxy_jump: None,
            proxy_command: None,
            password: None,
            key_warning: None,
        });
    }

    out
}

fn moba_protocol_name(code: &str) -> String {
    match code {
        "1" => "Telnet".into(),
        "2" => "Rsh".into(),
        "3" => "Xdmcp".into(),
        "4" => "RDP".into(),
        "5" => "VNC".into(),
        "6" => "FTP".into(),
        "7" => "SFTP".into(),
        "8" => "Serial".into(),
        "9" => "File".into(),
        "10" => "Shell".into(),
        "11" => "Browser".into(),
        "12" => "Mosh".into(),
        "13" => "AWS S3".into(),
        "14" => "WSL".into(),
        other => format!("code {other}"),
    }
}

fn decode_utf8_or_cp1252(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mxtsessions_folders_ssh_and_skips_non_ssh() {
        let sample = "\
[Bookmarks]\r\n\
SubRep=\r\n\
ImgNum=42\r\n\
Bastion= #109#0%203.0.113.10%22%ops%<default>%%-1%-1%%%%%0#MobaFont%10\r\n\
\r\n\
[Bookmarks_1]\r\n\
SubRep=Production\\EU-West\r\n\
ImgNum=41\r\n\
Web-01= #109#0%10.20.0.15%2222%ubuntu%<default>%%-1%-1%%%%%0#MobaFont%10\r\n\
Win-RDP= #91#4%10.20.0.50%3389%Administrator%%0%0#MobaFont%10\r\n\
DefaultUserBox= #109#0%10.20.0.16%22%<default>%%-1%-1%%%%%0#MobaFont%10\r\n\
";

        let parsed = parse_mxtsessions_str(sample);
        assert_eq!(parsed.candidates.len(), 3);
        assert_eq!(parsed.skipped.len(), 1);
        assert_eq!(parsed.skipped[0].label, "Win-RDP");
        assert!(parsed.skipped[0].reason.contains("RDP"));

        let bastion = &parsed.candidates[0];
        assert_eq!(bastion.label, "Bastion");
        assert_eq!(bastion.address, "203.0.113.10");
        assert_eq!(bastion.port, 22);
        assert_eq!(bastion.username, "ops");
        assert_eq!(bastion.group_name, None);

        let web = &parsed.candidates[1];
        assert_eq!(web.label, "Web-01");
        assert_eq!(web.address, "10.20.0.15");
        assert_eq!(web.port, 2222);
        assert_eq!(web.username, "ubuntu");
        assert_eq!(web.group_name.as_deref(), Some("Production / EU-West"));

        let def_box = &parsed.candidates[2];
        assert_eq!(def_box.address, "10.20.0.16");
        assert!(!def_box.username.is_empty());
        assert_ne!(def_box.username, "<default>");
    }
}
