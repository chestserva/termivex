use super::{
    DeleteOutcome, ERR_CONFLICT, ERR_EXISTS, ERR_TOO_LARGE, FileContent, FileEntry, FileStat,
    FsBackend, MAX_EDITABLE_BYTES, decode_text, encode_text, files_err, is_stale,
};
use crate::error::{AppError, AppResult};
use crate::ssh_manager::ClientHandler;
use async_trait::async_trait;
use russh::client::{Handle, Msg};
use russh::{Channel, ChannelMsg};
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::StatusCode;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const SHELL_CWD_SCRIPT: &str = r#"P=$(ps -o ppid= -p $$ | tr -d ' ')
for c in $(ps -o pid=,tty= --ppid "$P" | awk '$2!="?"{print $1}'); do readlink "/proc/$c/cwd" && break; done"#;

pub fn mtime_seconds_to_ms(mtime: Option<u32>) -> Option<i64> {
    mtime.map(|s| s as i64 * 1000)
}

fn sftp_err(context: &str, e: russh_sftp::client::error::Error) -> AppError {
    AppError::Sftp(format!("{context}: {e}"))
}

fn is_not_found(e: &russh_sftp::client::error::Error) -> bool {
    matches!(e, russh_sftp::client::error::Error::Status(s) if s.status_code == StatusCode::NoSuchFile)
}

pub async fn open_sftp(handle: &Handle<ClientHandler>) -> AppResult<SftpSession> {
    let channel = handle
        .channel_open_session()
        .await
        .map_err(|e| AppError::Sftp(format!("Failed to open SSH channel for Files: {e}")))?;
    open_sftp_on(channel).await
}

pub async fn open_sftp_on(channel: Channel<Msg>) -> AppResult<SftpSession> {
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|e| AppError::Sftp(format!("Server refused the SFTP subsystem: {e}")))?;
    let sftp = SftpSession::new(channel.into_stream())
        .await
        .map_err(|e| sftp_err("Failed to start SFTP", e))?;
    sftp.set_timeout(30);
    Ok(sftp)
}

pub async fn ssh_shell_cwd(handle: &Handle<ClientHandler>) -> AppResult<Option<String>> {
    let channel = handle
        .channel_open_session()
        .await
        .map_err(|e| AppError::Ssh(format!("Failed to open exec channel: {e}")))?;
    ssh_shell_cwd_on(channel).await
}

pub async fn ssh_shell_cwd_on(mut channel: Channel<Msg>) -> AppResult<Option<String>> {
    channel
        .exec(true, SHELL_CWD_SCRIPT)
        .await
        .map_err(|e| AppError::Ssh(format!("Failed to run folder lookup: {e}")))?;
    let mut out = Vec::new();
    while let Some(msg) = channel.wait().await {
        match msg {
            ChannelMsg::Data { ref data } => out.extend_from_slice(data),
            ChannelMsg::Eof | ChannelMsg::Close => break,
            _ => {}
        }
    }
    let text = String::from_utf8_lossy(&out);
    Ok(text
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with('/'))
        .map(str::to_string))
}

pub struct SftpFs {
    pub sftp: Arc<SftpSession>,
}

impl SftpFs {
    async fn exists(&self, path: &str) -> AppResult<bool> {
        self.sftp
            .try_exists(path)
            .await
            .map_err(|e| sftp_err("Failed to check path", e))
    }

    async fn remove_tree(&self, path: &str) -> AppResult<()> {
        let entries = self
            .sftp
            .read_dir(path)
            .await
            .map_err(|e| sftp_err(&format!("Failed to list '{path}'"), e))?;
        for entry in entries {
            let child = entry.path();
            let meta = entry.metadata();
            if meta.is_dir() && !meta.is_symlink() {
                Box::pin(self.remove_tree(&child)).await?;
            } else {
                self.sftp
                    .remove_file(child.clone())
                    .await
                    .map_err(|e| sftp_err(&format!("Failed to delete '{child}'"), e))?;
            }
        }
        self.sftp
            .remove_dir(path)
            .await
            .map_err(|e| sftp_err(&format!("Failed to delete '{path}'"), e))
    }
}

#[async_trait]
impl FsBackend for SftpFs {
    async fn list_dir(&self, path: &str) -> AppResult<Vec<FileEntry>> {
        let entries = self
            .sftp
            .read_dir(path)
            .await
            .map_err(|e| sftp_err(&format!("Failed to list '{path}'"), e))?;
        let mut out = Vec::new();
        for entry in entries {
            let meta = entry.metadata();
            let full = entry.path();
            let is_symlink = meta.is_symlink();
            let is_dir = if is_symlink {
                self.sftp
                    .metadata(full.clone())
                    .await
                    .map(|m| m.is_dir())
                    .unwrap_or(false)
            } else {
                meta.is_dir()
            };
            out.push(FileEntry {
                name: entry.file_name(),
                path: full,
                is_dir,
                is_symlink,
                size: if is_dir { 0 } else { meta.len() },
                mtime_ms: mtime_seconds_to_ms(meta.mtime),
            });
        }
        out.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(out)
    }

    async fn read_text(&self, path: &str) -> AppResult<FileContent> {
        let meta = self
            .sftp
            .metadata(path)
            .await
            .map_err(|e| sftp_err(&format!("Failed to open '{path}'"), e))?;
        if meta.len() > MAX_EDITABLE_BYTES {
            return Err(files_err(
                ERR_TOO_LARGE,
                format!(
                    "File is {} bytes; the editor opens files up to 5 MB",
                    meta.len()
                ),
            ));
        }
        let mut file = self
            .sftp
            .open(path)
            .await
            .map_err(|e| sftp_err(&format!("Failed to open '{path}'"), e))?;
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        file.read_to_end(&mut bytes).await?;
        let (text, line_ending) = decode_text(&bytes)?;
        Ok(FileContent {
            text,
            line_ending: line_ending.to_string(),
            size: meta.len(),
            mtime_ms: mtime_seconds_to_ms(meta.mtime),
        })
    }

    async fn write_text(
        &self,
        path: &str,
        text: &str,
        line_ending: &str,
        expected_mtime_ms: Option<i64>,
    ) -> AppResult<FileStat> {
        let current = self.stat(path).await?;
        if is_stale(expected_mtime_ms, current.mtime_ms) {
            return Err(files_err(
                ERR_CONFLICT,
                format!("'{path}' changed on disk since it was opened"),
            ));
        }
        let mut file = self
            .sftp
            .create(path)
            .await
            .map_err(|e| sftp_err(&format!("Failed to write '{path}'"), e))?;
        file.write_all(&encode_text(text, line_ending)).await?;
        file.shutdown().await?;
        self.stat(path).await
    }

    async fn create_file(&self, path: &str) -> AppResult<()> {
        if self.exists(path).await? {
            return Err(files_err(ERR_EXISTS, format!("'{path}' already exists")));
        }
        let mut file = self
            .sftp
            .create(path)
            .await
            .map_err(|e| sftp_err(&format!("Failed to create '{path}'"), e))?;
        file.shutdown().await?;
        Ok(())
    }

    async fn create_dir(&self, path: &str) -> AppResult<()> {
        if self.exists(path).await? {
            return Err(files_err(ERR_EXISTS, format!("'{path}' already exists")));
        }
        self.sftp
            .create_dir(path)
            .await
            .map_err(|e| sftp_err(&format!("Failed to create '{path}'"), e))
    }

    async fn rename(&self, from: &str, to: &str) -> AppResult<()> {
        if from != to && self.exists(to).await? {
            return Err(files_err(ERR_EXISTS, format!("'{to}' already exists")));
        }
        self.sftp
            .rename(from, to)
            .await
            .map_err(|e| sftp_err(&format!("Failed to rename '{from}'"), e))
    }

    async fn delete(&self, path: &str, is_dir: bool) -> AppResult<DeleteOutcome> {
        let is_link = self
            .sftp
            .symlink_metadata(path)
            .await
            .map(|m| m.is_symlink())
            .unwrap_or(false);
        if is_dir && !is_link {
            self.remove_tree(path).await?;
        } else {
            self.sftp
                .remove_file(path)
                .await
                .map_err(|e| sftp_err(&format!("Failed to delete '{path}'"), e))?;
        }
        Ok(DeleteOutcome { recycled: false })
    }

    async fn stat(&self, path: &str) -> AppResult<FileStat> {
        match self.sftp.metadata(path).await {
            Ok(meta) => Ok(FileStat {
                path: path.to_string(),
                exists: true,
                is_dir: meta.is_dir(),
                size: if meta.is_dir() { 0 } else { meta.len() },
                mtime_ms: mtime_seconds_to_ms(meta.mtime),
            }),
            Err(e) if is_not_found(&e) => Ok(FileStat {
                path: path.to_string(),
                exists: false,
                is_dir: false,
                size: 0,
                mtime_ms: None,
            }),
            Err(e) => Err(sftp_err(&format!("Failed to stat '{path}'"), e)),
        }
    }
}
