use crate::db::VaultDb;
use crate::error::{AppError, AppResult};
use crate::events::HostKeyVerifier;
use crate::ssh_manager::{ClientHandler, connect_and_authenticate};
use chrono::{TimeZone, Utc};
use russh::Disconnect;
use russh::client::Handle;
use russh_sftp::client::SftpSession;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SftpEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_at: Option<String>,
    pub permissions: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DirListResponse {
    pub current_path: String,
    pub entries: Vec<SftpEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SftpConnectResponse {
    pub sftp_id: String,
    pub remote_home: String,
}

struct ActiveSftpSession {
    sftp: Arc<SftpSession>,
    ssh_handle: Arc<tokio::sync::Mutex<Handle<ClientHandler>>>,
}

#[derive(Default)]
pub struct SftpManager {
    sessions: Arc<Mutex<HashMap<String, ActiveSftpSession>>>,
}

impl SftpManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn connect_sftp(
        &self,
        db: Arc<VaultDb>,
        verifier: Arc<dyn HostKeyVerifier>,
        host_id: &str,
    ) -> AppResult<SftpConnectResponse> {
        let handle = connect_and_authenticate(db, verifier, host_id).await?;
        let channel = handle
            .channel_open_session()
            .await
            .map_err(|e| AppError::Sftp(format!("Failed to open SSH channel for SFTP: {e}")))?;

        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| AppError::Sftp(format!("Failed to request SFTP subsystem: {e}")))?;

        let sftp = SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| AppError::Sftp(format!("Failed to initialize SFTP session: {e}")))?;
        sftp.set_timeout(30);

        let remote_home = sftp
            .canonicalize(".")
            .await
            .unwrap_or_else(|_| "/".to_string());

        let sftp_id = Uuid::new_v4().to_string();
        if let Ok(mut guard) = self.sessions.lock() {
            guard.insert(
                sftp_id.clone(),
                ActiveSftpSession {
                    sftp: Arc::new(sftp),
                    ssh_handle: Arc::new(tokio::sync::Mutex::new(handle)),
                },
            );
        }

        Ok(SftpConnectResponse {
            sftp_id,
            remote_home,
        })
    }

    fn get_sftp(&self, sftp_id: &str) -> AppResult<Arc<SftpSession>> {
        self.sessions
            .lock()
            .map_err(|_| AppError::Sftp("SFTP mutex poisoned".into()))?
            .get(sftp_id)
            .map(|s| s.sftp.clone())
            .ok_or_else(|| AppError::NotFound(format!("SFTP session not found: {sftp_id}")))
    }

    pub async fn list_remote_dir(
        &self,
        sftp_id: &str,
        remote_path: &str,
    ) -> AppResult<DirListResponse> {
        let sftp = self.get_sftp(sftp_id)?;
        let raw_target = if remote_path.trim().is_empty() {
            "."
        } else {
            remote_path.trim()
        };

        let current_path = sftp
            .canonicalize(raw_target)
            .await
            .unwrap_or_else(|_| raw_target.to_string());

        let read_dir = sftp.read_dir(&current_path).await.map_err(|e| {
            AppError::Sftp(format!(
                "Failed to list remote directory '{current_path}': {e}"
            ))
        })?;

        let mut entries: Vec<SftpEntry> = read_dir
            .map(|entry| {
                let meta = entry.metadata();
                let is_dir = meta.is_dir();
                let is_symlink = meta.is_symlink();
                let size = meta.len();
                let modified_at = meta
                    .mtime
                    .and_then(|m| Utc.timestamp_opt(m as i64, 0).single())
                    .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string());
                let perms = format!(
                    "{}{}",
                    if is_dir {
                        "d"
                    } else if is_symlink {
                        "l"
                    } else {
                        "-"
                    },
                    meta.permissions()
                );

                SftpEntry {
                    name: entry.file_name(),
                    path: entry.path(),
                    is_dir,
                    size,
                    modified_at,
                    permissions: Some(perms),
                }
            })
            .collect();

        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        Ok(DirListResponse {
            current_path,
            entries,
        })
    }

    pub async fn upload_file(
        &self,
        sftp_id: &str,
        local_path: &str,
        remote_path: &str,
    ) -> AppResult<u64> {
        let sftp = self.get_sftp(sftp_id)?;
        let mut local_file = tokio::fs::File::open(local_path).await?;

        let mut remote_file = sftp.create(remote_path).await.map_err(|e| {
            AppError::Sftp(format!("Failed to create remote file '{remote_path}': {e}"))
        })?;

        let mut buf = vec![0u8; 64 * 1024];
        let mut total_bytes = 0u64;

        loop {
            let n = local_file.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            remote_file
                .write_all(&buf[..n])
                .await
                .map_err(|e| AppError::Sftp(format!("Write error on remote SFTP file: {e}")))?;
            total_bytes += n as u64;
        }

        remote_file
            .close()
            .await
            .map_err(|e| AppError::Sftp(format!("Failed to close remote file: {e}")))?;

        Ok(total_bytes)
    }

    pub async fn download_file(
        &self,
        sftp_id: &str,
        remote_path: &str,
        local_path: &str,
    ) -> AppResult<u64> {
        let sftp = self.get_sftp(sftp_id)?;
        let mut remote_file = sftp.open(remote_path).await.map_err(|e| {
            AppError::Sftp(format!("Failed to open remote file '{remote_path}': {e}"))
        })?;

        let mut local_file = tokio::fs::File::create(local_path).await?;

        let mut buf = vec![0u8; 64 * 1024];
        let mut total_bytes = 0u64;

        loop {
            let n = remote_file
                .read(&mut buf)
                .await
                .map_err(|e| AppError::Sftp(format!("Read error on remote SFTP file: {e}")))?;
            if n == 0 {
                break;
            }
            local_file.write_all(&buf[..n]).await?;
            total_bytes += n as u64;
        }

        local_file.flush().await?;
        let _ = remote_file.close().await;

        Ok(total_bytes)
    }

    pub async fn create_remote_dir(&self, sftp_id: &str, remote_path: &str) -> AppResult<()> {
        let sftp = self.get_sftp(sftp_id)?;
        sftp.create_dir(remote_path).await.map_err(|e| {
            AppError::Sftp(format!(
                "Failed to create remote directory '{remote_path}': {e}"
            ))
        })
    }

    pub async fn delete_remote_entry(
        &self,
        sftp_id: &str,
        remote_path: &str,
        is_dir: bool,
    ) -> AppResult<()> {
        let sftp = self.get_sftp(sftp_id)?;
        if is_dir {
            sftp.remove_dir(remote_path).await.map_err(|e| {
                AppError::Sftp(format!(
                    "Failed to remove remote directory '{remote_path}': {e}"
                ))
            })
        } else {
            sftp.remove_file(remote_path).await.map_err(|e| {
                AppError::Sftp(format!("Failed to remove remote file '{remote_path}': {e}"))
            })
        }
    }

    pub async fn rename_remote_entry(
        &self,
        sftp_id: &str,
        old_path: &str,
        new_path: &str,
    ) -> AppResult<()> {
        let sftp = self.get_sftp(sftp_id)?;
        sftp.rename(old_path, new_path).await.map_err(|e| {
            AppError::Sftp(format!(
                "Failed to rename remote entry '{old_path}' -> '{new_path}': {e}"
            ))
        })
    }

    pub async fn close_sftp(&self, sftp_id: &str) -> AppResult<()> {
        let removed = self
            .sessions
            .lock()
            .ok()
            .and_then(|mut g| g.remove(sftp_id));
        if let Some(session) = removed {
            let _ = session.sftp.close().await;
            let handle = session.ssh_handle.lock().await;
            let _ = handle
                .disconnect(Disconnect::ByApplication, "SFTP closed", "en")
                .await;
        }
        Ok(())
    }
}

pub fn delete_local_entry(local_path: &str, is_dir: bool) -> AppResult<()> {
    let target = PathBuf::from(local_path);
    if is_dir {
        std::fs::remove_dir_all(&target)?;
    } else {
        std::fs::remove_file(&target)?;
    }
    Ok(())
}

pub fn create_local_dir(local_path: &str) -> AppResult<()> {
    std::fs::create_dir_all(PathBuf::from(local_path))?;
    Ok(())
}

pub fn rename_local_entry(old_path: &str, new_path: &str) -> AppResult<()> {
    std::fs::rename(PathBuf::from(old_path), PathBuf::from(new_path))?;
    Ok(())
}

pub fn get_default_local_dir() -> String {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string())
}

pub fn list_local_dir(local_path: Option<String>) -> AppResult<DirListResponse> {
    let raw = local_path.unwrap_or_default();
    let target = if raw.trim().is_empty() || raw.trim() == "~" {
        PathBuf::from(get_default_local_dir())
    } else {
        PathBuf::from(raw.trim())
    };

    let canonical = std::fs::canonicalize(&target).unwrap_or_else(|_| target.clone());
    let clean_parent = canonical
        .to_string_lossy()
        .strip_prefix(r"\\?\")
        .unwrap_or(&canonical.to_string_lossy())
        .to_string();

    let read_dir = std::fs::read_dir(&target)?;

    let mut entries = Vec::new();
    for item in read_dir.flatten() {
        let name = item.file_name().to_string_lossy().to_string();
        let full_path = item.path();
        let clean_path = full_path
            .to_string_lossy()
            .strip_prefix(r"\\?\")
            .unwrap_or(&full_path.to_string_lossy())
            .to_string();

        if let Ok(meta) = item.metadata() {
            let is_dir = meta.is_dir();
            let size = if is_dir { 0 } else { meta.len() };
            let modified_at = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .and_then(|d| Utc.timestamp_opt(d.as_secs() as i64, 0).single())
                .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string());
            let perms = if meta.permissions().readonly() {
                Some("r--r--r--".to_string())
            } else {
                Some("rw-rw-rw-".to_string())
            };

            entries.push(SftpEntry {
                name,
                path: clean_path,
                is_dir,
                size,
                modified_at,
                permissions: perms,
            });
        }
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(DirListResponse {
        current_path: clean_parent,
        entries,
    })
}
