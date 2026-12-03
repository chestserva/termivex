//! Files panel backends: one API over local disk, WSL (UNC paths) and SFTP.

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

pub const MAX_EDITABLE_BYTES: u64 = 5 * 1024 * 1024;
const BINARY_SNIFF_BYTES: usize = 8 * 1024;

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilesContext {
    pub kind: String,
    pub cwd: Option<String>,
    pub home: Option<String>,
    pub path_style: String,
    pub reason: Option<String>,
}

#[async_trait]
pub trait FsBackend: Send + Sync {
    async fn list_dir(&self, path: &str) -> AppResult<Vec<FileEntry>>;
    async fn read_text(&self, path: &str) -> AppResult<FileContent>;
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
    async fn stat(&self, path: &str) -> AppResult<FileStat>;
}

pub fn files_err(code: &str, message: impl std::fmt::Display) -> AppError {
    AppError::Files(format!("{code}: {message}"))
}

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

pub fn encode_text(text: &str, line_ending: &str) -> Vec<u8> {
    let normalized = text.replace("\r\n", "\n");
    if line_ending == "crlf" {
        normalized.replace('\n', "\r\n").into_bytes()
    } else {
        normalized.into_bytes()
    }
}

/// Detect tree-sitter language name from a file path for syntax highlighting.
pub fn language_for_path(path: &str) -> Option<&'static str> {
    let file_name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_lowercase();
    if file_name == "dockerfile" || file_name.starts_with("dockerfile.") {
        return Some("bash");
    }
    if file_name == "makefile" || file_name == "pkgbuild" {
        return Some("bash");
    }
    let ext = file_name.rsplit('.').next()?;
    match ext {
        "rs" => Some("rust"),
        "js" | "mjs" | "cjs" | "jsx" => Some("javascript"),
        "ts" | "mts" | "cts" => Some("typescript"),
        "tsx" => Some("tsx"),
        "py" | "pyi" => Some("python"),
        "json" | "jsonc" => Some("json"),
        "yaml" | "yml" => Some("yaml"),
        "toml" => Some("toml"),
        "md" | "markdown" => Some("markdown"),
        "sh" | "bash" | "zsh" | "fish" | "env" => Some("bash"),
        "html" | "htm" | "xml" | "svg" => Some("html"),
        "css" | "scss" => Some("css"),
        "go" => Some("go"),
        "sql" => Some("sql"),
        _ => None,
    }
}
