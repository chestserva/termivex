//! Official ACP Registry client (`cdn.agentclientprotocol.com/registry/v1/latest/registry.json`).
//!
//! Supplements Termivex's curated `agents/harnesses.toml` with the official Agent Client Protocol
//! registry (40+ community and vendor ACP agents with distribution specs & optional SHA-256
//! checksums). Never downloads or executes anything automatically; provides search/discovery
//! metadata and guided install commands for the Agents Hub UI.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

pub const ACP_REGISTRY_URL: &str =
    "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpRegistryAgent {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub website: Option<String>,
    pub repository: Option<String>,
    pub license: Option<String>,
    pub install_hint: Option<String>,
    pub binary_cmd: Option<String>,
    pub acp_args: Vec<String>,
    pub sha256: Option<String>,
}

/// Parse the official ACP Registry JSON document into normalized `AcpRegistryAgent` entries.
pub fn parse_acp_registry_json(raw: &str) -> Result<Vec<AcpRegistryAgent>, String> {
    let v: Value =
        serde_json::from_str(raw).map_err(|e| format!("Invalid ACP registry JSON: {e}"))?;
    let arr = v
        .get("agents")
        .and_then(Value::as_array)
        .ok_or_else(|| "ACP registry missing `agents` array".to_string())?;

    let target_key = current_acp_platform_key();
    let mut out = Vec::with_capacity(arr.len());

    for item in arr {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_string();
        let version = item
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let description = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let website = item
            .get("website")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let repository = item
            .get("repository")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let license = item
            .get("license")
            .and_then(Value::as_str)
            .map(ToString::to_string);

        let dist = item.get("distribution");
        let (install_hint, binary_cmd, acp_args, sha256) = extract_distribution(dist, target_key);

        out.push(AcpRegistryAgent {
            id: id.to_string(),
            name,
            version,
            description,
            website,
            repository,
            license,
            install_hint,
            binary_cmd,
            acp_args,
            sha256,
        });
    }

    out.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });
    Ok(out)
}

fn current_acp_platform_key() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "linux-x86_64",
        ("linux", "aarch64") => "linux-aarch64",
        ("macos", "aarch64") => "darwin-aarch64",
        ("macos", "x86_64") => "darwin-x86_64",
        ("windows", "x86_64") => "windows-x86_64",
        ("windows", "aarch64") => "windows-aarch64",
        _ => "linux-x86_64",
    }
}

fn extract_distribution(
    dist: Option<&Value>,
    platform_key: &str,
) -> (Option<String>, Option<String>, Vec<String>, Option<String>) {
    let Some(d) = dist else {
        return (None, None, Vec::new(), None);
    };

    // 1. Native binary archive distribution for current OS/arch
    if let Some(bin_entry) = d.pointer(&format!("/binary/{platform_key}")) {
        let cmd = bin_entry
            .get("cmd")
            .and_then(Value::as_str)
            .map(|s| s.trim_start_matches("./").to_string());
        let args: Vec<String> = bin_entry
            .get("args")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let archive = bin_entry.get("archive").and_then(Value::as_str);
        let sha = bin_entry
            .get("sha256")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let hint = archive.map(|url| format!("Download archive: {url}"));
        return (hint, cmd, args, sha);
    }

    // 2. npx distribution
    if let Some(npx) = d.get("npx")
        && let Some(pkg) = npx.get("package").and_then(Value::as_str)
    {
        let args: Vec<String> = npx
            .get("args")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let arg_tail = if args.is_empty() {
            String::new()
        } else {
            format!(" {}", args.join(" "))
        };
        return (
            Some(format!("npx -y {pkg}{arg_tail}")),
            Some("npx".to_string()),
            args,
            None,
        );
    }

    // 3. uvx distribution
    if let Some(uvx) = d.get("uvx")
        && let Some(pkg) = uvx.get("package").and_then(Value::as_str)
    {
        let args: Vec<String> = uvx
            .get("args")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        return (
            Some(format!("uvx {pkg}")),
            Some("uvx".to_string()),
            args,
            None,
        );
    }

    (None, None, Vec::new(), None)
}

/// Verify downloaded bytes against an expected lowercase/uppercase hex SHA-256 checksum.
pub fn verify_sha256_bytes(bytes: &[u8], expected_hex: &str) -> bool {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    let mut actual = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut actual, "{b:02x}");
    }
    actual.eq_ignore_ascii_case(expected_hex.trim())
}

/// Fetch the live ACP Registry JSON over HTTPS (8s timeout, pure Rust `reqwest`).
pub async fn fetch_acp_registry() -> Result<Vec<AcpRegistryAgent>, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent(format!("termivex/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;
    let resp = client
        .get(ACP_REGISTRY_URL)
        .send()
        .await
        .map_err(|e| format!("Failed fetching ACP registry: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("ACP registry returned HTTP {}", resp.status()));
    }
    let body = resp
        .text()
        .await
        .map_err(|e| format!("Failed reading ACP registry body: {e}"))?;
    parse_acp_registry_json(&body)
}
