//! Git repository sync backend using the user's native `git` CLI.
//! Only ever writes and commits the client-side encrypted `.tvex` ciphertext blob.

use crate::error::{AppError, AppResult};
use crate::sync::{RemoteBlob, SyncBackend};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitSyncConfig {
    /// Git remote URL (`git@github.com:user/vault.git`, `https://...`, or local bare repo path).
    pub repo_url: String,
    /// Branch name (default `main`).
    pub branch: String,
    /// Relative path inside the repo (default `termivex-sync.tvex`).
    pub file_path: String,
}

impl Default for GitSyncConfig {
    fn default() -> Self {
        Self {
            repo_url: String::new(),
            branch: "main".into(),
            file_path: "termivex-sync.tvex".into(),
        }
    }
}

pub struct GitBackend {
    config: GitSyncConfig,
    work_dir: PathBuf,
}

impl GitBackend {
    pub fn new(config: GitSyncConfig, base_work_dir: PathBuf) -> AppResult<Self> {
        if config.repo_url.trim().is_empty() {
            return Err(AppError::InvalidInput(
                "Git repository URL is required".into(),
            ));
        }
        let rel = config.file_path.trim();
        if rel.is_empty() || rel.contains("..") || Path::new(rel).is_absolute() {
            return Err(AppError::InvalidInput(
                "Git file path must be a relative path inside the repository".into(),
            ));
        }

        let mut hasher = Sha256::new();
        hasher.update(config.repo_url.trim().as_bytes());
        let digest = hasher.finalize();
        let slug: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
        let work_dir = base_work_dir.join(format!("repo-{slug}"));

        Ok(Self { config, work_dir })
    }

    fn branch(&self) -> &str {
        let b = self.config.branch.trim();
        if b.is_empty() { "main" } else { b }
    }

    fn file_path(&self) -> &str {
        let f = self.config.file_path.trim().trim_start_matches('/');
        if f.is_empty() {
            "termivex-sync.tvex"
        } else {
            f
        }
    }

    async fn run_git(&self, cwd: Option<&Path>, args: &[&str]) -> AppResult<String> {
        let mut cmd = Command::new("git");
        cmd.args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never");
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let output = cmd.output().await.map_err(|e| {
            AppError::InvalidInput(format!(
                "Could not execute `git` (ensure Git is installed and on PATH): {e}"
            ))
        })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let detail = if !stderr.is_empty() { stderr } else { stdout };
            return Err(AppError::InvalidInput(format!(
                "git {} failed: {detail}",
                args[0]
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    async fn ensure_repo_synced(&self) -> AppResult<bool> {
        let repo_url = self.config.repo_url.trim();
        let branch = self.branch();
        let git_dir = self.work_dir.join(".git");

        if !git_dir.exists() {
            if let Some(parent) = self.work_dir.parent() {
                std::fs::create_dir_all(parent)?;
            }
            if self.work_dir.exists() {
                let _ = std::fs::remove_dir_all(&self.work_dir);
            }
            let dir_str = self.work_dir.to_string_lossy().to_string();
            self.run_git(None, &["clone", repo_url, &dir_str]).await?;
        } else {
            // Keep origin URL updated if user tweaked it
            let _ = self
                .run_git(
                    Some(&self.work_dir),
                    &["remote", "set-url", "origin", repo_url],
                )
                .await;
            self.run_git(Some(&self.work_dir), &["fetch", "origin"])
                .await?;
        }

        // Check if remote branch exists
        let remote_ref = format!("refs/remotes/origin/{branch}");
        let has_remote_branch = self
            .run_git(
                Some(&self.work_dir),
                &["show-ref", "--verify", "--quiet", &remote_ref],
            )
            .await
            .is_ok();

        if has_remote_branch {
            let remote_spec = format!("origin/{branch}");
            self.run_git(
                Some(&self.work_dir),
                &["checkout", "-B", branch, &remote_spec],
            )
            .await?;
            Ok(true)
        } else {
            // Brand new empty repo or new branch: initialize orphan/local branch cleanly
            let _ = self
                .run_git(Some(&self.work_dir), &["checkout", "-B", branch])
                .await;
            Ok(false)
        }
    }
}

#[async_trait]
impl SyncBackend for GitBackend {
    async fn test_connection(&self) -> AppResult<()> {
        let repo_url = self.config.repo_url.trim();
        self.run_git(None, &["ls-remote", repo_url]).await?;
        Ok(())
    }

    async fn download(&self) -> AppResult<Option<RemoteBlob>> {
        let has_remote_branch = self.ensure_repo_synced().await?;
        if !has_remote_branch {
            return Ok(None);
        }
        let target = self.work_dir.join(self.file_path());
        if !target.exists() {
            return Ok(None);
        }
        let ciphertext = std::fs::read_to_string(&target)?;
        let commit_sha = self
            .run_git(Some(&self.work_dir), &["rev-parse", "HEAD"])
            .await
            .ok();
        Ok(Some(RemoteBlob {
            ciphertext,
            etag: commit_sha,
        }))
    }

    async fn upload(
        &self,
        ciphertext: &str,
        _expected_etag: Option<&str>,
    ) -> AppResult<Option<String>> {
        let _ = self.ensure_repo_synced().await?;
        let rel = self.file_path();
        let target = self.work_dir.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target, ciphertext)?;

        self.run_git(Some(&self.work_dir), &["add", "--", rel])
            .await?;

        // Check if there are staged changes to commit
        let status = self
            .run_git(Some(&self.work_dir), &["status", "--porcelain"])
            .await?;
        if !status.is_empty() {
            // Respect user's global git author if set; provide fallback author only if unset
            let has_name = self
                .run_git(Some(&self.work_dir), &["config", "user.name"])
                .await
                .is_ok_and(|s| !s.is_empty());
            let has_email = self
                .run_git(Some(&self.work_dir), &["config", "user.email"])
                .await
                .is_ok_and(|s| !s.is_empty());

            if has_name && has_email {
                self.run_git(
                    Some(&self.work_dir),
                    &["commit", "-m", "Sync encrypted Termivex vault"],
                )
                .await?;
            } else {
                self.run_git(
                    Some(&self.work_dir),
                    &[
                        "-c",
                        "user.name=Termivex Sync",
                        "-c",
                        "user.email=sync@termivex.local",
                        "commit",
                        "-m",
                        "Sync encrypted Termivex vault",
                    ],
                )
                .await?;
            }
        }

        let push_ref = format!("HEAD:{}", self.branch());
        self.run_git(Some(&self.work_dir), &["push", "origin", &push_ref])
            .await?;
        let commit_sha = self
            .run_git(Some(&self.work_dir), &["rev-parse", "HEAD"])
            .await
            .ok();
        Ok(commit_sha)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{HostInput, VaultDb};
    use crate::sync::merge::ConflictResolution;
    use crate::sync::{SyncConfig, SyncEngine, SyncResult, SyncSecrets};
    use std::collections::HashMap;
    use uuid::Uuid;

    fn mk_host(label: &str, address: &str, password: &str) -> HostInput {
        HostInput {
            id: None,
            label: label.into(),
            address: address.into(),
            port: 22,
            username: "ops".into(),
            auth_method: "password".into(),
            password: Some(password.into()),
            ssh_key_id: None,
            identity_file_path: None,
            jump_host_id: None,
            proxy_command: None,
            group_id: None,
            tags: vec!["prod".into()],
            startup_command: None,
            auto_reconnect: true,
            keepalive_interval_secs: None,
            multiplexer: None,
            multiplexer_session: None,
            status_bar_enabled: true,
            status_poll_secs: None,
            forward_agent: false,
            agent_access: "none".into(),
        }
    }

    #[tokio::test]
    async fn two_machines_sync_end_to_end_via_bare_git_repo_and_resolve_conflict() {
        let root = std::env::temp_dir().join(format!("termivex-gitsync-{}", Uuid::new_v4()));
        let bare = root.join("remote.git");
        std::fs::create_dir_all(&bare).unwrap();

        let status = std::process::Command::new("git")
            .args(["init", "--bare"])
            .current_dir(&bare)
            .status()
            .expect("git must be installed to run git sync test");
        assert!(status.success());

        let db_a = VaultDb::open_for_tests(root.join("machine_a/vault.sqlite3")).unwrap();
        let db_b = VaultDb::open_for_tests(root.join("machine_b/vault.sqlite3")).unwrap();

        let saved_a = db_a
            .save_host(mk_host("API-01", "10.10.0.1", "top-secret-password"))
            .unwrap();

        let cfg = SyncConfig::Git(GitSyncConfig {
            repo_url: bare.to_string_lossy().to_string(),
            branch: "main".into(),
            file_path: "termivex-sync.tvex".into(),
        });

        // Machine A pushes initial encrypted vault
        let res_a = SyncEngine::run_sync_with_workdir(
            &db_a,
            &cfg,
            &SyncSecrets::default(),
            "correct-horse-battery-staple",
            root.join("work_a"),
        )
        .await
        .unwrap();
        assert!(matches!(res_a, SyncResult::Completed { .. }));

        // Verify the bare Git repo contains ONLY encrypted ciphertext (zero plaintext secrets)
        let git_show = std::process::Command::new("git")
            .args([
                "--git-dir",
                &bare.to_string_lossy(),
                "show",
                "main:termivex-sync.tvex",
            ])
            .output()
            .unwrap();
        assert!(git_show.status.success());
        let committed = String::from_utf8_lossy(&git_show.stdout);
        assert!(committed.contains("termivex-vault"));
        assert!(!committed.contains("top-secret-password"));
        assert!(!committed.contains("API-01"));
        assert!(!committed.contains("10.10.0.1"));

        // Machine B pulls from Git repo
        let res_b = SyncEngine::run_sync_with_workdir(
            &db_b,
            &cfg,
            &SyncSecrets::default(),
            "correct-horse-battery-staple",
            root.join("work_b"),
        )
        .await
        .unwrap();
        assert!(matches!(res_b, SyncResult::Completed { .. }));
        assert_eq!(db_b.get_host(&saved_a.id).unwrap().address, "10.10.0.1");

        // Now BOTH machines edit the same host concurrently -> must trigger conflict!
        let mut edit_a = mk_host("API-01", "10.10.0.11", "pw-a");
        edit_a.id = Some(saved_a.id.clone());
        db_a.save_host(edit_a).unwrap();

        let mut edit_b = mk_host("API-01", "10.10.0.22", "pw-b");
        edit_b.id = Some(saved_a.id.clone());
        db_b.save_host(edit_b).unwrap();

        // Machine A syncs first
        let _ = SyncEngine::run_sync_with_workdir(
            &db_a,
            &cfg,
            &SyncSecrets::default(),
            "correct-horse-battery-staple",
            root.join("work_a"),
        )
        .await
        .unwrap();

        // Machine B syncs and detects conflict (no silent overwrite!)
        let res_b2 = SyncEngine::run_sync_with_workdir(
            &db_b,
            &cfg,
            &SyncSecrets::default(),
            "correct-horse-battery-staple",
            root.join("work_b"),
        )
        .await
        .unwrap();

        let SyncResult::Conflicts { plan, remote_etag } = res_b2 else {
            panic!("Expected Conflicts on concurrent edit");
        };
        assert_eq!(plan.conflicts.len(), 1);
        let cid = plan.conflicts[0].conflict_id.clone();

        let mut resolutions = HashMap::new();
        resolutions.insert(cid, ConflictResolution::KeepBoth);
        let finished = SyncEngine::finish_sync_with_resolutions_workdir(
            &db_b,
            &cfg,
            &SyncSecrets::default(),
            "correct-horse-battery-staple",
            plan,
            &resolutions,
            remote_etag.as_deref(),
            root.join("work_b"),
        )
        .await
        .unwrap();
        assert!(matches!(finished, SyncResult::Completed { .. }));

        // Both versions preserved on Machine B
        let hosts_b = db_b.list_hosts().unwrap();
        assert_eq!(hosts_b.len(), 2);
        assert!(hosts_b.iter().any(|h| h.address == "10.10.0.22"));
        assert!(
            hosts_b
                .iter()
                .any(|h| h.address == "10.10.0.11" && h.label.ends_with("(Remote)"))
        );

        let _ = std::fs::remove_dir_all(root);
    }
}
