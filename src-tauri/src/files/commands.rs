//! Tauri commands for the Files panel. Every call names its terminal tab via `target`.

use super::{
    files_err, DeleteOutcome, FileContent, FileEntry, FileStat, FilesContext, FilesTarget,
    ERR_UNSUPPORTED,
};
use crate::error::AppResult;
use crate::AppState;
use tauri::State;

#[tauri::command]
pub async fn files_context(
    state: State<'_, AppState>,
    target: FilesTarget,
) -> AppResult<FilesContext> {
    state.files.context(&state, &target).await
}

#[tauri::command]
pub async fn files_list(
    state: State<'_, AppState>,
    target: FilesTarget,
    path: String,
) -> AppResult<Vec<FileEntry>> {
    let (fs, map) = state.files.backend(&state, &target).await?;
    let entries = fs.list_dir(&map.to_disk(&path)).await?;
    Ok(entries.into_iter().map(|e| map.entry_to_ui(e)).collect())
}

#[tauri::command]
pub async fn files_read(
    state: State<'_, AppState>,
    target: FilesTarget,
    path: String,
) -> AppResult<FileContent> {
    let (fs, map) = state.files.backend(&state, &target).await?;
    fs.read_text(&map.to_disk(&path)).await
}

#[tauri::command]
pub async fn files_write(
    state: State<'_, AppState>,
    target: FilesTarget,
    path: String,
    text: String,
    line_ending: String,
    expected_mtime_ms: Option<i64>,
) -> AppResult<FileStat> {
    let (fs, map) = state.files.backend(&state, &target).await?;
    let stat = fs
        .write_text(&map.to_disk(&path), &text, &line_ending, expected_mtime_ms)
        .await?;
    Ok(map.stat_to_ui(stat))
}

#[tauri::command]
pub async fn files_create(
    state: State<'_, AppState>,
    target: FilesTarget,
    path: String,
    is_dir: bool,
) -> AppResult<()> {
    let (fs, map) = state.files.backend(&state, &target).await?;
    let disk = map.to_disk(&path);
    if is_dir {
        fs.create_dir(&disk).await
    } else {
        fs.create_file(&disk).await
    }
}

#[tauri::command]
pub async fn files_rename(
    state: State<'_, AppState>,
    target: FilesTarget,
    from: String,
    to: String,
) -> AppResult<()> {
    let (fs, map) = state.files.backend(&state, &target).await?;
    fs.rename(&map.to_disk(&from), &map.to_disk(&to)).await
}

#[tauri::command]
pub async fn files_delete(
    state: State<'_, AppState>,
    target: FilesTarget,
    path: String,
    is_dir: bool,
) -> AppResult<DeleteOutcome> {
    let (fs, map) = state.files.backend(&state, &target).await?;
    fs.delete(&map.to_disk(&path), is_dir).await
}

#[tauri::command]
pub async fn files_stat(
    state: State<'_, AppState>,
    target: FilesTarget,
    paths: Vec<String>,
) -> AppResult<Vec<FileStat>> {
    let (fs, map) = state.files.backend(&state, &target).await?;
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        out.push(map.stat_to_ui(fs.stat(&map.to_disk(&path)).await?));
    }
    Ok(out)
}

/// Replace the watched folders/files of a local tab (no-op for WSL/SSH, which poll).
#[tauri::command]
pub fn files_watch(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    target: FilesTarget,
    dirs: Vec<String>,
    files: Vec<String>,
) -> AppResult<()> {
    state
        .files
        .watch(&state, app, &target.session_id, &dirs, &files)
}

/// Opens Windows Explorer with the item selected (local tabs only).
#[tauri::command]
pub fn files_reveal(
    state: State<'_, AppState>,
    target: FilesTarget,
    path: String,
) -> AppResult<()> {
    if !state.files.is_local(&state, &target.session_id) {
        return Err(files_err(
            ERR_UNSUPPORTED,
            "Reveal in Explorer works for local tabs only",
        ));
    }
    let mut cmd = std::process::Command::new("explorer.exe");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // explorer needs the quotes inside the /select, argument, so pass it raw
        cmd.raw_arg(format!("/select,\"{path}\""));
    }
    #[cfg(not(windows))]
    {
        // No portable "select this file": open the folder that holds it
        let folder = std::path::Path::new(&path)
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| std::path::PathBuf::from(&path));
        cmd = std::process::Command::new("xdg-open");
        cmd.arg(folder);
    }
    cmd.spawn()?;
    Ok(())
}
