//! Resolves a terminal tab (`FilesTarget`) to the backend that serves its files.

use super::local::LocalFs;
use super::nested::nested_program;
use super::watch::LocalWatcher;
use super::wsl::{linux_to_unc, unc_to_linux, wsl_cwd};
use super::{files_err, FileEntry, FileStat, FilesContext, FilesTarget, FsBackend, ERR_UNSUPPORTED};
use crate::error::AppResult;
use crate::AppState;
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

pub struct FilesManager {
    local: Arc<LocalFs>,
    wsl: Arc<LocalFs>,
    /// Distro of each WSL tab, learned by `context()` (avoids running wsl.exe per file op)
    wsl_distros: Mutex<HashMap<String, String>>,
    /// One folder watcher per local tab with an open Files panel
    watchers: Mutex<HashMap<String, LocalWatcher>>,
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
            local: Arc::new(LocalFs { use_recycle_bin: true }),
            wsl: Arc::new(LocalFs { use_recycle_bin: false }),
            wsl_distros: Mutex::new(HashMap::new()),
            watchers: Mutex::new(HashMap::new()),
        }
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
    }

    fn unsupported(reason: &str) -> FilesContext {
        FilesContext {
            kind: "unsupported".into(),
            cwd: None,
            home: None,
            path_style: "windows".into(),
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
                path_style: "windows".into(),
                reason: Some(NESTED_REASON.into()),
            });
        }

        Ok(FilesContext {
            kind: "local".into(),
            cwd: None,
            home: std::env::var("USERPROFILE").ok(),
            path_style: "windows".into(),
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
        let info = if id.starts_with("pty-") && !id.starts_with("pty-sshcfg-") {
            app.pty.session_info(id)
        } else {
            None
        };
        match info {
            Some(info) if info.shell == "wsl" => {
                let cached = self.wsl_distros.lock().ok().and_then(|m| m.get(id).cloned());
                let distro = match cached {
                    Some(d) => d,
                    None => self.lookup_wsl(id).await?.distro,
                };
                Ok((self.wsl.clone(), PathMapper::Wsl { distro }))
            }
            Some(_) => Ok((self.local.clone(), PathMapper::Identity)),
            None => Err(files_err(ERR_UNSUPPORTED, "Files isn't available for this tab")),
        }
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
