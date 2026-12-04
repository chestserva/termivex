//! End-to-end encrypted vault sync to user-owned storage (S3, WebDAV, Git).
//!
//! All encryption happens strictly client-side via `vault_transfer::seal` / `open`
//! (Argon2id + ChaCha20-Poly1305) using a sync passphrase separate from the OS keyring.
//! Plaintext vault data never leaves the local device.

pub mod git;
pub mod merge;
pub mod s3;
pub mod webdav;

use crate::crypto::{
    clear_sync_passphrase_from_keyring, load_sync_passphrase_from_keyring,
    save_sync_passphrase_to_keyring,
};
use crate::db::{StoredSyncConfig, VaultData, VaultDb};
use crate::error::{AppError, AppResult};
use crate::sync::git::{GitBackend, GitSyncConfig};
use crate::sync::merge::{
    ConflictResolution, MergePlan, MergeStats, apply_conflict_resolutions, merge_vault_data,
};
use crate::sync::s3::{S3Backend, S3Config};
use crate::sync::webdav::{WebDavBackend, WebDavConfig};
use crate::vault_transfer::{open as open_sealed, seal as seal_plaintext};
use async_trait::async_trait;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct RemoteBlob {
    pub ciphertext: String,
    pub etag: Option<String>,
}

#[async_trait]
pub trait SyncBackend: Send + Sync {
    async fn test_connection(&self) -> AppResult<()>;
    async fn download(&self) -> AppResult<Option<RemoteBlob>>;
    async fn upload(
        &self,
        ciphertext: &str,
        expected_etag: Option<&str>,
    ) -> AppResult<Option<String>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncBackendKind {
    S3,
    WebDav,
    Git,
}

impl SyncBackendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::S3 => "s3",
            Self::WebDav => "webdav",
            Self::Git => "git",
        }
    }

    pub fn from_str_id(s: &str) -> Self {
        match s {
            "webdav" => Self::WebDav,
            "git" => Self::Git,
            _ => Self::S3,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum SyncConfig {
    S3(S3Config),
    WebDav(WebDavConfig),
    Git(GitSyncConfig),
}

impl SyncConfig {
    pub fn kind(&self) -> SyncBackendKind {
        match self {
            Self::S3(_) => SyncBackendKind::S3,
            Self::WebDav(_) => SyncBackendKind::WebDav,
            Self::Git(_) => SyncBackendKind::Git,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncSecrets {
    pub s3_secret_access_key: String,
    pub webdav_password: String,
}

#[derive(Debug, Clone)]
pub struct LoadedSyncProfile {
    pub config: SyncConfig,
    pub secrets: SyncSecrets,
    pub remember_passphrase: bool,
    pub last_synced_at: Option<String>,
    pub last_etag: Option<String>,
}

#[derive(Debug, Clone)]
pub enum SyncResult {
    Completed {
        stats: MergeStats,
        synced_at: String,
        remote_created: bool,
    },
    Conflicts {
        plan: MergePlan,
        remote_etag: Option<String>,
    },
}

pub struct SyncEngine;

impl SyncEngine {
    pub fn default_git_work_dir() -> PathBuf {
        crate::default_app_data_dir().join("sync-git")
    }

    pub fn build_backend(
        config: &SyncConfig,
        secrets: &SyncSecrets,
        git_work_dir: PathBuf,
    ) -> AppResult<Box<dyn SyncBackend>> {
        match config {
            SyncConfig::S3(c) => Ok(Box::new(S3Backend::new(
                c.clone(),
                secrets.s3_secret_access_key.clone(),
            )?)),
            SyncConfig::WebDav(c) => Ok(Box::new(WebDavBackend::new(
                c.clone(),
                secrets.webdav_password.clone(),
            )?)),
            SyncConfig::Git(c) => Ok(Box::new(GitBackend::new(c.clone(), git_work_dir)?)),
        }
    }

    pub fn load_profile(db: &VaultDb) -> AppResult<Option<LoadedSyncProfile>> {
        let Some(raw) = db.get_sync_config_raw()? else {
            return Ok(None);
        };
        let config: SyncConfig = serde_json::from_str(&raw.config_json)
            .map_err(|e| AppError::InvalidInput(format!("Invalid saved sync config: {e}")))?;
        let secrets: SyncSecrets = if raw.secret_json.is_empty() {
            SyncSecrets::default()
        } else {
            serde_json::from_str(&raw.secret_json).unwrap_or_default()
        };
        Ok(Some(LoadedSyncProfile {
            config,
            secrets,
            remember_passphrase: raw.remember_passphrase,
            last_synced_at: raw.last_synced_at,
            last_etag: raw.last_etag,
        }))
    }

    pub fn save_profile(
        db: &VaultDb,
        config: &SyncConfig,
        secrets: &SyncSecrets,
        remember_passphrase: bool,
        passphrase: Option<&str>,
    ) -> AppResult<()> {
        let config_json = serde_json::to_string(config)
            .map_err(|e| AppError::InvalidInput(format!("Could not serialize sync config: {e}")))?;
        let secret_json = serde_json::to_string(secrets)
            .map_err(|e| AppError::Crypto(format!("Could not serialize sync secrets: {e}")))?;

        db.save_sync_config_raw(&StoredSyncConfig {
            backend_type: config.kind().as_str().into(),
            config_json,
            secret_json,
            remember_passphrase,
            last_synced_at: None,
            last_etag: None,
        })?;

        if remember_passphrase {
            if let Some(pw) = passphrase.filter(|s| !s.is_empty()) {
                save_sync_passphrase_to_keyring(db.db_path(), pw)?;
            }
        } else {
            clear_sync_passphrase_from_keyring(db.db_path());
        }
        Ok(())
    }

    pub fn load_remembered_passphrase(db: &VaultDb) -> Option<String> {
        load_sync_passphrase_from_keyring(db.db_path())
    }

    pub fn clear_profile(db: &VaultDb) -> AppResult<()> {
        clear_sync_passphrase_from_keyring(db.db_path());
        db.clear_sync_config()
    }

    pub async fn test_connection(config: &SyncConfig, secrets: &SyncSecrets) -> AppResult<()> {
        let backend = Self::build_backend(config, secrets, Self::default_git_work_dir())?;
        backend.test_connection().await
    }

    pub async fn run_sync(
        db: &VaultDb,
        config: &SyncConfig,
        secrets: &SyncSecrets,
        passphrase: &str,
    ) -> AppResult<SyncResult> {
        Self::run_sync_with_workdir(
            db,
            config,
            secrets,
            passphrase,
            Self::default_git_work_dir(),
        )
        .await
    }

    pub async fn run_sync_with_workdir(
        db: &VaultDb,
        config: &SyncConfig,
        secrets: &SyncSecrets,
        passphrase: &str,
        git_work_dir: PathBuf,
    ) -> AppResult<SyncResult> {
        if passphrase.trim().is_empty() {
            return Err(AppError::InvalidInput(
                "A sync passphrase is required to encrypt and decrypt your vault".into(),
            ));
        }

        let backend = Self::build_backend(config, secrets, git_work_dir)?;
        let local_data = db.export_data()?;
        let base_snapshot = db.get_sync_base_snapshot()?;
        let remote_opt = backend.download().await?;

        let Some(remote_blob) = remote_opt else {
            // Fresh remote: seal local vault client-side and upload
            let plaintext = serde_json::to_vec(&local_data)
                .map_err(|e| AppError::Crypto(format!("Could not serialize vault: {e}")))?;
            let sealed = seal_plaintext(&plaintext, passphrase)?;
            let new_etag = backend.upload(&sealed, None).await?;
            let synced_at = Utc::now().to_rfc3339();
            db.save_sync_base_snapshot(&local_data)?;
            let _ = db.update_sync_metadata(&synced_at, new_etag.as_deref());
            let total_records = local_data.groups.len()
                + local_data.hosts.len()
                + local_data.ssh_keys.len()
                + local_data.port_forwards.len()
                + local_data.snippets.len()
                + local_data.projects.len();
            return Ok(SyncResult::Completed {
                stats: MergeStats {
                    pulled: 0,
                    pushed: total_records,
                    unchanged: 0,
                    conflicts: 0,
                },
                synced_at,
                remote_created: true,
            });
        };

        // Decrypt remote `.tvex` ciphertext client-side
        let remote_bytes = open_sealed(&remote_blob.ciphertext, passphrase)?;
        let remote_data: VaultData = serde_json::from_slice(&remote_bytes).map_err(|_| {
            AppError::InvalidInput(
                "Remote sync file decrypted, but its vault data is invalid".into(),
            )
        })?;

        let plan = merge_vault_data(base_snapshot.as_ref(), &local_data, &remote_data);
        if !plan.conflicts.is_empty() {
            return Ok(SyncResult::Conflicts {
                plan,
                remote_etag: remote_blob.etag,
            });
        }

        let stats = plan.stats.clone();
        Self::finalize_merged(
            db,
            backend.as_ref(),
            passphrase,
            plan.merged,
            stats,
            remote_blob.etag.as_deref(),
        )
        .await
    }

    pub async fn finish_sync_with_resolutions(
        db: &VaultDb,
        config: &SyncConfig,
        secrets: &SyncSecrets,
        passphrase: &str,
        plan: MergePlan,
        resolutions: &HashMap<String, ConflictResolution>,
        remote_etag: Option<&str>,
    ) -> AppResult<SyncResult> {
        Self::finish_sync_with_resolutions_workdir(
            db,
            config,
            secrets,
            passphrase,
            plan,
            resolutions,
            remote_etag,
            Self::default_git_work_dir(),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn finish_sync_with_resolutions_workdir(
        db: &VaultDb,
        config: &SyncConfig,
        secrets: &SyncSecrets,
        passphrase: &str,
        plan: MergePlan,
        resolutions: &HashMap<String, ConflictResolution>,
        remote_etag: Option<&str>,
        git_work_dir: PathBuf,
    ) -> AppResult<SyncResult> {
        let backend = Self::build_backend(config, secrets, git_work_dir)?;
        let stats = plan.stats.clone();
        let merged = apply_conflict_resolutions(plan, resolutions);
        Self::finalize_merged(db, backend.as_ref(), passphrase, merged, stats, remote_etag).await
    }

    async fn finalize_merged(
        db: &VaultDb,
        backend: &dyn SyncBackend,
        passphrase: &str,
        merged: VaultData,
        stats: MergeStats,
        remote_etag: Option<&str>,
    ) -> AppResult<SyncResult> {
        // Apply merged state locally inside a single atomic transaction
        db.apply_synced_vault_data(&merged)?;

        // Re-seal merged vault with fresh random salt & nonce, and upload
        let plaintext = serde_json::to_vec(&merged)
            .map_err(|e| AppError::Crypto(format!("Could not serialize merged vault: {e}")))?;
        let sealed = seal_plaintext(&plaintext, passphrase)?;
        let new_etag = backend.upload(&sealed, remote_etag).await?;

        // Persist encrypted baseline snapshot for future 3-way merges
        db.save_sync_base_snapshot(&merged)?;
        let synced_at = Utc::now().to_rfc3339();
        let _ = db.update_sync_metadata(&synced_at, new_etag.as_deref());

        Ok(SyncResult::Completed {
            stats,
            synced_at,
            remote_created: false,
        })
    }
}
