//! Harness manifest schema (`agents/harnesses.toml`), bundled offline loader,
//! version string parser, install-method inference, and optional Ed25519 signature check.

use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Offline bundled copy of `agents/harnesses.toml`.
pub const BUNDLED_HARNESSES_TOML: &str = include_str!("../../../../agents/harnesses.toml");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarnessManifest {
    pub schema_version: u32,
    pub updated_at: String,
    pub harnesses: Vec<HarnessSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarnessSpec {
    pub id: String,
    pub name: String,
    pub homepage: String,
    pub docs: String,
    pub license: String,
    #[serde(default)]
    pub open_source: bool,
    pub account: String,
    pub binaries: Vec<String>,
    #[serde(default = "default_version_args")]
    pub version_args: Vec<String>,
    #[serde(default)]
    pub version_regex: Option<String>,
    #[serde(default)]
    pub candidate_dirs_unix: Vec<String>,
    #[serde(default)]
    pub candidate_dirs_windows: Vec<String>,
    #[serde(default)]
    pub auth_env_vars: Vec<String>,
    pub login_steps: String,
    #[serde(default = "default_adapter")]
    pub adapter_preference: String,
    #[serde(default)]
    pub supports_acp: bool,
    #[serde(default)]
    pub context_files: Vec<String>,
    #[serde(default)]
    pub mcp_config_path: Option<String>,
    #[serde(default)]
    pub mcp_config_format: Option<String>,
    #[serde(default)]
    pub skills_dir: Option<String>,
    #[serde(default)]
    pub legacy_npm_packages: Vec<String>,
    #[serde(default)]
    pub legacy_conflict_hint: Option<String>,
    #[serde(default)]
    pub prerequisites: Vec<PrerequisiteSpec>,
    #[serde(default)]
    pub install_methods: Vec<InstallMethodSpec>,
    #[serde(default)]
    pub troubleshooting: Vec<TroubleshootingEntry>,
    #[serde(default)]
    pub commands: CommandProfile,
    #[serde(default)]
    pub sources: Vec<String>,
    pub verified_at: String,
    #[serde(default)]
    pub unverified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrerequisiteSpec {
    pub id: String,
    pub label: String,
    pub os: Vec<String>,
    pub check_bin: String,
    #[serde(default)]
    pub min_version: Option<String>,
    pub install_url: String,
    #[serde(default)]
    pub optional: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallMethodSpec {
    pub id: String,
    pub label: String,
    pub os: Vec<String>,
    pub command: String,
    #[serde(default)]
    pub update_command: Option<String>,
    #[serde(default)]
    pub uninstall_command: Option<String>,
    #[serde(default)]
    pub needs: Vec<String>,
    #[serde(default)]
    pub requires_admin: bool,
    #[serde(default)]
    pub pipes_remote_script: bool,
    #[serde(default)]
    pub script_url: Option<String>,
    #[serde(default)]
    pub recommended: bool,
    #[serde(default)]
    pub post_install: Option<String>,
    #[serde(default)]
    pub unverified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TroubleshootingEntry {
    pub symptom: String,
    pub fix: String,
}

/// Data-driven per-harness slash command & skill discovery profile (`[harnesses.commands]`).
/// Adding a new ACP harness requires only a TOML profile entry — no Rust code changes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandProfile {
    /// `"claude-initialize"` | `"acp"` | `"pi-rpc"` | `"codex-app-server"` | `"none"`
    #[serde(default = "default_cmd_source")]
    pub source: String,
    /// Subcommand / flags to start an ACP stdio session when `source == "acp"` (e.g. `["acp"]` or `["--mode", "acp"]`).
    #[serde(default)]
    pub acp_args: Vec<String>,
    /// `"probe"` | `"session-warmup"` | `"scan"` | `"none"`
    #[serde(default = "default_at_rest")]
    pub at_rest: String,
    /// Prefix used to invoke skills (`"/"` or `"$"`).
    #[serde(default = "default_skill_prefix")]
    pub skill_prefix: String,
    /// Optional prefix prepended to skill names (e.g. `"skill:"` for Pi's `/skill:<name>`).
    #[serde(default)]
    pub skill_name_prefix: String,
    /// Home-relative skill folders to scan for `SKILL.md`.
    #[serde(default)]
    pub skill_roots_home: Vec<String>,
    /// Project-relative skill folders to scan for `SKILL.md`.
    #[serde(default)]
    pub skill_roots_project: Vec<String>,
    /// Other harness IDs whose skill folders this harness also loads (e.g. OpenCode reads Claude's).
    #[serde(default)]
    pub reads_skill_roots_of: Vec<String>,
    /// If true, skip shared `~/.agents/skills` and `<project>/.agents/skills`.
    #[serde(default)]
    pub skips_shared_skill_roots: bool,
    /// If true, keep disk-scanned skills even when the agent reports a live command catalog.
    #[serde(default)]
    pub keep_scanned_skills: bool,
    /// If true, the harness itself parses `/name args` out of submitted message text.
    #[serde(default)]
    pub expands_slash_from_text: bool,
    /// If true, never offer disk-scanned skills (e.g. Hermes sends unknown `/word` as raw text).
    #[serde(default)]
    pub disables_scanned_skills: bool,
    /// Commands with no harness parser that the model understands as prose (e.g. Codex `["goal"]`).
    #[serde(default)]
    pub text_driven_commands: Vec<String>,
    /// Host-owned commands supported for this harness (e.g. `model`, `effort`, `plan`, `clear`, `new`, `stop`, `hosts`, `access`, `audit`, `kill`).
    #[serde(default = "default_host_commands")]
    pub host_commands: Vec<String>,
}

impl Default for CommandProfile {
    fn default() -> Self {
        Self {
            source: default_cmd_source(),
            acp_args: Vec::new(),
            at_rest: default_at_rest(),
            skill_prefix: default_skill_prefix(),
            skill_name_prefix: String::new(),
            skill_roots_home: Vec::new(),
            skill_roots_project: Vec::new(),
            reads_skill_roots_of: Vec::new(),
            skips_shared_skill_roots: false,
            keep_scanned_skills: true,
            expands_slash_from_text: false,
            disables_scanned_skills: false,
            text_driven_commands: Vec::new(),
            host_commands: default_host_commands(),
        }
    }
}

fn default_cmd_source() -> String {
    "none".to_string()
}

fn default_at_rest() -> String {
    "scan".to_string()
}

fn default_skill_prefix() -> String {
    "/".to_string()
}

fn default_host_commands() -> Vec<String> {
    vec![
        "new".into(),
        "clear".into(),
        "model".into(),
        "effort".into(),
        "plan".into(),
        "mcp".into(),
        "stop".into(),
        "hosts".into(),
        "access".into(),
        "audit".into(),
        "kill".into(),
    ]
}

fn default_version_args() -> Vec<String> {
    vec!["--version".to_string()]
}

fn default_adapter() -> String {
    "cli".to_string()
}

impl HarnessManifest {
    /// Load the bundled offline harness manifest.
    pub fn load_bundled() -> AppResult<Self> {
        Self::parse_toml(BUNDLED_HARNESSES_TOML)
    }

    /// Parse and validate a manifest TOML string.
    pub fn parse_toml(raw: &str) -> AppResult<Self> {
        let manifest: Self = toml::from_str(raw)
            .map_err(|e| AppError::InvalidInput(format!("Invalid harness manifest TOML: {e}")))?;
        if manifest.schema_version != 1 {
            return Err(AppError::InvalidInput(format!(
                "Unsupported harness manifest schema_version {}",
                manifest.schema_version
            )));
        }
        Ok(manifest)
    }
}

/// Return current OS key used in manifest `os` arrays (`"linux"`, `"macos"`, `"windows"`).
pub fn current_os_key() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

/// Extract the first `X.Y.Z` semantic version substring from a CLI `--version` output.
pub fn extract_version_string(output: &str) -> Option<String> {
    let bytes = output.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            let mut dots = 0usize;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                if bytes[i] == b'.' {
                    dots += 1;
                }
                i += 1;
            }
            let cand = output[start..i].trim_end_matches('.');
            let parts: Vec<&str> = cand.split('.').collect();
            if dots >= 1
                && parts.len() >= 2
                && parts.len() <= 3
                && parts
                    .iter()
                    .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            {
                return Some(cand.to_string());
            }
        } else {
            i += 1;
        }
    }
    None
}

/// Compare `found` version against `min_required` (e.g. `"22.19.0"`). Returns `true` if `found >= min`.
pub fn version_meets_min(found: &str, min_required: &str) -> bool {
    let parse_tuple = |v: &str| -> (u64, u64, u64) {
        let mut it = v
            .trim_start_matches('v')
            .split('.')
            .filter_map(|s| s.parse::<u64>().ok());
        (
            it.next().unwrap_or(0),
            it.next().unwrap_or(0),
            it.next().unwrap_or(0),
        )
    };
    parse_tuple(found) >= parse_tuple(min_required)
}

/// Infer which install method likely produced `binary_path` so the Hub can offer matching
/// update/uninstall commands.
pub fn infer_install_method_from_path(
    binary_path: &Path,
    npm_prefix: Option<&Path>,
) -> &'static str {
    let norm = binary_path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();

    if let Some(prefix) = npm_prefix {
        let p_norm = prefix
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        if !p_norm.is_empty() && norm.starts_with(&p_norm) {
            return "npm";
        }
    }

    if norm.contains("/opt/homebrew/")
        || norm.contains("/cellar/")
        || norm.contains("/homebrew/")
        || norm.contains("/linuxbrew/")
    {
        return "homebrew";
    }
    if norm.contains("/.bun/") {
        return "bun";
    }
    if norm.contains("/mise/") || norm.contains("/.local/share/mise/") {
        return "mise";
    }
    if norm.contains("/nix/store/") || norm.contains("/.nix-profile/") {
        return "nix";
    }
    if norm.contains("/node_modules/")
        || norm.contains("/npm/")
        || norm.contains("/.npm-global/")
        || norm.contains("/.nvm/")
        || norm.contains("/fnm/")
    {
        return "npm";
    }
    if norm.contains("/scoop/") {
        return "scoop";
    }
    if norm.contains("/winget/") || norm.contains("/microsoft/winget/") {
        return "winget";
    }
    if norm.contains("/.opencode/bin/") || norm.contains("/.local/bin/") {
        return "native";
    }
    if norm == "/usr/bin/opencode" || norm.starts_with("/usr/bin/") {
        return "system-package";
    }
    "unknown"
}

/// Verify a raw Ed25519 signature (base64-encoded 64-byte signature) over `manifest_bytes`
/// against a pinned 32-byte Ed25519 public key. Used when loading optional signed remote manifests.
pub fn verify_manifest_ed25519_signature(
    manifest_bytes: &[u8],
    sig_b64: &str,
    pubkey_bytes: &[u8; 32],
) -> bool {
    use base64::Engine as _;
    let Ok(sig) = base64::engine::general_purpose::STANDARD.decode(sig_b64.trim()) else {
        return false;
    };
    if sig.len() != 64 {
        return false;
    }
    let key = russh::keys::ssh_key::public::Ed25519PublicKey(*pubkey_bytes);
    let Ok(sig_arr): Result<[u8; 64], _> = sig.try_into() else {
        return false;
    };
    // Verify via ssh-key / ed25519_dalek verifier re-exported by russh::keys
    use russh::keys::ssh_key::public::KeyData;
    let pub_key = russh::keys::PublicKey::new(KeyData::Ed25519(key), "");
    let ssh_sig = russh::keys::ssh_key::Signature::new(
        russh::keys::ssh_key::Algorithm::Ed25519,
        sig_arr.to_vec(),
    );
    match ssh_sig {
        Ok(s) => {
            use russh::keys::signature::Verifier as _;
            pub_key.key_data().verify(manifest_bytes, &s).is_ok()
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_manifest_parses_all_six_harnesses_with_provenance() {
        let m = HarnessManifest::load_bundled().expect("load bundled harnesses.toml");
        assert_eq!(m.schema_version, 1);
        assert_eq!(m.harnesses.len(), 6);
        let ids: Vec<&str> = m.harnesses.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "claude-code",
                "codex",
                "opencode",
                "pi",
                "omp",
                "antigravity-cli"
            ]
        );
        for h in &m.harnesses {
            assert!(!h.sources.is_empty(), "{} missing sources", h.id);
            assert!(!h.verified_at.is_empty(), "{} missing verified_at", h.id);
            assert!(!h.binaries.is_empty(), "{} missing binaries", h.id);
            assert!(
                !h.install_methods.is_empty(),
                "{} missing install_methods",
                h.id
            );
            // Unverified methods must never be marked recommended
            for im in &h.install_methods {
                if im.unverified {
                    assert!(
                        !im.recommended,
                        "{}/{} unverified cannot be recommended",
                        h.id, im.id
                    );
                }
            }
        }
    }

    #[test]
    fn extracts_semver_and_compares_minimum_versions() {
        assert_eq!(
            extract_version_string("claude 2.1.42 (Claude Code)").as_deref(),
            Some("2.1.42")
        );
        assert_eq!(
            extract_version_string("v22.19.1\n").as_deref(),
            Some("22.19.1")
        );
        assert_eq!(extract_version_string("no version here"), None);
        assert!(version_meets_min("22.19.0", "22.19.0"));
        assert!(version_meets_min("22.20.1", "22.19.0"));
        assert!(!version_meets_min("22.18.9", "22.19.0"));
        assert!(!version_meets_min("20.11.0", "22.19.0"));
    }

    #[test]
    fn infers_install_methods_from_fixture_paths() {
        assert_eq!(
            infer_install_method_from_path(Path::new("/home/alice/.local/bin/claude"), None),
            "native"
        );
        assert_eq!(
            infer_install_method_from_path(Path::new("/opt/homebrew/bin/codex"), None),
            "homebrew"
        );
        assert_eq!(
            infer_install_method_from_path(Path::new("/home/alice/.bun/bin/omp"), None),
            "bun"
        );
        assert_eq!(
            infer_install_method_from_path(
                Path::new("/home/alice/.local/share/mise/shims/opencode"),
                None
            ),
            "mise"
        );
        assert_eq!(
            infer_install_method_from_path(
                Path::new("/home/alice/.npm-global/bin/pi"),
                Some(Path::new("/home/alice/.npm-global"))
            ),
            "npm"
        );
        assert_eq!(
            infer_install_method_from_path(Path::new("/usr/bin/opencode"), None),
            "system-package"
        );
    }
}
