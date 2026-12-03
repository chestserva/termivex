//! Resolves a terminal tab (`FilesTarget`) to the backend that serves its files.

use super::local::LocalFs;
use super::nested::{nested_program, process_cwd};
use super::sftp::{SftpFs, open_sftp, open_sftp_on, ssh_shell_cwd_on};
use super::watch::LocalWatcher;
use super::wsl::{linux_to_unc, unc_to_linux, wsl_cwd};
use super::{
    ERR_UNSUPPORTED, FileEntry, FileStat, FilesContext, FilesTarget, FsBackend, files_err,
};
use crate::CoreState;
use crate::error::AppResult;
use crate::events::{CoreEvent, EventBus, FilesChangedPayload};
use crate::ssh_manager::{ClientHandler, connect_and_authenticate};
use russh::client::Handle;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SSH_CWD_TIMEOUT: Duration = Duration::from_secs(5);
const SSH_SFTP_TIMEOUT: Duration = Duration::from_secs(15);

pub const NESTED_REASON: &str =
    "Files isn't available inside a nested SSH/WSL session — open it from the Vault / a WSL tab";
const SSHCFG_REASON: &str = "Files isn't available for ~/.ssh/config hosts opened through ssh. Add the host to the Vault to use Files.";

#[derive(Debug, Clone)]
pub enum PathMapper {
    Identity,
    Wsl { distro: String },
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
    if cfg!(windows) { "windows" } else { "posix" }
}

pub struct FilesManager {
    local: Arc<LocalFs>,
    wsl: Arc<LocalFs>,
    wsl_distros: Mutex<HashMap<String, String>>,
    watchers: Mutex<HashMap<String, LocalWatcher>>,
    sftp: Mutex<HashMap<String, SftpEntry>>,
    ssh_homes: Mutex<HashMap<String, String>>,
    ssh_hosts: Mutex<HashMap<String, String>>,
    known: Mutex<HashMap<String, KnownTab>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum KnownTab {
    Local,
    Wsl(String),
}

#[derive(Clone)]
struct SftpEntry {
    fs: Arc<SftpFs>,
    _own_connection: Option<Arc<Handle<ClientHandler>>>,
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

    async fn ssh_backend(&self, core: &CoreState, target: &FilesTarget) -> AppResult<Arc<SftpFs>> {
        let id = target.session_id.as_str();
        if let Some((handle, host)) = core.ssh.session_handle(id) {
            if let (Some(host), Ok(mut m)) = (host, self.ssh_hosts.lock()) {
                m.insert(id.to_string(), host);
            }
            if let Some(entry) = self.cached_sftp(id) {
                return Ok(entry.fs);
            }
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
        let handle =
            connect_and_authenticate(core.db.clone(), core.host_key_verifier(), host_id).await?;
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

    async fn ssh_context(&self, core: &CoreState, target: &FilesTarget) -> AppResult<FilesContext> {
        let id = target.session_id.as_str();
        let Some((handle, _)) = core.ssh.session_handle(id) else {
            return Ok(Self::unsupported("This SSH session has ended."));
        };
        let fs = self.ssh_backend(core, target).await?;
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

    pub fn watch(
        &self,
        core: &CoreState,
        events: EventBus,
        session_id: &str,
        dirs: &[String],
        files: &[String],
    ) -> AppResult<()> {
        if !self.is_local(core, session_id) {
            return Ok(());
        }
        let mut watchers = self
            .watchers
            .lock()
            .map_err(|_| files_err("WATCH", "watcher lock poisoned"))?;
        if !watchers.contains_key(session_id) {
            let sid = session_id.to_string();
            let watcher = LocalWatcher::new(move |paths| {
                events.emit(CoreEvent::FilesChanged(FilesChangedPayload {
                    session_id: sid.clone(),
                    paths,
                }));
            })?;
            watchers.insert(session_id.to_string(), watcher);
        }
        if let Some(watcher) = watchers.get_mut(session_id) {
            watcher.set_paths(dirs, files)?;
        }
        Ok(())
    }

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

    pub async fn context(&self, core: &CoreState, target: &FilesTarget) -> AppResult<FilesContext> {
        let id = target.session_id.as_str();
        if id.starts_with("pty-sshcfg-") {
            return Ok(Self::unsupported(SSHCFG_REASON));
        }
        if id.starts_with("ssh-") {
            return self.ssh_context(core, target).await;
        }
        if !id.starts_with("pty-") {
            return Ok(Self::unsupported("Files isn't available for this tab yet."));
        }
        let Some(info) = core.pty.session_info(id) else {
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
            cwd: info.pid.and_then(process_cwd),
            home: std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .ok(),
            path_style: native_path_style().into(),
            reason: None,
        })
    }

    pub async fn backend(
        &self,
        core: &CoreState,
        target: &FilesTarget,
    ) -> AppResult<(Arc<dyn FsBackend>, PathMapper)> {
        let id = target.session_id.as_str();
        if id.starts_with("ssh-") {
            let fs: Arc<dyn FsBackend> = self.ssh_backend(core, target).await?;
            return Ok((fs, PathMapper::Identity));
        }
        let info = if id.starts_with("pty-") && !id.starts_with("pty-sshcfg-") {
            core.pty.session_info(id)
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

    pub fn is_local(&self, core: &CoreState, session_id: &str) -> bool {
        !session_id.starts_with("pty-sshcfg-")
            && core
                .pty
                .session_info(session_id)
                .is_some_and(|i| i.shell != "wsl")
    }
}
