//! Files panel backends: one API over local disk, WSL (UNC paths) and SFTP.
//! Errors that the UI reacts to are `AppError::Files("<CODE>: <message>")`.

pub mod commands;
pub mod local;
pub mod manager;
pub mod nested;
pub mod sftp;
pub mod watch;
pub mod wsl;

use crate::error::{AppError, AppResult};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

pub const ERR_CONFLICT: &str = "CONFLICT";
pub const ERR_TOO_LARGE: &str = "TOO_LARGE";
pub const ERR_BINARY: &str = "BINARY";
pub const ERR_EXISTS: &str = "EXISTS";
pub const ERR_UNSUPPORTED: &str = "UNSUPPORTED";

/// Files bigger than this are never opened in the editor.
pub const MAX_EDITABLE_BYTES: u64 = 5 * 1024 * 1024;
/// How much of a file is scanned for NUL bytes to detect binary content.
const BINARY_SNIFF_BYTES: usize = 8 * 1024;

/// Which terminal tab a files call belongs to. `host_id` lets SSH saves reconnect
/// after the tab's own connection dropped.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilesTarget {
    pub session_id: String,
    pub host_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub mtime_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileContent {
    /// LF-normalized text; `line_ending` says how it is stored on disk.
    pub text: String,
    pub line_ending: String,
    pub size: u64,
    pub mtime_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileStat {
    pub path: String,
    pub exists: bool,
    pub is_dir: bool,
    pub size: u64,
    pub mtime_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteOutcome {
    pub recycled: bool,
}

/// What the panel should show for a tab right now.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilesContext {
    /// "local" | "wsl" | "ssh" | "unsupported" | "nested"
    pub kind: String,
    /// Folder the tab's shell is in (None for local tabs: the UI tracks it via OSC 9;9).
    pub cwd: Option<String>,
    pub home: Option<String>,
    /// "windows" | "posix"
    pub path_style: String,
    /// Why the panel is unavailable (unsupported / nested).
    pub reason: Option<String>,
}

#[async_trait]
pub trait FsBackend: Send + Sync {
    /// Direct children only, folders first, then case-insensitive by name.
    async fn list_dir(&self, path: &str) -> AppResult<Vec<FileEntry>>;
    async fn read_text(&self, path: &str) -> AppResult<FileContent>;
    /// Refuses with `CONFLICT` when `expected_mtime_ms` no longer matches the file.
    async fn write_text(
        &self,
        path: &str,
        text: &str,
        line_ending: &str,
        expected_mtime_ms: Option<i64>,
    ) -> AppResult<FileStat>;
    async fn create_file(&self, path: &str) -> AppResult<()>;
    async fn create_dir(&self, path: &str) -> AppResult<()>;
    async fn rename(&self, from: &str, to: &str) -> AppResult<()>;
    async fn delete(&self, path: &str, is_dir: bool) -> AppResult<DeleteOutcome>;
    /// A missing path is `exists: false`, not an error.
    async fn stat(&self, path: &str) -> AppResult<FileStat>;
}

pub fn files_err(code: &str, message: impl std::fmt::Display) -> AppError {
    AppError::Files(format!("{code}: {message}"))
}

/// True when the caller's view of the file (`expected`) is out of date.
/// `None` expected means "overwrite whatever is there".
pub fn is_stale(expected_ms: Option<i64>, current_ms: Option<i64>) -> bool {
    match expected_ms {
        None => false,
        Some(expected) => current_ms != Some(expected),
    }
}

pub fn system_time_ms(time: SystemTime) -> Option<i64> {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as i64)
}

/// Bytes from disk -> LF-normalized text + `"crlf"` / `"lf"`; binary or invalid UTF-8 is refused.
pub fn decode_text(bytes: &[u8]) -> AppResult<(String, &'static str)> {
    let sniff = &bytes[..bytes.len().min(BINARY_SNIFF_BYTES)];
    if sniff.contains(&0u8) {
        return Err(files_err(ERR_BINARY, "Binary file, not opened"));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| files_err(ERR_BINARY, "Not valid UTF-8 text, not opened"))?;
    if text.contains("\r\n") {
        Ok((text.replace("\r\n", "\n"), "crlf"))
    } else {
        Ok((text.to_string(), "lf"))
    }
}

/// Editor text -> bytes for disk, restoring CRLF when the file used it.
pub fn encode_text(text: &str, line_ending: &str) -> Vec<u8> {
    let normalized = text.replace("\r\n", "\n");
    if line_ending == "crlf" {
        normalized.replace('\n', "\r\n").into_bytes()
    } else {
        normalized.into_bytes()
    }
}
