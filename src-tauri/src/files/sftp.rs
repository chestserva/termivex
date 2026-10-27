//! Vault SSH tabs: files over an SFTP channel on the tab's own SSH connection, and the
//! shell's folder via a hidden exec channel on that same connection.

use super::{
    decode_text, encode_text, files_err, is_stale, DeleteOutcome, FileContent, FileEntry, FileStat,
    FsBackend, ERR_CONFLICT, ERR_EXISTS, ERR_TOO_LARGE, MAX_EDITABLE_BYTES,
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

/// Finds the interactive shell of this connection and prints its folder. The exec
/// command and the terminal's shell are both children of the same per-connection sshd
/// process; the terminal's shell is the one that owns a TTY. Linux only (/proc).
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

/// SFTP handshake on an already-open channel (no connection lock needed).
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

/// Folder of the terminal's shell on the server, or None if it can't be determined.
pub async fn ssh_shell_cwd(handle: &Handle<ClientHandler>) -> AppResult<Option<String>> {
    let channel = handle
        .channel_open_session()
        .await
        .map_err(|e| AppError::Ssh(format!("Failed to open exec channel: {e}")))?;
    ssh_shell_cwd_on(channel).await
}

/// Runs the folder lookup on an already-open channel (no connection lock needed).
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
            // Follow symlinks so linked folders can be expanded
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
        // A symlink (even one to a folder, which the tree shows as a folder) is removed
        // as a link. Recursing into it would delete the target's contents.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::is_stale;

    #[test]
    fn sftp_mtime_is_reported_in_ms() {
        assert_eq!(
            mtime_seconds_to_ms(Some(1_700_000_000)),
            Some(1_700_000_000_000)
        );
        assert_eq!(mtime_seconds_to_ms(None), None);
    }

    /// Proxy for plan Checkpoint B: a real OpenSSH server (throwaway, unprivileged, in WSL).
    /// Setup: /tmp/tx-sshd with host/client keys, sshd -D on 0.0.0.0:2222, user "dev".
    #[tokio::test]
    #[ignore = "needs the throwaway WSL sshd on 127.0.0.1:2222"]
    async fn shell_cwd_and_sftp_crud_against_real_sshd() {
        use russh::keys::{decode_secret_key, PrivateKeyWithHashAlg};

        let pem = std::fs::read_to_string(r"\\wsl.localhost\Ubuntu-24.04\tmp\tx-sshd\client")
            .expect("client key");
        let key = decode_secret_key(&pem, None).expect("decode key");
        let config = Arc::new(russh::client::Config::default());
        let mut handle = russh::client::connect(config, ("127.0.0.1", 2222), ClientHandler)
            .await
            .expect("connect");
        let auth = handle
            .authenticate_publickey("dev", PrivateKeyWithHashAlg::new(Arc::new(key), None))
            .await
            .expect("auth");
        assert!(auth.success());

        // The terminal: an interactive PTY shell on this connection, like Terminux opens
        let shell = handle.channel_open_session().await.unwrap();
        shell
            .request_pty(true, "xterm-256color", 100, 30, 0, 0, &[])
            .await
            .unwrap();
        shell.request_shell(true).await.unwrap();
        shell.data(&b"cd /usr/share\n"[..]).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(1200)).await;

        let cwd = ssh_shell_cwd(&handle).await.expect("cwd lookup");
        assert_eq!(cwd.as_deref(), Some("/usr/share"));

        shell.data(&b"cd /tmp\n"[..]).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
        assert_eq!(
            ssh_shell_cwd(&handle).await.unwrap().as_deref(),
            Some("/tmp")
        );

        // SFTP CRUD on the same connection
        let fs = SftpFs {
            sftp: Arc::new(open_sftp(&handle).await.expect("sftp")),
        };
        let base = format!("/tmp/tx-sftp-{}", uuid::Uuid::new_v4());
        let file = format!("{base}/my notes.txt");
        fs.create_dir(&base).await.unwrap();
        fs.create_file(&file).await.unwrap();
        assert!(fs
            .create_file(&file)
            .await
            .unwrap_err()
            .to_string()
            .starts_with("EXISTS"));

        let written = fs.write_text(&file, "x\ny", "crlf", None).await.unwrap();
        let read = fs.read_text(&file).await.unwrap();
        assert_eq!(read.text, "x\ny");
        assert_eq!(read.line_ending, "crlf");
        assert_eq!(read.mtime_ms, written.mtime_ms);

        let stale = read.mtime_ms.map(|m| m - 5000);
        assert!(fs
            .write_text(&file, "mine", "lf", stale)
            .await
            .unwrap_err()
            .to_string()
            .starts_with("CONFLICT"));

        fs.create_dir(&format!("{base}/sub")).await.unwrap();
        let renamed = format!("{base}/sub/renamed.txt");
        fs.rename(&file, &renamed).await.unwrap();
        let names: Vec<String> = fs
            .list_dir(&base)
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, vec!["sub".to_string()]);

        let outcome = fs.delete(&base, true).await.unwrap();
        assert!(!outcome.recycled);
        assert!(!fs.stat(&base).await.unwrap().exists);
    }

    /// Final review #4: deleting a symlink to a folder must remove only the link.
    #[tokio::test]
    #[ignore = "needs the throwaway WSL sshd on 127.0.0.1:2222"]
    async fn deleting_a_symlinked_folder_keeps_its_target() {
        use russh::keys::{decode_secret_key, PrivateKeyWithHashAlg};

        let pem =
            std::fs::read_to_string(r"\\wsl.localhost\Ubuntu-24.04\tmp\tx-sshd\client").unwrap();
        let key = decode_secret_key(&pem, None).unwrap();
        let mut handle = russh::client::connect(
            Arc::new(russh::client::Config::default()),
            ("127.0.0.1", 2222),
            ClientHandler,
        )
        .await
        .unwrap();
        assert!(handle
            .authenticate_publickey("dev", PrivateKeyWithHashAlg::new(Arc::new(key), None))
            .await
            .unwrap()
            .success());
        let fs = SftpFs {
            sftp: Arc::new(open_sftp(&handle).await.unwrap()),
        };

        let base = format!("/tmp/tx-link-{}", uuid::Uuid::new_v4());
        let target = format!("{base}/releases/1");
        let link = format!("{base}/current");
        fs.create_dir(&base).await.unwrap();
        fs.create_dir(&format!("{base}/releases")).await.unwrap();
        fs.create_dir(&target).await.unwrap();
        fs.write_text(&format!("{target}/app.txt"), "keep me", "lf", None)
            .await
            .unwrap();
        // `current -> releases/1`, made with ln -s so argument order is unambiguous
        let mut ch = handle.channel_open_session().await.unwrap();
        ch.exec(true, format!("ln -s {target} {link}"))
            .await
            .unwrap();
        while let Some(msg) = ch.wait().await {
            if matches!(
                msg,
                ChannelMsg::Eof | ChannelMsg::Close | ChannelMsg::ExitStatus { .. }
            ) {
                break;
            }
        }

        let listed = fs.list_dir(&base).await.unwrap();
        let current = listed
            .iter()
            .find(|e| e.name == "current")
            .expect("link listed");
        assert!(
            current.is_symlink && current.is_dir,
            "UI sees the link as a folder"
        );

        fs.delete(&link, current.is_dir).await.unwrap();
        assert!(!fs.stat(&link).await.unwrap().exists, "link removed");
        assert_eq!(
            fs.read_text(&format!("{target}/app.txt"))
                .await
                .unwrap()
                .text,
            "keep me",
            "target folder untouched"
        );
        fs.delete(&base, true).await.unwrap();
    }

    #[test]
    fn stale_check_used_by_every_backend() {
        assert!(is_stale(Some(1000), Some(2000)));
        assert!(!is_stale(None, Some(2000)));
        assert!(!is_stale(Some(2000), Some(2000)));
        assert!(is_stale(Some(2000), None));
    }
}
