//! Resolves a terminal tab (`FilesTarget`) to the backend that serves its files.

use super::local::LocalFs;
use super::nested::{nested_program, process_cwd};
use super::sftp::{open_sftp, open_sftp_on, ssh_shell_cwd_on, SftpFs};
use std::time::Duration;

/// Bounds for SSH round trips so a slow or dead link never hangs the panel or tab close.
const SSH_CWD_TIMEOUT: Duration = Duration::from_secs(5);
const SSH_SFTP_TIMEOUT: Duration = Duration::from_secs(15);
use super::watch::LocalWatcher;
use super::wsl::{linux_to_unc, unc_to_linux, wsl_cwd};
use super::{
    files_err, FileEntry, FileStat, FilesContext, FilesTarget, FsBackend, ERR_UNSUPPORTED,
};
use crate::error::AppResult;
use crate::ssh_manager::{connect_and_authenticate, ClientHandler};
use crate::AppState;
use russh::client::Handle;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub const NESTED_REASON: &str =
    "Files isn't available inside a nested SSH/WSL session — open it from the Vault / a WSL tab";
const SSHCFG_REASON: &str =
    "Files isn't available for ~/.ssh/config hosts opened through ssh.exe. Add the host to the Vault to use Files.";

/// Translates the paths the UI shows into paths on disk, and back.
#[derive(Debug, Clone)]
pub enum PathMapper {
    Identity,
    /// UI paths are Linux paths (`/home/dev/app`); disk paths are `\\wsl.localhost\<distro>\...`
    Wsl {
        distro: String,
    },
}

impl PathMapper {
    pub fn to_disk(&self, ui_path: &str) -> String {
        match self {
            PathMapper::Identity => ui_path.to_string(),
            PathMapper::Wsl { distro } => linux_to_unc(distro, ui_path),
        }
    }

    pub fn to_ui(&self, disk_path: &str) -> String {
        match self {
            PathMapper::Identity => disk_path.to_string(),
            PathMapper::Wsl { .. } => unc_to_linux(disk_path)
                .map(|(_, linux)| linux)
                .unwrap_or_else(|| disk_path.to_string()),
        }
    }

    pub fn entry_to_ui(&self, mut entry: FileEntry) -> FileEntry {
        entry.path = self.to_ui(&entry.path);
        entry
    }

    pub fn stat_to_ui(&self, mut stat: FileStat) -> FileStat {
        stat.path = self.to_ui(&stat.path);
        stat
    }
}

fn native_path_style() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else {
        "posix"
    }
}

pub struct FilesManager {
    local: Arc<LocalFs>,
    wsl: Arc<LocalFs>,
    /// Distro of each WSL tab, learned by `context()` (avoids running wsl.exe per file op)
    wsl_distros: Mutex<HashMap<String, String>>,
    /// One folder watcher per local tab with an open Files panel
    watchers: Mutex<HashMap<String, LocalWatcher>>,
    /// SFTP per SSH tab (key: session id), or per host after the tab's connection dropped
    /// (key: "host:<id>", which also owns that standalone connection)
    sftp: Mutex<HashMap<String, SftpEntry>>,
    /// Remote home per SSH tab
    ssh_homes: Mutex<HashMap<String, String>>,
    /// Host each SSH tab came from, remembered while its connection is alive so a save
    /// after a drop can reconnect even when the UI has no host id (~/.ssh/config tabs)
    ssh_hosts: Mutex<HashMap<String, String>>,
    /// Kind of each local/WSL tab, kept after its shell exits so open editors stay saveable
    known: Mutex<HashMap<String, KnownTab>>,
}

/// What a local PTY tab was, remembered until the tab is closed.
#[derive(Debug, Clone, PartialEq)]
pub enum KnownTab {
    Local,
    Wsl(String),
}

#[derive(Clone)]
struct SftpEntry {
    fs: Arc<SftpFs>,
    /// Keeps a reconnect-for-save connection alive (None when riding the tab's connection)
    _own_connection: Option<Arc<Handle<ClientHandler>>>,
}

/// Payload of the `files-changed` event.
#[derive(Debug, Clone, serde::Serialize)]
pub struct FilesChangedPayload {
    pub session_id: String,
    pub paths: Vec<String>,
}

impl Default for FilesManager {
    fn default() -> Self {
        Self::new()
    }
}

impl FilesManager {
    pub fn new() -> Self {
        Self {
            local: Arc::new(LocalFs {
                use_recycle_bin: true,
            }),
            wsl: Arc::new(LocalFs {
                use_recycle_bin: false,
            }),
            wsl_distros: Mutex::new(HashMap::new()),
            watchers: Mutex::new(HashMap::new()),
            sftp: Mutex::new(HashMap::new()),
            ssh_homes: Mutex::new(HashMap::new()),
            ssh_hosts: Mutex::new(HashMap::new()),
            known: Mutex::new(HashMap::new()),
        }
    }

    fn cached_sftp(&self, key: &str) -> Option<SftpEntry> {
        self.sftp.lock().ok().and_then(|m| m.get(key).cloned())
    }

    /// SFTP for an SSH tab: its own connection while alive; after a drop, a fresh
    /// connection to the same Vault host so unsaved edits can still be saved.
    async fn ssh_backend(&self, app: &AppState, target: &FilesTarget) -> AppResult<Arc<SftpFs>> {
        let id = target.session_id.as_str();
        if let Some((handle, host)) = app.ssh.session_handle(id) {
            if let (Some(host), Ok(mut m)) = (host, self.ssh_hosts.lock()) {
                m.insert(id.to_string(), host);
            }
            if let Some(entry) = self.cached_sftp(id) {
                return Ok(entry.fs);
            }
            // Hold the connection lock only to open the channel; the handshake runs unlocked
            let channel = {
                let guard = handle.lock().await;
                guard
                    .channel_open_session()
                    .await
                    .map_err(|e| files_err("SSH", format!("Failed to open SFTP channel: {e}")))?
            };
            let session = tokio::time::timeout(SSH_SFTP_TIMEOUT, open_sftp_on(channel))
                .await
                .map_err(|_| files_err("SSH", "SFTP did not respond in time"))??;
            let fs = Arc::new(SftpFs {
                sftp: Arc::new(session),
            });
            if let Ok(mut m) = self.sftp.lock() {
                m.insert(
                    id.to_string(),
                    SftpEntry {
                        fs: fs.clone(),
                        _own_connection: None,
                    },
                );
            }
            return Ok(fs);
        }

        // The tab's connection is gone: its cached SFTP channel died with it
        if let Ok(mut m) = self.sftp.lock() {
            m.remove(id);
        }
        let remembered = self.ssh_hosts.lock().ok().and_then(|m| m.get(id).cloned());
        let Some(host_id) = target
            .host_id
            .clone()
            .filter(|h| !h.is_empty())
            .or(remembered)
        else {
            return Err(files_err(ERR_UNSUPPORTED, "This SSH session has ended"));
        };
        let host_id = host_id.as_str();
        let key = format!("host:{host_id}");
        if let Some(entry) = self.cached_sftp(&key) {
            return Ok(entry.fs);
        }
        let handle = connect_and_authenticate(&app.db, host_id).await?;
        let session = tokio::time::timeout(SSH_SFTP_TIMEOUT, open_sftp(&handle))
            .await
            .map_err(|_| files_err("SSH", "SFTP did not respond in time"))??;
        let fs = Arc::new(SftpFs {
            sftp: Arc::new(session),
        });
        if let Ok(mut m) = self.sftp.lock() {
            m.insert(
                key,
                SftpEntry {
                    fs: fs.clone(),
                    _own_connection: Some(Arc::new(handle)),
                },
            );
        }
        Ok(fs)
    }

    async fn ssh_context(&self, app: &AppState, target: &FilesTarget) -> AppResult<FilesContext> {
        let id = target.session_id.as_str();
        let Some((handle, _)) = app.ssh.session_handle(id) else {
            return Ok(Self::unsupported("This SSH session has ended."));
        };
        let fs = self.ssh_backend(app, target).await?;
        let cached_home = self.ssh_homes.lock().ok().and_then(|m| m.get(id).cloned());
        let home = match cached_home {
            Some(h) => h,
            None => {
                let h = fs
                    .sftp
                    .canonicalize(".")
                    .await
                    .unwrap_or_else(|_| "/".into());
                if let Ok(mut m) = self.ssh_homes.lock() {
                    m.insert(id.to_string(), h.clone());
                }
                h
            }
        };
        // Until proven on a real server (plan Checkpoint B) a failed lookup falls back to home
        let cwd = async {
            let channel = {
                let guard = handle.lock().await;
                guard.channel_open_session().await.ok()?
            };
            ssh_shell_cwd_on(channel).await.ok().flatten()
        };
        let cwd = tokio::time::timeout(SSH_CWD_TIMEOUT, cwd)
            .await
            .ok()
            .flatten();
        Ok(FilesContext {
            kind: "ssh".into(),
            cwd: Some(cwd.unwrap_or_else(|| home.clone())),
            home: Some(home),
            path_style: "posix".into(),
            reason: None,
        })
    }

    /// Watch a local tab's expanded folders and open files; changes are emitted as
    /// `files-changed`. Other tab kinds poll instead, so this is a no-op for them.
    pub fn watch(
        &self,
        app: &AppState,
        handle: tauri::AppHandle,
        session_id: &str,
        dirs: &[String],
        files: &[String],
    ) -> AppResult<()> {
        if !self.is_local(app, session_id) {
            return Ok(());
        }
        let mut watchers = self
            .watchers
            .lock()
            .map_err(|_| files_err("WATCH", "watcher lock poisoned"))?;
        if !watchers.contains_key(session_id) {
            let sid = session_id.to_string();
            let watcher = LocalWatcher::new(move |paths| {
                use tauri::Emitter;
                let _ = handle.emit(
                    "files-changed",
                    FilesChangedPayload {
                        session_id: sid.clone(),
                        paths,
                    },
                );
            })?;
            watchers.insert(session_id.to_string(), watcher);
        }
        if let Some(watcher) = watchers.get_mut(session_id) {
            watcher.set_paths(dirs, files)?;
        }
        Ok(())
    }

    /// Drop everything held for a closed terminal tab.
    pub fn forget(&self, session_id: &str) {
        if let Ok(mut w) = self.watchers.lock() {
            w.remove(session_id);
        }
        if let Ok(mut d) = self.wsl_distros.lock() {
            d.remove(session_id);
        }
        if let Ok(mut s) = self.sftp.lock() {
            s.remove(session_id);
        }
        if let Ok(mut h) = self.ssh_homes.lock() {
            h.remove(session_id);
        }
        if let Ok(mut h) = self.ssh_hosts.lock() {
            h.remove(session_id);
        }
        if let Ok(mut k) = self.known.lock() {
            k.remove(session_id);
        }
    }

    fn unsupported(reason: &str) -> FilesContext {
        FilesContext {
            kind: "unsupported".into(),
            cwd: None,
            home: None,
            path_style: native_path_style().into(),
            reason: Some(reason.to_string()),
        }
    }

    async fn lookup_wsl(&self, session_id: &str) -> AppResult<super::wsl::WslCwd> {
        let tag = session_id.to_string();
        let found = tokio::task::spawn_blocking(move || wsl_cwd(&tag))
            .await
            .map_err(|e| files_err("WSL", e))??;
        if let Ok(mut map) = self.wsl_distros.lock() {
            map.insert(session_id.to_string(), found.distro.clone());
        }
        Ok(found)
    }

    pub async fn context(&self, app: &AppState, target: &FilesTarget) -> AppResult<FilesContext> {
        let id = target.session_id.as_str();
        if id.starts_with("pty-sshcfg-") {
            return Ok(Self::unsupported(SSHCFG_REASON));
        }
        if id.starts_with("ssh-") {
            return self.ssh_context(app, target).await;
        }
        if !id.starts_with("pty-") {
            return Ok(Self::unsupported("Files isn't available for this tab yet."));
        }
        let Some(info) = app.pty.session_info(id) else {
            return Ok(Self::unsupported("This terminal session has ended."));
        };

        if info.shell == "wsl" {
            let found = self.lookup_wsl(id).await?;
            return Ok(FilesContext {
                kind: "wsl".into(),
                cwd: Some(found.cwd),
                home: Some(found.home),
                path_style: "posix".into(),
                reason: None,
            });
        }

        let nested = match info.pid {
            Some(pid) => tokio::task::spawn_blocking(move || nested_program(pid))
                .await
                .ok()
                .flatten(),
            None => None,
        };
        if nested.is_some() {
            return Ok(FilesContext {
                kind: "nested".into(),
                cwd: None,
                home: None,
                path_style: native_path_style().into(),
                reason: Some(NESTED_REASON.into()),
            });
        }

        Ok(FilesContext {
            kind: "local".into(),
            // Windows shells report their folder via OSC 9;9 to the UI instead
            cwd: info.pid.and_then(process_cwd),
            home: std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .ok(),
            path_style: native_path_style().into(),
            reason: None,
        })
    }

    /// Backend for file operations. Nested state is deliberately ignored here: editor tabs
    /// opened before the nested session still point at valid local files and stay saveable.
    pub async fn backend(
        &self,
        app: &AppState,
        target: &FilesTarget,
    ) -> AppResult<(Arc<dyn FsBackend>, PathMapper)> {
        let id = target.session_id.as_str();
        if id.starts_with("ssh-") {
            let fs: Arc<dyn FsBackend> = self.ssh_backend(app, target).await?;
            return Ok((fs, PathMapper::Identity));
        }
        let info = if id.starts_with("pty-") && !id.starts_with("pty-sshcfg-") {
            app.pty.session_info(id)
        } else {
            None
        };
        match info {
            Some(info) if info.shell == "wsl" => {
                let cached = self
                    .wsl_distros
                    .lock()
                    .ok()
                    .and_then(|m| m.get(id).cloned());
                let distro = match cached {
                    Some(d) => d,
                    None => self.lookup_wsl(id).await?.distro,
                };
                self.remember(id, KnownTab::Wsl(distro.clone()));
                Ok((self.wsl.clone(), PathMapper::Wsl { distro }))
            }
            Some(_) => {
                self.remember(id, KnownTab::Local);
                Ok((self.local.clone(), PathMapper::Identity))
            }
            // The shell exited but the tab (and its editors) is still open
            None => self
                .known_backend(id)
                .ok_or_else(|| files_err(ERR_UNSUPPORTED, "Files isn't available for this tab")),
        }
    }

    pub fn remember(&self, session_id: &str, kind: KnownTab) {
        if let Ok(mut k) = self.known.lock() {
            k.insert(session_id.to_string(), kind);
        }
    }

    pub fn known_backend(&self, session_id: &str) -> Option<(Arc<dyn FsBackend>, PathMapper)> {
        let kind = self.known.lock().ok()?.get(session_id).cloned()?;
        Some(match kind {
            KnownTab::Local => (self.local.clone(), PathMapper::Identity),
            KnownTab::Wsl(distro) => (self.wsl.clone(), PathMapper::Wsl { distro }),
        })
    }

    /// True when the tab is a plain local (Windows) terminal.
    pub fn is_local(&self, app: &AppState, session_id: &str) -> bool {
        !session_id.starts_with("pty-sshcfg-")
            && app
                .pty
                .session_info(session_id)
                .is_some_and(|i| i.shell != "wsl")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Final review #7: after the shell exits, local/WSL files must stay saveable.
    #[test]
    fn remembers_tab_kind_after_the_shell_is_gone() {
        let m = FilesManager::new();
        assert!(m.known_backend("pty-a").is_none());

        m.remember("pty-a", KnownTab::Local);
        let (_, map) = m.known_backend("pty-a").expect("local remembered");
        assert!(matches!(map, PathMapper::Identity));

        m.remember("pty-b", KnownTab::Wsl("Ubuntu-24.04".into()));
        let (_, map) = m.known_backend("pty-b").expect("wsl remembered");
        assert!(matches!(map, PathMapper::Wsl { ref distro } if distro == "Ubuntu-24.04"));

        m.forget("pty-a");
        assert!(m.known_backend("pty-a").is_none());
    }
}
