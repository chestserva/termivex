//! Unified SSH client importer supporting OpenSSH (`~/.ssh/config`), PuTTY,
//! MobaXterm (`.mxtsessions`), and WindTerm (`user.sessions`).
//!
//! Security invariants:
//! - Passwords (if a source carries any) are encrypted directly into `VaultDb`
//!   via ChaCha20-Poly1305 and are NEVER logged or printed in preview/report text.
//! - Keys imported into the Keychain are deduplicated by SHA-256 fingerprint.
//! - Duplicate hosts are matched by normalized `(address, port, username)` so
//!   importing the same source twice creates zero duplicates.

pub mod mobaxterm;
pub mod putty;
pub mod ssh_config;
pub mod windterm;

use crate::crypto::inspect_private_key;
use crate::db::{HostInput, VaultDb};
use crate::error::AppResult;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportSource {
    SshConfig,
    Putty,
    MobaXterm,
    WindTerm,
}

impl ImportSource {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::SshConfig => "OpenSSH Config",
            Self::Putty => "PuTTY Sessions",
            Self::MobaXterm => "MobaXterm Bookmarks",
            Self::WindTerm => "WindTerm Sessions",
        }
    }

    pub fn file_hint(self) -> &'static str {
        match self {
            Self::SshConfig => "~/.ssh/config (supports Include, ProxyJump, IdentityFile)",
            Self::Putty => "Windows .reg export or ~/.putty/sessions/ folder",
            Self::MobaXterm => ".mxtsessions or MobaXterm.ini export",
            Self::WindTerm => "user.sessions JSON file",
        }
    }

    pub fn default_path(self) -> Option<PathBuf> {
        match self {
            Self::SshConfig => ssh_config::default_ssh_config_path().filter(|p| p.exists()),
            Self::Putty => putty::default_putty_sessions_dir(),
            Self::MobaXterm | Self::WindTerm => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyImportMode {
    /// Read OpenSSH PEM key from disk and store encrypted in Vault Keychain (deduped by fingerprint).
    ImportIntoKeychain,
    /// Link the key by filesystem path on the host without copying private key bytes into SQLite.
    LinkByPath,
    /// Import host metadata only without importing or linking key files.
    SkipKeys,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DuplicateStatus {
    Unique,
    ExistingInVault { existing_label: String },
    DuplicateInBatch,
}

#[derive(Clone)]
pub struct ImportCandidate {
    pub source_id: String,
    pub label: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub group_name: Option<String>,
    pub tags: Vec<String>,
    pub identity_file_path: Option<String>,
    pub proxy_jump: Option<String>,
    pub proxy_command: Option<String>,
    /// Optional password — deliberately omitted from `Debug` output to prevent secret leakage.
    pub password: Option<String>,
    pub key_warning: Option<String>,
}

impl std::fmt::Debug for ImportCandidate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportCandidate")
            .field("source_id", &self.source_id)
            .field("label", &self.label)
            .field("address", &self.address)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("group_name", &self.group_name)
            .field("tags", &self.tags)
            .field("identity_file_path", &self.identity_file_path)
            .field("proxy_jump", &self.proxy_jump)
            .field("proxy_command", &self.proxy_command)
            .field("has_password", &self.password.is_some())
            .field("key_warning", &self.key_warning)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportSkipped {
    pub label: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedSource {
    pub candidates: Vec<ImportCandidate>,
    pub skipped: Vec<ImportSkipped>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PreviewHostEntry {
    pub candidate: ImportCandidate,
    pub duplicate_status: DuplicateStatus,
    pub selected: bool,
}

#[derive(Debug, Clone)]
pub struct ImportPreview {
    pub source: ImportSource,
    pub source_path: String,
    pub entries: Vec<PreviewHostEntry>,
    pub skipped_on_parse: Vec<ImportSkipped>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ImportOptions {
    pub dry_run: bool,
    pub key_mode: KeyImportMode,
    pub create_groups: bool,
    /// Indices into `ImportPreview::entries` selected by the user.
    pub selected_indices: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportOutcomeKind {
    Imported,
    Skipped,
    Failed,
}

#[derive(Debug, Clone)]
pub struct ImportItemOutcome {
    pub label: String,
    pub target: String,
    pub kind: ImportOutcomeKind,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct ImportReport {
    pub dry_run: bool,
    pub imported: usize,
    pub skipped: usize,
    pub failed: usize,
    pub keys_imported: usize,
    pub groups_created: usize,
    pub items: Vec<ImportItemOutcome>,
}

/// Normalize `(address, port, username)` for duplicate detection.
pub fn dedup_key(address: &str, port: u16, username: &str) -> (String, u16, String) {
    (
        address.trim().to_ascii_lowercase(),
        port,
        username.trim().to_string(),
    )
}

/// Parse a source file/folder and annotate duplicates against `db`.
pub fn preview_import(db: &VaultDb, source: ImportSource, path: &Path) -> AppResult<ImportPreview> {
    let parsed = match source {
        ImportSource::SshConfig => ssh_config::parse_for_import(path)?,
        ImportSource::Putty => putty::parse_for_import(path)?,
        ImportSource::MobaXterm => mobaxterm::parse_for_import(path)?,
        ImportSource::WindTerm => windterm::parse_for_import(path)?,
    };

    build_preview_from_parsed(db, source, path.to_string_lossy().to_string(), parsed)
}

pub fn build_preview_from_parsed(
    db: &VaultDb,
    source: ImportSource,
    source_path: String,
    parsed: ParsedSource,
) -> AppResult<ImportPreview> {
    let existing = db.list_host_summaries()?;
    let mut existing_map: HashMap<(String, u16, String), String> = HashMap::new();
    for h in existing {
        existing_map.insert(dedup_key(&h.address, h.port, &h.username), h.label);
    }

    let mut seen_in_batch: HashSet<(String, u16, String)> = HashSet::new();
    let mut entries = Vec::with_capacity(parsed.candidates.len());

    for cand in parsed.candidates {
        let key = dedup_key(&cand.address, cand.port, &cand.username);
        let duplicate_status = if let Some(existing_label) = existing_map.get(&key) {
            DuplicateStatus::ExistingInVault {
                existing_label: existing_label.clone(),
            }
        } else if !seen_in_batch.insert(key) {
            DuplicateStatus::DuplicateInBatch
        } else {
            DuplicateStatus::Unique
        };

        let selected = duplicate_status == DuplicateStatus::Unique;
        entries.push(PreviewHostEntry {
            candidate: cand,
            duplicate_status,
            selected,
        });
    }

    Ok(ImportPreview {
        source,
        source_path,
        entries,
        skipped_on_parse: parsed.skipped,
        warnings: parsed.warnings,
    })
}

/// Execute (or dry-run) importing selected entries from `preview` into `db`.
pub fn execute_import(
    db: &VaultDb,
    preview: &ImportPreview,
    options: &ImportOptions,
) -> AppResult<ImportReport> {
    let mut report = ImportReport {
        dry_run: options.dry_run,
        imported: 0,
        skipped: 0,
        failed: 0,
        keys_imported: 0,
        groups_created: 0,
        items: Vec::new(),
    };

    // Include parser-skipped entries in the final report for full transparency
    for sk in &preview.skipped_on_parse {
        report.skipped += 1;
        report.items.push(ImportItemOutcome {
            label: sk.label.clone(),
            target: String::new(),
            kind: ImportOutcomeKind::Skipped,
            reason: sk.reason.clone(),
        });
    }

    let selected_set: HashSet<usize> = options.selected_indices.iter().copied().collect();

    // Snapshot existing vault state for duplicate + ProxyJump resolution
    let existing_hosts = db.list_host_summaries()?;
    let mut existing_by_tuple: HashMap<(String, u16, String), String> = HashMap::new();
    let mut host_id_by_alias: HashMap<String, String> = HashMap::new();
    for h in &existing_hosts {
        existing_by_tuple.insert(dedup_key(&h.address, h.port, &h.username), h.label.clone());
        host_id_by_alias.insert(h.label.to_ascii_lowercase(), h.id.clone());
        host_id_by_alias.insert(h.address.to_ascii_lowercase(), h.id.clone());
    }

    let mut group_id_cache: HashMap<String, String> = HashMap::new();
    for g in db.list_groups()? {
        group_id_cache.insert(g.name.to_ascii_lowercase(), g.id);
    }

    let mut key_id_by_fingerprint: HashMap<String, String> = HashMap::new();
    for k in db.list_ssh_keys()? {
        key_id_by_fingerprint.insert(k.fingerprint, k.id);
    }

    let mut pending_jumps: Vec<(String, String)> = Vec::new();
    let mut planned_batch_keys: HashSet<(String, u16, String)> = HashSet::new();

    for (idx, entry) in preview.entries.iter().enumerate() {
        let cand = &entry.candidate;
        let target = format!("{}@{}:{}", cand.username, cand.address, cand.port);

        if !selected_set.contains(&idx) {
            let reason = match &entry.duplicate_status {
                DuplicateStatus::ExistingInVault { existing_label } => {
                    format!("Duplicate of existing Vault host '{existing_label}'")
                }
                DuplicateStatus::DuplicateInBatch => "Duplicate entry in import batch".into(),
                DuplicateStatus::Unique => "Deselected by user".into(),
            };
            report.skipped += 1;
            report.items.push(ImportItemOutcome {
                label: cand.label.clone(),
                target,
                kind: ImportOutcomeKind::Skipped,
                reason,
            });
            continue;
        }

        let tuple = dedup_key(&cand.address, cand.port, &cand.username);
        if let Some(existing_label) = existing_by_tuple.get(&tuple) {
            report.skipped += 1;
            report.items.push(ImportItemOutcome {
                label: cand.label.clone(),
                target,
                kind: ImportOutcomeKind::Skipped,
                reason: format!("Already exists in Vault as '{existing_label}'"),
            });
            continue;
        }
        if !planned_batch_keys.insert(tuple.clone()) {
            report.skipped += 1;
            report.items.push(ImportItemOutcome {
                label: cand.label.clone(),
                target,
                kind: ImportOutcomeKind::Skipped,
                reason: "Duplicate within selected batch".into(),
            });
            continue;
        }

        // Resolve or create group
        let mut group_id: Option<String> = None;
        if options.create_groups
            && let Some(ref gname) = cand.group_name
            && !gname.trim().is_empty()
        {
            let lower = gname.trim().to_ascii_lowercase();
            if let Some(existing_gid) = group_id_cache.get(&lower) {
                group_id = Some(existing_gid.clone());
            } else if options.dry_run {
                let fake_id = format!("dry-group-{lower}");
                group_id_cache.insert(lower, fake_id.clone());
                group_id = Some(fake_id);
                report.groups_created += 1;
            } else {
                match db.save_group(
                    None,
                    gname.trim().to_string(),
                    "server".into(),
                    "#d97757".into(),
                ) {
                    Ok(saved_g) => {
                        group_id_cache.insert(lower, saved_g.id.clone());
                        group_id = Some(saved_g.id);
                        report.groups_created += 1;
                    }
                    Err(e) => {
                        report.failed += 1;
                        report.items.push(ImportItemOutcome {
                            label: cand.label.clone(),
                            target,
                            kind: ImportOutcomeKind::Failed,
                            reason: format!("Failed to create group '{}': {e}", gname),
                        });
                        continue;
                    }
                }
            }
        }

        // Resolve SSH key according to user's KeyImportMode
        let mut auth_method = if cand.password.is_some() {
            "password".to_string()
        } else if cand.identity_file_path.is_some() && options.key_mode != KeyImportMode::SkipKeys {
            "key".to_string()
        } else {
            "password".to_string()
        };
        let mut ssh_key_id: Option<String> = None;
        let mut linked_key_path: Option<String> = None;
        let mut key_note: Option<String> = None;

        if let Some(ref raw_key_path) = cand.identity_file_path {
            match options.key_mode {
                KeyImportMode::SkipKeys => {}
                KeyImportMode::LinkByPath => {
                    linked_key_path = Some(raw_key_path.clone());
                    auth_method = "key".to_string();
                }
                KeyImportMode::ImportIntoKeychain => {
                    match resolve_or_import_key(
                        db,
                        raw_key_path,
                        &cand.label,
                        options.dry_run,
                        &mut key_id_by_fingerprint,
                        &mut report.keys_imported,
                    ) {
                        KeyResolution::Imported(kid) | KeyResolution::Reused(kid) => {
                            ssh_key_id = Some(kid);
                            auth_method = "key".to_string();
                        }
                        KeyResolution::FallbackLink(note) => {
                            // Never fail the host import just because a key is .ppk or passphrase-locked
                            linked_key_path = Some(raw_key_path.clone());
                            auth_method = "key".to_string();
                            key_note = Some(note);
                        }
                    }
                }
            }
        }

        if options.dry_run {
            let dry_id = format!("dry-host-{idx}");
            host_id_by_alias.insert(cand.label.to_ascii_lowercase(), dry_id.clone());
            host_id_by_alias.insert(cand.address.to_ascii_lowercase(), dry_id);
            report.imported += 1;
            report.items.push(ImportItemOutcome {
                label: cand.label.clone(),
                target,
                kind: ImportOutcomeKind::Imported,
                reason: key_note
                    .map(|n| format!("Would import ({n})"))
                    .unwrap_or_else(|| "Would import".into()),
            });
            continue;
        }

        let input = HostInput {
            id: None,
            label: cand.label.clone(),
            address: cand.address.clone(),
            port: cand.port,
            username: cand.username.clone(),
            auth_method,
            password: cand.password.clone(),
            ssh_key_id,
            identity_file_path: linked_key_path,
            jump_host_id: None,
            proxy_command: cand.proxy_command.clone(),
            group_id,
            tags: cand.tags.clone(),
            startup_command: None,
            auto_reconnect: true,
            keepalive_interval_secs: None,
            multiplexer: None,
            multiplexer_session: None,
            status_bar_enabled: true,
            status_poll_secs: None,
            forward_agent: false,
            agent_access: "none".into(),
        };

        match db.save_host(input) {
            Ok(saved) => {
                existing_by_tuple.insert(tuple, saved.label.clone());
                host_id_by_alias.insert(saved.label.to_ascii_lowercase(), saved.id.clone());
                host_id_by_alias.insert(saved.address.to_ascii_lowercase(), saved.id.clone());
                if let Some(ref jump) = cand.proxy_jump {
                    pending_jumps.push((saved.id.clone(), jump.clone()));
                }
                report.imported += 1;
                report.items.push(ImportItemOutcome {
                    label: saved.label,
                    target,
                    kind: ImportOutcomeKind::Imported,
                    reason: key_note
                        .map(|n| format!("Imported ({n})"))
                        .unwrap_or_else(|| "Imported".into()),
                });
            }
            Err(e) => {
                report.failed += 1;
                report.items.push(ImportItemOutcome {
                    label: cand.label.clone(),
                    target,
                    kind: ImportOutcomeKind::Failed,
                    reason: e.to_string(),
                });
            }
        }
    }

    // Pass 2: link ProxyJump chains now that all selected hosts exist in Vault
    if !options.dry_run {
        for (host_id, jump_spec) in pending_jumps {
            // For chained `ProxyJump a,b`, link the final jump target `b` or first alias `a`
            let hop_alias = jump_spec
                .split(',')
                .next_back()
                .unwrap_or(&jump_spec)
                .trim();
            let hop_host = hop_alias
                .rsplit_once('@')
                .map(|(_, h)| h)
                .unwrap_or(hop_alias)
                .split(':')
                .next()
                .unwrap_or(hop_alias)
                .trim()
                .to_ascii_lowercase();
            if let Some(jump_id) = host_id_by_alias.get(&hop_host)
                && jump_id != &host_id
            {
                let _ = db.set_host_jump(&host_id, Some(jump_id));
            }
        }
    }

    Ok(report)
}

enum KeyResolution {
    Imported(String),
    Reused(String),
    FallbackLink(String),
}

fn resolve_or_import_key(
    db: &VaultDb,
    raw_path: &str,
    host_label: &str,
    dry_run: bool,
    fingerprint_cache: &mut HashMap<String, String>,
    keys_imported_counter: &mut usize,
) -> KeyResolution {
    if raw_path.to_ascii_lowercase().ends_with(".ppk") {
        return KeyResolution::FallbackLink(
            "PuTTY .ppk key skipped — convert to OpenSSH PEM via puttygen".into(),
        );
    }

    let expanded = expand_key_path(raw_path);
    let pem = match std::fs::read_to_string(&expanded) {
        Ok(s) => s,
        Err(_) => {
            return KeyResolution::FallbackLink(format!(
                "Key not found on disk ({raw_path}); linked by path"
            ));
        }
    };

    let (_alg, _pub_key, fingerprint) = match inspect_private_key(&pem, None) {
        Ok(info) => info,
        Err(_) => {
            return KeyResolution::FallbackLink(
                "Passphrase-protected or unsupported key; linked by path".into(),
            );
        }
    };

    if let Some(existing_id) = fingerprint_cache.get(&fingerprint) {
        return KeyResolution::Reused(existing_id.clone());
    }

    if dry_run {
        let fake_id = format!("dry-key-{fingerprint}");
        fingerprint_cache.insert(fingerprint, fake_id.clone());
        *keys_imported_counter += 1;
        return KeyResolution::Imported(fake_id);
    }

    let key_label = expanded
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| format!("{n} (imported)"))
        .unwrap_or_else(|| format!("{host_label} key"));

    match db.import_ssh_key(key_label, pem, None) {
        Ok(rec) => {
            fingerprint_cache.insert(rec.fingerprint, rec.id.clone());
            *keys_imported_counter += 1;
            KeyResolution::Imported(rec.id)
        }
        Err(e) => {
            KeyResolution::FallbackLink(format!("Keychain import failed ({e}); linked by path"))
        }
    }
}

fn expand_key_path(raw: &str) -> PathBuf {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"))
        && !home.is_empty()
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::generate_ssh_keypair;

    fn temp_vault() -> (VaultDb, PathBuf) {
        let dir = std::env::temp_dir().join(format!("termivex-imp-{}", uuid::Uuid::new_v4()));
        let db = VaultDb::open_for_tests(dir.join("vault.sqlite3")).unwrap();
        (db, dir)
    }

    #[test]
    fn dry_run_does_not_mutate_db_and_double_import_creates_no_duplicates() {
        let (db, dir) = temp_vault();
        let cfg_path = dir.join("ssh_config");
        let key_path = dir.join("shared_ed25519");
        let kp = generate_ssh_keypair("ed25519", "test@termivex").unwrap();
        std::fs::write(&key_path, &kp.private_key_pem).unwrap();

        let cfg_text = format!(
            "\
Host app-01
  HostName 10.10.0.10
  User deploy
  Port 2222
  IdentityFile \"{}\"
  ProxyJump bastion

Host app-02
  HostName 10.10.0.11
  User deploy
  IdentityFile \"{}\"

Host bastion
  HostName 203.0.113.20
  User ops
  IdentityFile \"{}\"
",
            key_path.display(),
            key_path.display(),
            key_path.display()
        );
        std::fs::write(&cfg_path, cfg_text).unwrap();

        let preview1 = preview_import(&db, ImportSource::SshConfig, &cfg_path).unwrap();
        assert_eq!(preview1.entries.len(), 3);
        assert!(preview1.entries.iter().all(|e| e.selected));

        // 1) Dry run must leave DB completely empty
        let dry = execute_import(
            &db,
            &preview1,
            &ImportOptions {
                dry_run: true,
                key_mode: KeyImportMode::ImportIntoKeychain,
                create_groups: true,
                selected_indices: vec![0, 1, 2],
            },
        )
        .unwrap();
        assert!(dry.dry_run);
        assert_eq!(dry.imported, 3);
        assert_eq!(dry.keys_imported, 1); // deduped across all 3 hosts!
        assert!(db.list_host_summaries().unwrap().is_empty());
        assert!(db.list_ssh_keys().unwrap().is_empty());

        // 2) Actual import
        let real = execute_import(
            &db,
            &preview1,
            &ImportOptions {
                dry_run: false,
                key_mode: KeyImportMode::ImportIntoKeychain,
                create_groups: true,
                selected_indices: vec![0, 1, 2],
            },
        )
        .unwrap();
        assert_eq!(real.imported, 3);
        assert_eq!(real.failed, 0);
        assert_eq!(real.keys_imported, 1); // 1 shared key deduplicated by fingerprint!

        let hosts = db.list_host_summaries().unwrap();
        assert_eq!(hosts.len(), 3);
        let bastion = hosts.iter().find(|h| h.label == "bastion").unwrap();
        let app1 = hosts.iter().find(|h| h.label == "app-01").unwrap();
        // Pass 2 linked app-01 -> bastion even though bastion came AFTER app-01!
        assert_eq!(app1.jump_host_id.as_deref(), Some(bastion.id.as_str()));
        assert!(app1.ssh_key_id.is_some());

        // 3) Re-importing the exact same source creates ZERO duplicates
        let preview2 = preview_import(&db, ImportSource::SshConfig, &cfg_path).unwrap();
        assert!(preview2.entries.iter().all(|e| !e.selected));
        assert!(
            preview2
                .entries
                .iter()
                .all(|e| matches!(e.duplicate_status, DuplicateStatus::ExistingInVault { .. }))
        );
        // Even if someone forces all indices, execute_import guards against duplicates
        let rerun = execute_import(
            &db,
            &preview2,
            &ImportOptions {
                dry_run: false,
                key_mode: KeyImportMode::ImportIntoKeychain,
                create_groups: true,
                selected_indices: vec![0, 1, 2],
            },
        )
        .unwrap();
        assert_eq!(rerun.imported, 0);
        assert_eq!(rerun.skipped, 3);
        assert_eq!(db.list_host_summaries().unwrap().len(), 3);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn link_by_path_stores_identity_file_without_copying_key_into_keychain() {
        let (db, dir) = temp_vault();
        let cfg_path = dir.join("config");
        std::fs::write(
            &cfg_path,
            "Host edge\n  HostName edge.example.com\n  User admin\n  IdentityFile ~/.ssh/id_edge\n",
        )
        .unwrap();

        let preview = preview_import(&db, ImportSource::SshConfig, &cfg_path).unwrap();
        let report = execute_import(
            &db,
            &preview,
            &ImportOptions {
                dry_run: false,
                key_mode: KeyImportMode::LinkByPath,
                create_groups: false,
                selected_indices: vec![0],
            },
        )
        .unwrap();
        assert_eq!(report.imported, 1);
        assert_eq!(report.keys_imported, 0);
        assert!(db.list_ssh_keys().unwrap().is_empty());

        let saved = db.list_host_summaries().unwrap();
        assert_eq!(saved[0].auth_method, "key");
        assert_eq!(saved[0].ssh_key_id, None);
        assert_eq!(
            saved[0].identity_file_path.as_deref(),
            Some("~/.ssh/id_edge")
        );

        let _ = std::fs::remove_dir_all(dir);
    }
}
