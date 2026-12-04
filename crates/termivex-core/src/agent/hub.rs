//! Agent Hub environment detector: resolves login-shell PATH, scans candidate
//! directories, checks prerequisites & package managers, probes versions with a
//! strict 3s timeout, flags conflicts, and checks auth env var presence (names only,
//! NEVER reading credential files or token values).

use crate::agent::manifest::{
    HarnessManifest, HarnessSpec, InstallMethodSpec, current_os_key, extract_version_string,
    infer_install_method_from_path, version_meets_min,
};
use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HarnessInstallStatus {
    Installed,
    NotInstalled,
    PrerequisiteMissing,
    Conflict,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrerequisiteCheck {
    pub id: String,
    pub label: String,
    pub satisfied: bool,
    pub optional: bool,
    pub found_version: Option<String>,
    pub min_version: Option<String>,
    pub install_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedHarness {
    pub spec: HarnessSpec,
    pub status: HarnessInstallStatus,
    pub binary_path: Option<PathBuf>,
    pub all_found_paths: Vec<PathBuf>,
    pub version: Option<String>,
    pub detected_method: Option<String>,
    pub conflicts: Vec<String>,
    pub prerequisites: Vec<PrerequisiteCheck>,
    pub supported_methods: Vec<InstallMethodSpec>,
    pub missing_dep_methods: Vec<(InstallMethodSpec, Vec<String>)>,
    /// Documented env vars that are currently set (NAMES ONLY — never values!).
    pub set_auth_env_vars: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HubDetectionReport {
    pub os: String,
    pub available_tools: HashMap<String, Option<String>>,
    pub harnesses: Vec<DetectedHarness>,
}

/// Detect all harnesses from the bundled manifest against the current machine.
pub fn detect_agent_hub() -> HubDetectionReport {
    let manifest = match HarnessManifest::load_bundled() {
        Ok(m) => m,
        Err(_) => {
            return HubDetectionReport {
                os: current_os_key().into(),
                available_tools: HashMap::new(),
                harnesses: Vec::new(),
            };
        }
    };
    let search_dirs = resolve_search_directories();
    let npm_prefix = detect_npm_global_prefix(&search_dirs);
    detect_agent_hub_internal(
        &manifest,
        &search_dirs,
        npm_prefix.as_deref(),
        current_os_key(),
        true,
    )
}

/// Testable core detector taking explicit search directories, npm prefix, and OS key
/// without scanning the host user's home candidate directories.
pub fn detect_agent_hub_with_dirs(
    manifest: &HarnessManifest,
    search_dirs: &[PathBuf],
    npm_prefix: Option<&Path>,
    os_key: &str,
) -> HubDetectionReport {
    detect_agent_hub_internal(manifest, search_dirs, npm_prefix, os_key, false)
}

fn detect_agent_hub_internal(
    manifest: &HarnessManifest,
    search_dirs: &[PathBuf],
    npm_prefix: Option<&Path>,
    os_key: &str,
    include_candidate_dirs: bool,
) -> HubDetectionReport {
    let tool_names = [
        "node", "npm", "bun", "git", "brew", "winget", "scoop", "mise", "pacman", "paru", "nix",
        "curl", "bash", "wsl",
    ];
    let mut available_tools: HashMap<String, Option<String>> = HashMap::new();
    for tool in tool_names {
        if let Some(bin_path) = find_binaries_in_dirs(tool, search_dirs).into_iter().next() {
            let ver = if matches!(tool, "node" | "bun" | "npm" | "git") {
                probe_binary_version(&bin_path, &["--version".to_string()])
            } else {
                None
            };
            available_tools.insert(tool.to_string(), ver);
        }
    }

    let mut detected = Vec::with_capacity(manifest.harnesses.len());
    for spec in &manifest.harnesses {
        detected.push(detect_single_harness(
            spec,
            search_dirs,
            npm_prefix,
            &available_tools,
            os_key,
            include_candidate_dirs,
        ));
    }

    HubDetectionReport {
        os: os_key.to_string(),
        available_tools,
        harnesses: detected,
    }
}

fn detect_single_harness(
    spec: &HarnessSpec,
    search_dirs: &[PathBuf],
    npm_prefix: Option<&Path>,
    available_tools: &HashMap<String, Option<String>>,
    os_key: &str,
    include_candidate_dirs: bool,
) -> DetectedHarness {
    let mut expanded_dirs: Vec<PathBuf> = search_dirs.to_vec();
    if include_candidate_dirs {
        let extra = if os_key == "windows" {
            &spec.candidate_dirs_windows
        } else {
            &spec.candidate_dirs_unix
        };
        for raw in extra {
            if let Some(p) = expand_candidate_dir(raw)
                && !expanded_dirs.iter().any(|d| d == &p)
            {
                expanded_dirs.push(p);
            }
        }
    }

    let mut raw_found_paths: Vec<PathBuf> = Vec::new();
    for bin in &spec.binaries {
        for p in find_binaries_in_dirs(bin, &expanded_dirs) {
            if !raw_found_paths.iter().any(|x| x == &p) {
                raw_found_paths.push(p);
            }
        }
    }

    let all_found_paths = deduplicate_install_paths(&raw_found_paths, &spec.binaries);
    let primary_path = all_found_paths.first().cloned();
    let version = primary_path
        .as_deref()
        .and_then(|p| probe_binary_version(p, &spec.version_args));
    let detected_method = primary_path
        .as_deref()
        .map(|p| infer_install_method_from_path(p, npm_prefix).to_string());

    let mut conflicts: Vec<String> = Vec::new();
    if all_found_paths.len() > 1 {
        let joined = all_found_paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        conflicts.push(format!(
            "Multiple `{}` binaries found ({joined}). Remove the older install so the right version runs.",
            spec.binaries.first().map(String::as_str).unwrap_or(&spec.id)
        ));
    }

    // Legacy npm package conflict detection (e.g. @mariozechner/pi-coding-agent, opencode-ai)
    if let Some(prefix) = npm_prefix {
        for legacy_pkg in &spec.legacy_npm_packages {
            let pkg_dir = prefix.join("lib").join("node_modules").join(legacy_pkg);
            let pkg_dir_win = prefix.join("node_modules").join(legacy_pkg);
            if pkg_dir.exists() || pkg_dir_win.exists() {
                let msg = spec.legacy_conflict_hint.clone().unwrap_or_else(|| {
                    format!(
                        "Legacy npm package `{legacy_pkg}` is installed and may conflict. Uninstall it first."
                    )
                });
                conflicts.push(msg);
            }
        }
    }

    // Prerequisites filtered by OS
    let mut prereqs = Vec::new();
    for pr in &spec.prerequisites {
        if !pr.os.iter().any(|o| o == os_key) {
            continue;
        }
        let found_entry = available_tools.get(&pr.check_bin);
        let (satisfied, found_ver) = match found_entry {
            Some(ver_opt) => {
                let ok = match (&pr.min_version, ver_opt) {
                    (Some(min_v), Some(found_v)) => version_meets_min(found_v, min_v),
                    (Some(_), None) => true,
                    (None, _) => true,
                };
                (ok, ver_opt.clone())
            }
            None => (false, None),
        };
        prereqs.push(PrerequisiteCheck {
            id: pr.id.clone(),
            label: pr.label.clone(),
            satisfied,
            optional: pr.optional,
            found_version: found_ver,
            min_version: pr.min_version.clone(),
            install_url: pr.install_url.clone(),
        });
    }

    // Install methods filtered by OS & prerequisite availability
    let mut supported_methods = Vec::new();
    let mut missing_dep_methods = Vec::new();
    for im in &spec.install_methods {
        if !im.os.iter().any(|o| o == os_key) {
            continue;
        }
        let missing: Vec<String> = im
            .needs
            .iter()
            .filter(|need| !available_tools.contains_key(need.as_str()))
            .cloned()
            .collect();
        if missing.is_empty() {
            supported_methods.push(im.clone());
        } else {
            missing_dep_methods.push((im.clone(), missing));
        }
    }
    supported_methods.sort_by_key(|m| !m.recommended);

    // Auth status: ONLY check env var presence (NAMES ONLY, NEVER read values or credential files!)
    let set_auth_env_vars: Vec<String> = spec
        .auth_env_vars
        .iter()
        .filter(|var| std::env::var_os(var).is_some_and(|v| !v.is_empty()))
        .cloned()
        .collect();

    let missing_required_prereq = prereqs.iter().any(|p| !p.optional && !p.satisfied);
    let status = if !conflicts.is_empty() {
        HarnessInstallStatus::Conflict
    } else if primary_path.is_some() {
        HarnessInstallStatus::Installed
    } else if missing_required_prereq && supported_methods.is_empty() {
        HarnessInstallStatus::PrerequisiteMissing
    } else {
        HarnessInstallStatus::NotInstalled
    };

    DetectedHarness {
        spec: spec.clone(),
        status,
        binary_path: primary_path,
        all_found_paths,
        version,
        detected_method,
        conflicts,
        prerequisites: prereqs,
        supported_methods,
        missing_dep_methods,
        set_auth_env_vars,
    }
}

/// Resolve the real user PATH (including login-shell PATH on Unix so GUI desktop launches
/// see nvm/mise/brew/local bins) merged with standard candidate directories.
pub fn resolve_search_directories() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut push_dir = |p: PathBuf| {
        if !p.as_os_str().is_empty() && seen.insert(p.clone()) {
            dirs.push(p);
        }
    };

    if let Some(env_path) = std::env::var_os("PATH") {
        for p in std::env::split_paths(&env_path) {
            push_dir(p);
        }
    }

    #[cfg(unix)]
    {
        if let Some(shell_path) = read_unix_login_shell_path() {
            for p in std::env::split_paths(&shell_path) {
                push_dir(p);
            }
        }
        for cand in [
            "~/.local/bin",
            "~/.opencode/bin",
            "~/.bun/bin",
            "~/.npm-global/bin",
            "~/.local/share/mise/shims",
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/usr/bin",
        ] {
            if let Some(p) = expand_candidate_dir(cand) {
                push_dir(p);
            }
        }
    }

    #[cfg(windows)]
    {
        for cand in [
            "%USERPROFILE%\\.local\\bin",
            "%USERPROFILE%\\.opencode\\bin",
            "%USERPROFILE%\\.bun\\bin",
            "%APPDATA%\\npm",
        ] {
            if let Some(p) = expand_candidate_dir(cand) {
                push_dir(p);
            }
        }
    }

    dirs
}

#[cfg(unix)]
fn read_unix_login_shell_path() -> Option<String> {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "/bin/sh".into());
    let mut child = Command::new(&shell)
        .args(["-l", "-c", "printf '__TVX_PATH__%s__TVX_END__' \"$PATH\""])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let start = Instant::now();
    loop {
        if let Ok(Some(_)) = child.try_wait() {
            let out = child.wait_with_output().ok()?;
            let s = String::from_utf8_lossy(&out.stdout);
            let (_, after) = s.split_once("__TVX_PATH__")?;
            let (path_val, _) = after.split_once("__TVX_END__")?;
            return Some(path_val.to_string());
        }
        if start.elapsed() >= Duration::from_secs(2) {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn detect_npm_global_prefix(search_dirs: &[PathBuf]) -> Option<PathBuf> {
    let npm = find_binaries_in_dirs("npm", search_dirs)
        .into_iter()
        .next()?;
    let out = run_command_with_timeout(&npm, &["prefix", "-g"], Duration::from_secs(2))?;
    let trimmed = out.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

fn expand_candidate_dir(raw: &str) -> Option<PathBuf> {
    if let Some(rest) = raw.strip_prefix("~/") {
        let home = directories::BaseDirs::new()?.home_dir().to_path_buf();
        return Some(home.join(rest));
    }
    if raw.contains("%USERPROFILE%") {
        let home = std::env::var("USERPROFILE").ok().or_else(|| {
            directories::BaseDirs::new().map(|b| b.home_dir().to_string_lossy().to_string())
        })?;
        return Some(PathBuf::from(raw.replace("%USERPROFILE%", &home)));
    }
    if raw.contains("%APPDATA%") {
        let appdata = std::env::var("APPDATA").ok()?;
        return Some(PathBuf::from(raw.replace("%APPDATA%", &appdata)));
    }
    Some(PathBuf::from(raw))
}

/// Find every executable copy of `bin_name` across `search_dirs` (canonicalizing symlinks to avoid dupes).
pub fn find_binaries_in_dirs(bin_name: &str, search_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut seen_canon: HashSet<PathBuf> = HashSet::new();

    let candidates: Vec<String> = if cfg!(windows) {
        vec![
            format!("{bin_name}.exe"),
            format!("{bin_name}.cmd"),
            format!("{bin_name}.bat"),
            bin_name.to_string(),
        ]
    } else {
        vec![bin_name.to_string()]
    };

    for dir in search_dirs {
        for name in &candidates {
            let full = dir.join(name);
            if full.is_file() && is_executable_file(&full) {
                let canon = std::fs::canonicalize(&full).unwrap_or_else(|_| full.clone());
                if seen_canon.insert(canon) {
                    found.push(full);
                }
            }
        }
    }
    found
}

fn is_executable_file(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

fn probe_binary_version(bin: &Path, args: &[String]) -> Option<String> {
    let str_args: Vec<&str> = args.iter().map(String::as_str).collect();
    let raw = run_command_with_timeout(bin, &str_args, VERSION_PROBE_TIMEOUT)?;
    extract_version_string(&raw)
}

fn run_command_with_timeout(bin: &Path, args: &[&str], timeout: Duration) -> Option<String> {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        if let Ok(Some(_)) = child.try_wait() {
            let out = child.wait_with_output().ok()?;
            let mut combined = String::from_utf8_lossy(&out.stdout).to_string();
            if combined.trim().is_empty() {
                combined = String::from_utf8_lossy(&out.stderr).to_string();
            }
            return Some(combined);
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Collapse duplicate paths that belong to the same single installation:
/// - symlinks resolving to the same canonical target
/// - version-manager shim + install + command-wrapper triples (`mise`, `asdf`, `volta`, `nvm`, `fnm`)
/// - Homebrew Cellar + bin links
/// - multiple alias binaries in the same install directory (e.g. `agy` + `antigravity`)
fn deduplicate_install_paths(paths: &[PathBuf], preferred_bins: &[String]) -> Vec<PathBuf> {
    let mut groups: Vec<(String, PathBuf)> = Vec::new();
    let mut seen_canonical: HashSet<PathBuf> = HashSet::new();

    for p in paths {
        let canonical = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
        if !seen_canonical.insert(canonical.clone()) {
            continue;
        }
        let key = install_group_key(p, &canonical);
        if let Some((_, existing)) = groups.iter_mut().find(|(k, _)| k == &key) {
            if path_preference_rank(p, preferred_bins)
                < path_preference_rank(existing, preferred_bins)
            {
                *existing = p.clone();
            }
        } else {
            groups.push((key, p.clone()));
        }
    }

    groups.into_iter().map(|(_, p)| p).collect()
}

fn install_group_key(raw: &Path, canonical: &Path) -> String {
    let norm = raw
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    let cnorm = canonical
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();

    for s in [&norm, &cnorm] {
        if s.contains("/mise/shims/")
            || s.contains("/mise/installs/")
            || s.contains("/mise/command-wrappers/")
        {
            return "vm:mise".to_string();
        }
        if s.contains("/.asdf/shims/") || s.contains("/.asdf/installs/") {
            return "vm:asdf".to_string();
        }
        if s.contains("/.volta/bin/") || s.contains("/.volta/tools/") {
            return "vm:volta".to_string();
        }
        if s.contains("/.nvm/versions/") {
            return "vm:nvm".to_string();
        }
        if s.contains("/.fnm/") {
            return "vm:fnm".to_string();
        }
        if s.contains("/opt/homebrew/")
            || s.contains("/linuxbrew/")
            || s.contains("/homebrew/cellar/")
        {
            return "pm:homebrew".to_string();
        }
    }

    // Group alias binaries that live inside the exact same install directory
    canonical
        .parent()
        .map(|d| format!("dir:{}", d.to_string_lossy()))
        .unwrap_or_else(|| format!("file:{cnorm}"))
}

fn path_preference_rank(path: &Path, preferred_bins: &[String]) -> (u8, usize) {
    let norm = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    // Prefer real installed binaries over shims/command-wrappers so version probe & launch are fastest
    let kind_rank = if norm.contains("/shims/") {
        2
    } else if norm.contains("/command-wrappers/") {
        1
    } else {
        0
    };
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .trim_end_matches(".exe");
    let bin_rank = preferred_bins
        .iter()
        .position(|b| b.eq_ignore_ascii_case(file_name))
        .unwrap_or(preferred_bins.len());
    (kind_rank, bin_rank)
}

/// Fetch an official install script over HTTPS for read-only preview ("View Script" button).
pub async fn fetch_install_script_preview(url: &str) -> AppResult<String> {
    if !url.starts_with("https://") {
        return Err(AppError::InvalidInput(
            "Only HTTPS script URLs can be previewed.".into(),
        ));
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent(format!("termivex/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| AppError::InvalidInput(format!("HTTP client error: {e}")))?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| AppError::InvalidInput(format!("Could not fetch script: {e}")))?;
    if !resp.status().is_success() {
        return Err(AppError::InvalidInput(format!(
            "HTTP {} fetching script",
            resp.status()
        )));
    }
    let text = resp
        .text()
        .await
        .map_err(|e| AppError::InvalidInput(format!("Could not read script body: {e}")))?;
    Ok(text.chars().take(32_000).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[cfg(unix)]
    fn make_fake_bin(dir: &Path, name: &str, version_output: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\necho \"{version_output}\"\n")).unwrap();
        let mut perms = std::fs::metadata(&p).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&p, perms).unwrap();
        p
    }

    #[cfg(unix)]
    #[test]
    fn detects_installed_missing_conflict_and_prereq_states_from_fixtures() {
        let root = std::env::temp_dir().join(format!("termivex-hub-{}", Uuid::new_v4()));
        let bin1 = root.join(".local/bin");
        let bin2 = root.join("opt/homebrew/bin");
        let npm_prefix = root.join("npm-global");

        // Installed single binary: claude 2.1.10
        make_fake_bin(&bin1, "claude", "2.1.10 (Claude Code)");
        // Conflict: two copies of opencode
        make_fake_bin(&bin1, "opencode", "2.0.1");
        make_fake_bin(&bin2, "opencode", "1.4.0");
        // Legacy npm package conflict for pi
        std::fs::create_dir_all(npm_prefix.join("lib/node_modules/@mariozechner/pi-coding-agent"))
            .unwrap();
        // Old node (18.0.0) -> gemini-cli requires Node >= 20; curl present -> codex ready to install
        make_fake_bin(&bin1, "node", "v18.0.0");
        make_fake_bin(&bin1, "curl", "curl 8.5.0");

        let manifest = HarnessManifest::load_bundled().unwrap();
        let report = detect_agent_hub_with_dirs(
            &manifest,
            &[bin1.clone(), bin2.clone()],
            Some(&npm_prefix),
            "linux",
        );

        let by_id = |id: &str| {
            report
                .harnesses
                .iter()
                .find(|h| h.spec.id == id)
                .unwrap()
                .clone()
        };

        let claude = by_id("claude-code");
        assert_eq!(claude.status, HarnessInstallStatus::Installed);
        assert_eq!(claude.version.as_deref(), Some("2.1.10"));
        assert_eq!(claude.detected_method.as_deref(), Some("native"));

        let opencode = by_id("opencode");
        assert_eq!(opencode.status, HarnessInstallStatus::Conflict);
        assert_eq!(opencode.all_found_paths.len(), 2);

        let pi = by_id("pi");
        assert_eq!(pi.status, HarnessInstallStatus::Conflict);
        assert!(pi.conflicts[0].contains("@mariozechner/pi-coding-agent"));

        let agy = by_id("antigravity-cli");
        assert_eq!(agy.status, HarnessInstallStatus::NotInstalled);

        let codex = by_id("codex");
        assert_eq!(codex.status, HarnessInstallStatus::NotInstalled);

        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn mise_shims_installs_and_alias_binaries_do_not_trigger_false_conflict() {
        let root = std::env::temp_dir().join(format!("termivex-mise-{}", Uuid::new_v4()));
        let mise_shims = root.join(".local/share/mise/shims");
        let mise_wrappers = root.join(".local/share/mise/command-wrappers/bin");
        let mise_opencode =
            root.join(".local/share/mise/installs/opencode/latest/node_modules/.bin");
        let mise_agy = root.join(".local/share/mise/installs/antigravity-cli/1.5.22");

        make_fake_bin(&mise_shims, "opencode", "2.0.1");
        make_fake_bin(&mise_opencode, "opencode", "2.0.1");
        make_fake_bin(&mise_wrappers, "opencode", "2.0.1");
        // Both alias binaries (`agy` and `antigravity`) in the same install dir
        make_fake_bin(&mise_agy, "agy", "1.5.23");
        make_fake_bin(&mise_agy, "antigravity", "1.5.23");
        make_fake_bin(&mise_shims, "agy", "1.5.23");

        let manifest = HarnessManifest::load_bundled().unwrap();
        let report = detect_agent_hub_with_dirs(
            &manifest,
            &[
                mise_shims,
                mise_wrappers,
                mise_opencode.clone(),
                mise_agy.clone(),
            ],
            None,
            "linux",
        );

        let opencode = report
            .harnesses
            .iter()
            .find(|h| h.spec.id == "opencode")
            .unwrap();
        assert_eq!(opencode.status, HarnessInstallStatus::Installed);
        assert!(opencode.conflicts.is_empty());
        assert_eq!(opencode.all_found_paths.len(), 1);
        assert_eq!(
            opencode.binary_path.as_deref(),
            Some(mise_opencode.join("opencode").as_path())
        );

        let agy = report
            .harnesses
            .iter()
            .find(|h| h.spec.id == "antigravity-cli")
            .unwrap();
        assert_eq!(agy.status, HarnessInstallStatus::Installed);
        assert!(agy.conflicts.is_empty());
        assert_eq!(agy.all_found_paths.len(), 1);
        assert_eq!(
            agy.binary_path.as_deref(),
            Some(mise_agy.join("agy").as_path())
        );

        let _ = std::fs::remove_dir_all(root);
    }
}
