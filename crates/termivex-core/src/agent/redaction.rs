//! Zero-dependency secret redaction, output truncation, and SHA-256 hashing
//! applied before any remote command output or file content reaches an AI agent.

use sha2::{Digest, Sha256};

pub const REDACTED_MARKER: &str = "[REDACTED by Termivex]";
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 64 * 1024;

/// Redact private key blocks, well-known API/cloud/JWT tokens, bearer headers,
/// and `password=`/`secret=`/`token=`/`.env` values before output reaches an agent.
/// Returns `(redacted_text, number_of_redactions)`.
pub fn redact_secrets(input: &str) -> (String, usize) {
    let mut count = 0usize;
    let after_pem = redact_pem_blocks(input, &mut count);

    let mut out_lines = Vec::new();
    for line in after_pem.split('\n') {
        let mut cur = redact_known_tokens(line, &mut count);
        cur = redact_kv_secrets(&cur, &mut count);
        out_lines.push(cur);
    }

    (out_lines.join("\n"), count)
}

fn redact_pem_blocks(input: &str, count: &mut usize) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(begin_pos) = rest.find("-----BEGIN ") {
        let after_begin = &rest[begin_pos..];
        let Some(header_end) = after_begin.find("-----") else {
            break;
        };
        let header_line_end = after_begin[header_end + 5..]
            .find("-----")
            .map(|p| header_end + 5 + p + 5);
        let Some(full_hdr_end) = header_line_end else {
            out.push_str(&rest[..begin_pos + 11]);
            rest = &rest[begin_pos + 11..];
            continue;
        };
        let header = &after_begin[..full_hdr_end];
        if header.to_ascii_uppercase().contains("PRIVATE KEY") {
            out.push_str(&rest[..begin_pos]);
            out.push_str(REDACTED_MARKER);
            *count += 1;

            // Skip through matching END block if present; otherwise redact until end of input.
            if let Some(end_marker) = after_begin[full_hdr_end..].find("-----END ") {
                let after_end = &after_begin[full_hdr_end + end_marker..];
                if let Some(end_close) = after_end[9..].find("-----") {
                    rest = &after_end[9 + end_close + 5..];
                } else {
                    rest = "";
                }
            } else {
                rest = "";
            }
        } else {
            out.push_str(&rest[..begin_pos + full_hdr_end]);
            rest = &rest[begin_pos + full_hdr_end..];
        }
    }
    out.push_str(rest);
    out
}

fn redact_known_tokens(line: &str, count: &mut usize) -> String {
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        // Bearer / Basic Authorization headers (byte-slice check avoids UTF-8 char-boundary panics)
        if bytes[i..].len() >= 7 && bytes[i..i + 7].eq_ignore_ascii_case(b"bearer ") {
            out.push_str(&line[i..i + 7]);
            i += 7;
            let start = i;
            while i < bytes.len() && is_token_char(bytes[i]) {
                i += 1;
            }
            if i - start >= 12 {
                out.push_str(REDACTED_MARKER);
                *count += 1;
            } else {
                out.push_str(&line[start..i]);
            }
            continue;
        }

        // Known token prefixes (AWS, GitHub, Slack, OpenAI/Anthropic/Stripe, JWT)
        if let Some(token_len) = match_secret_token_at(&line[i..]) {
            let prev_ok = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            if prev_ok {
                out.push_str(REDACTED_MARKER);
                *count += 1;
                i += token_len;
                continue;
            }
        }

        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn match_secret_token_at(s: &str) -> Option<usize> {
    let prefixes: &[(&str, usize)] = &[
        ("AKIA", 20),
        ("ASIA", 20),
        ("ghp_", 24),
        ("gho_", 24),
        ("ghu_", 24),
        ("ghs_", 24),
        ("ghr_", 24),
        ("github_pat_", 28),
        ("xoxb-", 20),
        ("xoxp-", 20),
        ("xoxa-", 20),
        ("xoxr-", 20),
        ("xoxs-", 20),
        ("sk-ant-", 24),
        ("sk-proj-", 24),
        ("sk_live_", 20),
        ("sk_test_", 20),
        ("sk-", 24),
    ];

    for &(prefix, min_len) in prefixes {
        if s.starts_with(prefix) {
            let len = s.bytes().take_while(|b| is_token_char(*b)).count();
            if len >= min_len {
                return Some(len);
            }
        }
    }

    // JWT (`eyJ... . eyJ... . sig`)
    if s.starts_with("eyJ") {
        let len = s
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.'))
            .count();
        let candidate = &s[..len];
        let dot_count = candidate.bytes().filter(|&b| b == b'.').count();
        if dot_count == 2 && len >= 36 {
            return Some(len);
        }
    }

    None
}

fn redact_kv_secrets(line: &str, count: &mut usize) -> String {
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') {
        return line.to_string();
    }

    // Check `.env` / config style `KEY=VALUE` or `key: value`
    let lower = line.to_ascii_lowercase();
    let sensitive_keys = [
        "password",
        "passwd",
        "secret",
        "api_key",
        "apikey",
        "access_key",
        "private_key",
        "client_secret",
        "auth_token",
        "refresh_token",
        "database_url",
        "db_pass",
        "token",
    ];

    for sep in ['=', ':'] {
        if let Some(pos) = line.find(sep) {
            let key_part = line[..pos].trim();
            let val_part = line[pos + 1..].trim();
            if val_part.is_empty()
                || val_part == REDACTED_MARKER
                || val_part.starts_with(REDACTED_MARKER)
            {
                continue;
            }
            // Key should look like an identifier / config key (no huge sentences)
            let key_clean = key_part
                .trim_start_matches("export ")
                .trim_matches(['"', '\'', ' ']);
            if key_clean.is_empty() || key_clean.len() > 64 || key_clean.contains(' ') {
                continue;
            }
            let key_lower = key_clean.to_ascii_lowercase();
            if sensitive_keys.iter().any(|sk| key_lower.contains(sk)) {
                // Keep URL scheme lines like `http://` from matching `:`
                if sep == ':' && val_part.starts_with("//") {
                    continue;
                }
                *count += 1;
                let prefix = &line[..=pos];
                let space = if sep == ':' { " " } else { "" };
                return format!("{prefix}{space}{REDACTED_MARKER}");
            }
        }
    }

    // Inline query/CLI secrets like `--password=foo` or `token=bar`
    if sensitive_keys.iter().any(|sk| lower.contains(sk)) {
        let mut tokens: Vec<String> = Vec::new();
        let mut changed = false;
        for tok in line.split_whitespace() {
            if let Some(eq) = tok.find('=') {
                let k = tok[..eq].trim_start_matches('-').to_ascii_lowercase();
                let v = &tok[eq + 1..];
                if !v.is_empty()
                    && v != REDACTED_MARKER
                    && sensitive_keys.iter().any(|sk| k.contains(sk))
                {
                    tokens.push(format!("{}={REDACTED_MARKER}", &tok[..eq]));
                    *count += 1;
                    changed = true;
                    continue;
                }
            }
            tokens.push(tok.to_string());
        }
        if changed {
            return tokens.join(" ");
        }
    }

    line.to_string()
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'+' | b'/' | b'=')
}

/// Truncate UTF-8 text cleanly to at most `max_bytes`, appending a marker when truncated.
pub fn truncate_output(input: &str, max_bytes: usize) -> (String, bool) {
    if input.len() <= max_bytes {
        return (input.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = input[..end].to_string();
    out.push_str("\n... [truncated by Termivex]");
    (out, true)
}

/// Lowercase SHA-256 hex digest (used for audit log output hashes).
pub fn sha256_hex(data: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_private_key_blocks_cloud_tokens_jwt_and_env_secrets() {
        let sample = "\
-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAAB
supersecretkeymaterial
-----END OPENSSH PRIVATE KEY-----
AWS_KEY=AKIAIOSFODNN7EXAMPLE123
GH=ghp_1234567890abcdefghijklmnop
SLACK=xoxb-1234567890-1234567890-abcdefghijkl
Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U
DB_PASSWORD=my-super-secret-password
NORMAL_VAR=hello-world
DOCKER_LABEL=🚀 traefik — ready → ✓
";

        let (redacted, count) = redact_secrets(sample);
        assert!(count >= 6, "expected >= 6 redactions, got {count}");
        assert!(!redacted.contains("supersecretkeymaterial"));
        assert!(!redacted.contains("AKIAIOSFODNN7EXAMPLE123"));
        assert!(!redacted.contains("ghp_1234567890abcdefghijklmnop"));
        assert!(!redacted.contains("xoxb-1234567890"));
        assert!(!redacted.contains("eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9"));
        assert!(!redacted.contains("my-super-secret-password"));
        assert!(redacted.contains("NORMAL_VAR=hello-world"));
        assert!(redacted.contains("DOCKER_LABEL=🚀 traefik — ready → ✓"));
        assert!(redacted.contains(REDACTED_MARKER));
    }

    #[test]
    fn truncates_safely_on_utf8_boundaries() {
        let s = "🚀".repeat(20); // 80 bytes
        let (out, truncated) = truncate_output(&s, 10);
        assert!(truncated);
        assert!(out.starts_with("🚀🚀"));
        assert!(out.contains("[truncated by Termivex]"));
    }
}
