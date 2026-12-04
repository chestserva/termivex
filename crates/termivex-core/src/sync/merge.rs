//! Pure 3-way per-record merge & lossless conflict resolution engine for `VaultData`.

use crate::db::{
    HostConfig, HostGroup, PortForwardRule, PortableKey, ProjectRecord, SnippetRecord, VaultData,
};
use crate::vault_transfer::portable_shell;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncEntityKind {
    Group,
    SshKey,
    Host,
    PortForward,
    Snippet,
    Project,
}

impl SyncEntityKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Group => "Group",
            Self::SshKey => "SSH Key",
            Self::Host => "SSH Host",
            Self::PortForward => "Port Forward",
            Self::Snippet => "Snippet",
            Self::Project => "Project",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConflictKind {
    BothModified,
    DeletedLocallyModifiedRemotely,
    ModifiedLocallyDeletedRemotely,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConflictResolution {
    KeepLocal,
    KeepRemote,
    KeepBoth,
}

#[derive(Debug, Clone)]
pub enum ConflictPayload {
    Group {
        local: Option<HostGroup>,
        remote: Option<HostGroup>,
    },
    SshKey {
        local: Option<PortableKey>,
        remote: Option<PortableKey>,
    },
    Host {
        local: Option<Box<HostConfig>>,
        remote: Option<Box<HostConfig>>,
    },
    PortForward {
        local: Option<PortForwardRule>,
        remote: Option<PortForwardRule>,
    },
    Snippet {
        local: Option<SnippetRecord>,
        remote: Option<SnippetRecord>,
    },
    Project {
        local: Option<ProjectRecord>,
        remote: Option<ProjectRecord>,
    },
}

#[derive(Debug, Clone)]
pub struct SyncConflict {
    pub conflict_id: String,
    pub entity_kind: SyncEntityKind,
    pub record_id: String,
    pub label: String,
    pub conflict_kind: ConflictKind,
    /// Safe human-readable summary of local version (never contains passwords or private PEMs).
    pub local_summary: String,
    /// Safe human-readable summary of remote version (never contains passwords or private PEMs).
    pub remote_summary: String,
    pub payload: ConflictPayload,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeStats {
    pub pulled: usize,
    pub pushed: usize,
    pub unchanged: usize,
    pub conflicts: usize,
}

#[derive(Debug, Clone)]
pub struct MergePlan {
    pub merged: VaultData,
    pub conflicts: Vec<SyncConflict>,
    pub stats: MergeStats,
}

fn group_eq(a: &HostGroup, b: &HostGroup) -> bool {
    a.id == b.id && a.name == b.name && a.icon == b.icon && a.color == b.color
}

fn key_eq(a: &PortableKey, b: &PortableKey) -> bool {
    a.id == b.id
        && a.label == b.label
        && a.algorithm == b.algorithm
        && a.public_key == b.public_key
        && a.fingerprint == b.fingerprint
        && a.private_key_pem == b.private_key_pem
        && a.passphrase == b.passphrase
}

fn host_eq(a: &HostConfig, b: &HostConfig) -> bool {
    a.id == b.id
        && a.label == b.label
        && a.address == b.address
        && a.port == b.port
        && a.username == b.username
        && a.auth_method == b.auth_method
        && a.password == b.password
        && a.ssh_key_id == b.ssh_key_id
        && a.identity_file_path == b.identity_file_path
        && a.jump_host_id == b.jump_host_id
        && a.proxy_command == b.proxy_command
        && a.group_id == b.group_id
        && a.tags == b.tags
        && a.startup_command == b.startup_command
        && a.auto_reconnect == b.auto_reconnect
        && a.keepalive_interval_secs == b.keepalive_interval_secs
        && a.multiplexer == b.multiplexer
        && a.multiplexer_session == b.multiplexer_session
        && a.status_bar_enabled == b.status_bar_enabled
        && a.status_poll_secs == b.status_poll_secs
        && a.forward_agent == b.forward_agent
        && a.agent_access == b.agent_access
}

fn forward_eq(a: &PortForwardRule, b: &PortForwardRule) -> bool {
    a.id == b.id
        && a.label == b.label
        && a.host_id == b.host_id
        && a.forward_type == b.forward_type
        && a.bind_address == b.bind_address
        && a.bind_port == b.bind_port
        && a.target_address == b.target_address
        && a.target_port == b.target_port
}

fn snippet_eq(a: &SnippetRecord, b: &SnippetRecord) -> bool {
    a.id == b.id && a.label == b.label && a.command == b.command && a.category == b.category
}

fn project_eq(a: &ProjectRecord, b: &ProjectRecord) -> bool {
    a.id == b.id
        && a.name == b.name
        && a.path == b.path
        && portable_shell(&a.shell) == portable_shell(&b.shell)
}

fn opt_eq<T>(a: Option<&T>, b: Option<&T>, eq: fn(&T, &T) -> bool) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => eq(x, y),
        _ => false,
    }
}

fn summarize_group(g: Option<&HostGroup>) -> String {
    match g {
        Some(g) => format!("{} ({})", g.name, g.color),
        None => "Deleted".into(),
    }
}

fn summarize_key(k: Option<&PortableKey>) -> String {
    match k {
        Some(k) => {
            let short_fp: String = k.fingerprint.chars().take(24).collect();
            format!("{} · {} · {short_fp}", k.label, k.algorithm)
        }
        None => "Deleted".into(),
    }
}

fn summarize_host(h: Option<&HostConfig>) -> String {
    match h {
        Some(h) => {
            let auth = if h.auth_method == "key" {
                "key auth"
            } else if h.password.as_deref().is_some_and(|p| !p.is_empty()) {
                "password set"
            } else {
                "no password"
            };
            let tags = if h.tags.is_empty() {
                String::new()
            } else {
                format!(" · [{}]", h.tags.join(", "))
            };
            format!(
                "{} — {}@{}:{} ({auth}){tags}",
                h.label, h.username, h.address, h.port
            )
        }
        None => "Deleted".into(),
    }
}

fn summarize_forward(f: Option<&PortForwardRule>) -> String {
    match f {
        Some(f) => format!(
            "{} ({}) {}:{} → {}:{}",
            f.label, f.forward_type, f.bind_address, f.bind_port, f.target_address, f.target_port
        ),
        None => "Deleted".into(),
    }
}

fn summarize_snippet(s: Option<&SnippetRecord>) -> String {
    match s {
        Some(s) => {
            let cmd_preview: String = s
                .command
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(48)
                .collect();
            format!("{} [{}] — {}", s.label, s.category, cmd_preview)
        }
        None => "Deleted".into(),
    }
}

fn summarize_project(p: Option<&ProjectRecord>) -> String {
    match p {
        Some(p) => format!("{} ({})", p.name, p.path),
        None => "Deleted".into(),
    }
}

#[allow(clippy::too_many_arguments)]
fn merge_collection<T: Clone>(
    kind: SyncEntityKind,
    base: &[T],
    local: &[T],
    remote: &[T],
    get_id: fn(&T) -> &str,
    get_label: fn(&T) -> String,
    eq: fn(&T, &T) -> bool,
    summarize: fn(Option<&T>) -> String,
    wrap_payload: fn(Option<T>, Option<T>) -> ConflictPayload,
    stats: &mut MergeStats,
    conflicts: &mut Vec<SyncConflict>,
) -> Vec<T> {
    let base_map: HashMap<&str, &T> = base.iter().map(|r| (get_id(r), r)).collect();
    let local_map: HashMap<&str, &T> = local.iter().map(|r| (get_id(r), r)).collect();
    let remote_map: HashMap<&str, &T> = remote.iter().map(|r| (get_id(r), r)).collect();

    let mut all_ids: BTreeSet<&str> = BTreeSet::new();
    for id in base_map
        .keys()
        .chain(local_map.keys())
        .chain(remote_map.keys())
    {
        all_ids.insert(*id);
    }

    let mut out = Vec::new();
    for id in all_ids {
        let b = base_map.get(id).copied();
        let l = local_map.get(id).copied();
        let r = remote_map.get(id).copied();

        if opt_eq(l, r, eq) {
            if let Some(lv) = l {
                out.push(lv.clone());
                stats.unchanged += 1;
            }
            continue;
        }

        let local_changed = !opt_eq(b, l, eq);
        let remote_changed = !opt_eq(b, r, eq);

        match (local_changed, remote_changed) {
            (false, true) => {
                if let Some(rv) = r {
                    out.push(rv.clone());
                }
                stats.pulled += 1;
            }
            (true, false) => {
                if let Some(lv) = l {
                    out.push(lv.clone());
                }
                stats.pushed += 1;
            }
            (false, false) => {
                if let Some(lv) = l {
                    out.push(lv.clone());
                    stats.unchanged += 1;
                }
            }
            (true, true) => {
                let conflict_kind = match (l, r) {
                    (Some(_), Some(_)) => ConflictKind::BothModified,
                    (None, Some(_)) => ConflictKind::DeletedLocallyModifiedRemotely,
                    (Some(_), None) => ConflictKind::ModifiedLocallyDeletedRemotely,
                    (None, None) => continue,
                };
                let label = l
                    .map(get_label)
                    .or_else(|| r.map(get_label))
                    .unwrap_or_else(|| id.to_string());
                conflicts.push(SyncConflict {
                    conflict_id: format!("{:?}:{id}", kind),
                    entity_kind: kind,
                    record_id: id.to_string(),
                    label,
                    conflict_kind,
                    local_summary: summarize(l),
                    remote_summary: summarize(r),
                    payload: wrap_payload(l.cloned(), r.cloned()),
                });
                stats.conflicts += 1;
            }
        }
    }

    out
}

/// Compute a 3-way per-record merge between `base` (last synced snapshot, or empty on first sync),
/// `local` (current local vault), and `remote` (decrypted remote `.tvex` vault).
pub fn merge_vault_data(
    base: Option<&VaultData>,
    local: &VaultData,
    remote: &VaultData,
) -> MergePlan {
    let empty = VaultData::default();
    let base = base.unwrap_or(&empty);

    let mut stats = MergeStats::default();
    let mut conflicts = Vec::new();

    let groups = merge_collection(
        SyncEntityKind::Group,
        &base.groups,
        &local.groups,
        &remote.groups,
        |g| &g.id,
        |g| g.name.clone(),
        group_eq,
        summarize_group,
        |local, remote| ConflictPayload::Group { local, remote },
        &mut stats,
        &mut conflicts,
    );

    let ssh_keys = merge_collection(
        SyncEntityKind::SshKey,
        &base.ssh_keys,
        &local.ssh_keys,
        &remote.ssh_keys,
        |k| &k.id,
        |k| k.label.clone(),
        key_eq,
        summarize_key,
        |local, remote| ConflictPayload::SshKey { local, remote },
        &mut stats,
        &mut conflicts,
    );

    let hosts = merge_collection(
        SyncEntityKind::Host,
        &base.hosts,
        &local.hosts,
        &remote.hosts,
        |h| &h.id,
        |h| h.label.clone(),
        host_eq,
        summarize_host,
        |local, remote| ConflictPayload::Host {
            local: local.map(Box::new),
            remote: remote.map(Box::new),
        },
        &mut stats,
        &mut conflicts,
    );

    let port_forwards = merge_collection(
        SyncEntityKind::PortForward,
        &base.port_forwards,
        &local.port_forwards,
        &remote.port_forwards,
        |f| &f.id,
        |f| f.label.clone(),
        forward_eq,
        summarize_forward,
        |local, remote| ConflictPayload::PortForward { local, remote },
        &mut stats,
        &mut conflicts,
    );

    let snippets = merge_collection(
        SyncEntityKind::Snippet,
        &base.snippets,
        &local.snippets,
        &remote.snippets,
        |s| &s.id,
        |s| s.label.clone(),
        snippet_eq,
        summarize_snippet,
        |local, remote| ConflictPayload::Snippet { local, remote },
        &mut stats,
        &mut conflicts,
    );

    let mut projects = merge_collection(
        SyncEntityKind::Project,
        &base.projects,
        &local.projects,
        &remote.projects,
        |p| &p.id,
        |p| p.name.clone(),
        project_eq,
        summarize_project,
        |local, remote| ConflictPayload::Project { local, remote },
        &mut stats,
        &mut conflicts,
    );
    for p in &mut projects {
        p.shell = portable_shell(&p.shell).to_string();
    }

    MergePlan {
        merged: VaultData {
            groups,
            hosts,
            ssh_keys,
            port_forwards,
            snippets,
            projects,
        },
        conflicts,
        stats,
    }
}

/// Apply user-selected resolutions for every conflict in `plan`, producing the final `VaultData`.
pub fn apply_conflict_resolutions(
    mut plan: MergePlan,
    resolutions: &HashMap<String, ConflictResolution>,
) -> VaultData {
    for conflict in plan.conflicts.drain(..) {
        let choice = resolutions
            .get(&conflict.conflict_id)
            .copied()
            .unwrap_or(ConflictResolution::KeepBoth);

        match conflict.payload {
            ConflictPayload::Group { local, remote } => match choice {
                ConflictResolution::KeepLocal => {
                    if let Some(l) = local {
                        plan.merged.groups.push(l);
                    }
                }
                ConflictResolution::KeepRemote => {
                    if let Some(r) = remote {
                        plan.merged.groups.push(r);
                    }
                }
                ConflictResolution::KeepBoth => {
                    let has_local = local.is_some();
                    if let Some(l) = local {
                        plan.merged.groups.push(l);
                    }
                    if let Some(mut r) = remote {
                        if has_local {
                            r.id = Uuid::new_v4().to_string();
                            r.name = format!("{} (Remote)", r.name);
                        }
                        plan.merged.groups.push(r);
                    }
                }
            },
            ConflictPayload::SshKey { local, remote } => match choice {
                ConflictResolution::KeepLocal => {
                    if let Some(l) = local {
                        plan.merged.ssh_keys.push(l);
                    }
                }
                ConflictResolution::KeepRemote => {
                    if let Some(r) = remote {
                        plan.merged.ssh_keys.push(r);
                    }
                }
                ConflictResolution::KeepBoth => {
                    let has_local = local.is_some();
                    if let Some(l) = local {
                        plan.merged.ssh_keys.push(l);
                    }
                    if let Some(mut r) = remote {
                        if has_local {
                            r.id = Uuid::new_v4().to_string();
                            r.label = format!("{} (Remote)", r.label);
                        }
                        plan.merged.ssh_keys.push(r);
                    }
                }
            },
            ConflictPayload::Host { local, remote } => match choice {
                ConflictResolution::KeepLocal => {
                    if let Some(l) = local {
                        plan.merged.hosts.push(*l);
                    }
                }
                ConflictResolution::KeepRemote => {
                    if let Some(r) = remote {
                        plan.merged.hosts.push(*r);
                    }
                }
                ConflictResolution::KeepBoth => {
                    let has_local = local.is_some();
                    if let Some(l) = local {
                        plan.merged.hosts.push(*l);
                    }
                    if let Some(mut r) = remote {
                        if has_local {
                            r.id = Uuid::new_v4().to_string();
                            r.label = format!("{} (Remote)", r.label);
                        }
                        plan.merged.hosts.push(*r);
                    }
                }
            },
            ConflictPayload::PortForward { local, remote } => match choice {
                ConflictResolution::KeepLocal => {
                    if let Some(l) = local {
                        plan.merged.port_forwards.push(l);
                    }
                }
                ConflictResolution::KeepRemote => {
                    if let Some(r) = remote {
                        plan.merged.port_forwards.push(r);
                    }
                }
                ConflictResolution::KeepBoth => {
                    let has_local = local.is_some();
                    if let Some(l) = local {
                        plan.merged.port_forwards.push(l);
                    }
                    if let Some(mut r) = remote {
                        if has_local {
                            r.id = Uuid::new_v4().to_string();
                            r.label = format!("{} (Remote)", r.label);
                        }
                        plan.merged.port_forwards.push(r);
                    }
                }
            },
            ConflictPayload::Snippet { local, remote } => match choice {
                ConflictResolution::KeepLocal => {
                    if let Some(l) = local {
                        plan.merged.snippets.push(l);
                    }
                }
                ConflictResolution::KeepRemote => {
                    if let Some(r) = remote {
                        plan.merged.snippets.push(r);
                    }
                }
                ConflictResolution::KeepBoth => {
                    let has_local = local.is_some();
                    if let Some(l) = local {
                        plan.merged.snippets.push(l);
                    }
                    if let Some(mut r) = remote {
                        if has_local {
                            r.id = Uuid::new_v4().to_string();
                            r.label = format!("{} (Remote)", r.label);
                        }
                        plan.merged.snippets.push(r);
                    }
                }
            },
            ConflictPayload::Project { local, remote } => match choice {
                ConflictResolution::KeepLocal => {
                    if let Some(mut l) = local {
                        l.shell = portable_shell(&l.shell).to_string();
                        plan.merged.projects.push(l);
                    }
                }
                ConflictResolution::KeepRemote => {
                    if let Some(mut r) = remote {
                        r.shell = portable_shell(&r.shell).to_string();
                        plan.merged.projects.push(r);
                    }
                }
                ConflictResolution::KeepBoth => {
                    let has_local = local.is_some();
                    if let Some(mut l) = local {
                        l.shell = portable_shell(&l.shell).to_string();
                        plan.merged.projects.push(l);
                    }
                    if let Some(mut r) = remote {
                        r.shell = portable_shell(&r.shell).to_string();
                        if has_local {
                            r.id = Uuid::new_v4().to_string();
                            r.name = format!("{} (Remote)", r.name);
                        }
                        plan.merged.projects.push(r);
                    }
                }
            },
        }
    }

    plan.merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_host(id: &str, label: &str, address: &str, password: Option<&str>) -> HostConfig {
        HostConfig {
            id: id.into(),
            label: label.into(),
            address: address.into(),
            port: 22,
            username: "root".into(),
            auth_method: "password".into(),
            password: password.map(str::to_string),
            ssh_key_id: None,
            identity_file_path: None,
            jump_host_id: None,
            proxy_command: None,
            group_id: None,
            tags: vec![],
            startup_command: None,
            auto_reconnect: true,
            keepalive_interval_secs: None,
            multiplexer: None,
            multiplexer_session: None,
            status_bar_enabled: true,
            status_poll_secs: None,
            forward_agent: false,
            agent_access: "none".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            last_connected_at: None,
        }
    }

    #[test]
    fn merges_disjoint_local_and_remote_changes_without_conflicts() {
        let base = VaultData {
            hosts: vec![sample_host("h1", "Web", "10.0.0.1", Some("pw1"))],
            ..VaultData::default()
        };
        let mut local = base.clone();
        local
            .hosts
            .push(sample_host("h-local", "LocalOnly", "10.0.0.2", None));

        let mut remote = base.clone();
        remote.hosts[0].address = "10.0.0.99".into(); // edited remotely
        remote
            .hosts
            .push(sample_host("h-remote", "RemoteOnly", "10.0.0.3", None));

        let plan = merge_vault_data(Some(&base), &local, &remote);
        assert!(plan.conflicts.is_empty());
        assert_eq!(plan.merged.hosts.len(), 3);
        let h1 = plan.merged.hosts.iter().find(|h| h.id == "h1").unwrap();
        assert_eq!(h1.address, "10.0.0.99");
        assert_eq!(plan.stats.pulled, 2);
        assert_eq!(plan.stats.pushed, 1);
    }

    #[test]
    fn detects_concurrent_edit_conflict_and_keeps_both_without_data_loss() {
        let base = VaultData {
            hosts: vec![sample_host(
                "h1",
                "Prod",
                "10.0.0.1",
                Some("super-secret-pw"),
            )],
            ..VaultData::default()
        };
        let mut local = base.clone();
        local.hosts[0].address = "10.0.0.10".into();

        let mut remote = base.clone();
        remote.hosts[0].address = "10.0.0.20".into();

        let plan = merge_vault_data(Some(&base), &local, &remote);
        assert_eq!(plan.conflicts.len(), 1);
        let c = &plan.conflicts[0];
        assert_eq!(c.entity_kind, SyncEntityKind::Host);
        assert_eq!(c.conflict_kind, ConflictKind::BothModified);
        // Summaries must NEVER leak raw secrets!
        assert!(!c.local_summary.contains("super-secret-pw"));
        assert!(!c.remote_summary.contains("super-secret-pw"));

        let mut res = HashMap::new();
        res.insert(c.conflict_id.clone(), ConflictResolution::KeepBoth);
        let resolved = apply_conflict_resolutions(plan, &res);
        assert_eq!(resolved.hosts.len(), 2);
        assert!(resolved.hosts.iter().any(|h| h.address == "10.0.0.10"));
        assert!(
            resolved
                .hosts
                .iter()
                .any(|h| h.address == "10.0.0.20" && h.label.ends_with("(Remote)"))
        );
    }

    #[test]
    fn remote_delete_and_local_delete_propagate_unless_other_side_edited() {
        let base = VaultData {
            hosts: vec![
                sample_host("del-remote", "A", "1.1.1.1", None),
                sample_host("del-conflict", "B", "2.2.2.2", None),
            ],
            ..VaultData::default()
        };
        let mut local = base.clone();
        local.hosts[1].label = "B-Edited".into();

        let remote = VaultData::default(); // deleted both remotely

        let plan = merge_vault_data(Some(&base), &local, &remote);
        // "del-remote" cleanly deleted, "del-conflict" flagged as conflict
        assert!(plan.merged.hosts.is_empty());
        assert_eq!(plan.conflicts.len(), 1);
        assert_eq!(plan.conflicts[0].record_id, "del-conflict");
        assert_eq!(
            plan.conflicts[0].conflict_kind,
            ConflictKind::ModifiedLocallyDeletedRemotely
        );

        let mut res = HashMap::new();
        res.insert(
            plan.conflicts[0].conflict_id.clone(),
            ConflictResolution::KeepLocal,
        );
        let final_vault = apply_conflict_resolutions(plan, &res);
        assert_eq!(final_vault.hosts.len(), 1);
        assert_eq!(final_vault.hosts[0].label, "B-Edited");
    }
}
