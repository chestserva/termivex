pub mod clipboard_manager;
pub mod crypto;
pub mod db;
pub mod error;
pub mod files;
pub mod forward_manager;
pub mod key_export;
pub mod pty_manager;
pub mod sftp_manager;
pub mod ssh_manager;
pub mod utf8_stream;
pub mod vault_transfer;

use db::{
    HostConfig, HostGroup, HostInput, PortForwardInput, PortForwardRule, ProjectInput,
    ProjectRecord, SnippetRecord, SshKeyRecord, VaultDb,
};
use error::AppResult;
use forward_manager::{ForwardManager, PortForwardStatus};
use pty_manager::PtyManager;
use sftp_manager::{
    list_local_dir as list_local_fs, DirListResponse, SftpConnectResponse, SftpManager,
};
use ssh_manager::SshManager;
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};

pub struct AppState {
    pub db: Arc<VaultDb>,
    pub pty: PtyManager,
    pub ssh: SshManager,
    pub sftp: SftpManager,
    pub forward: ForwardManager,
    pub files: files::manager::FilesManager,
}

// --- WHOLE-VAULT BACKUP ---
/// Argon2 is deliberately slow: run off the main thread so the window stays responsive.
#[tauri::command]
async fn export_vault(
    state: State<'_, AppState>,
    path: String,
    passphrase: String,
) -> AppResult<db::TransferSummary> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        vault_transfer::export_vault_file(&db, std::path::Path::new(&path), &passphrase)
    })
    .await
    .map_err(|e| error::AppError::Crypto(format!("Export stopped unexpectedly: {e}")))?
}

#[tauri::command]
async fn import_vault(
    state: State<'_, AppState>,
    path: String,
    passphrase: String,
) -> AppResult<db::TransferSummary> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        vault_transfer::import_vault_file(&db, std::path::Path::new(&path), &passphrase)
    })
    .await
    .map_err(|e| error::AppError::Crypto(format!("Import stopped unexpectedly: {e}")))?
}

// --- GROUPS ---
#[tauri::command]
fn list_groups(state: State<'_, AppState>) -> AppResult<Vec<HostGroup>> {
    state.db.list_groups()
}

#[tauri::command]
fn save_group(
    state: State<'_, AppState>,
    id: Option<String>,
    name: String,
    icon: String,
    color: String,
) -> AppResult<HostGroup> {
    state.db.save_group(id, name, icon, color)
}

#[tauri::command]
fn delete_group(state: State<'_, AppState>, id: String) -> AppResult<()> {
    state.db.delete_group(&id)
}

// --- HOSTS ---
#[tauri::command]
fn list_hosts(state: State<'_, AppState>) -> AppResult<Vec<HostConfig>> {
    state.db.list_hosts()
}

#[tauri::command]
fn save_host(state: State<'_, AppState>, input: HostInput) -> AppResult<HostConfig> {
    state.db.save_host(input)
}

#[tauri::command]
fn delete_host(state: State<'_, AppState>, id: String) -> AppResult<()> {
    state.db.delete_host(&id)
}

// --- SSH KEYS (KEYCHAIN) ---
#[tauri::command]
fn list_ssh_keys(state: State<'_, AppState>) -> AppResult<Vec<SshKeyRecord>> {
    state.db.list_ssh_keys()
}

#[tauri::command]
fn generate_ssh_key(
    state: State<'_, AppState>,
    label: String,
    algorithm: String,
    comment: String,
) -> AppResult<SshKeyRecord> {
    state.db.create_generated_ssh_key(label, algorithm, comment)
}

#[tauri::command]
fn import_ssh_key(
    state: State<'_, AppState>,
    label: String,
    private_key_pem: String,
    passphrase: Option<String>,
) -> AppResult<SshKeyRecord> {
    state.db.import_ssh_key(label, private_key_pem, passphrase)
}

#[tauri::command]
fn delete_ssh_key(state: State<'_, AppState>, id: String) -> AppResult<()> {
    state.db.delete_ssh_key(&id)
}

/// Write one key as OpenSSH files at `path` (+ `.pub`); returns the `.pub` path.
/// Overwrites: the Save As dialog already asked the user.
#[tauri::command]
fn export_ssh_key(
    state: State<'_, AppState>,
    id: String,
    path: String,
    passphrase: Option<String>,
) -> AppResult<String> {
    let public = key_export::export_key_to(
        &state.db,
        &id,
        std::path::Path::new(&path),
        passphrase.as_deref(),
    )?;
    Ok(public.to_string_lossy().to_string())
}

#[derive(serde::Serialize)]
struct KeyBackupResult {
    folder: String,
    count: usize,
}

/// Write every key into a new `terminux-keys-<timestamp>` folder inside `dir`.
#[tauri::command]
fn backup_ssh_keys(
    state: State<'_, AppState>,
    dir: String,
    passphrase: Option<String>,
) -> AppResult<KeyBackupResult> {
    let (folder, count) = key_export::backup_all_keys(
        &state.db,
        std::path::Path::new(&dir),
        passphrase.as_deref(),
    )?;
    Ok(KeyBackupResult {
        folder: folder.to_string_lossy().to_string(),
        count,
    })
}

// --- TERMINAL SESSIONS (LOCAL CONPTY, SSH CONFIG / CLOUDFLARE TUNNEL, & REMOTE SSH) ---
#[tauri::command]
fn list_ssh_config_hosts() -> AppResult<Vec<pty_manager::SshConfigHost>> {
    pty_manager::parse_user_ssh_config()
}

#[tauri::command]
async fn spawn_ssh_config_host(
    app: AppHandle,
    state: State<'_, AppState>,
    host_alias: String,
    cols: u16,
    rows: u16,
) -> AppResult<String> {
    match state
        .ssh
        .connect_ssh_config_session(app.clone(), &state.db, &host_alias, cols, rows)
        .await
    {
        Ok(session_id) => Ok(session_id),
        Err(native_err) => state
            .pty
            .spawn_ssh_config_host(app, host_alias, cols, rows)
            .map_err(|_| native_err),
    }
}

#[tauri::command]
fn spawn_local_shell(
    app: AppHandle,
    state: State<'_, AppState>,
    shell_type: Option<String>,
    cols: u16,
    rows: u16,
) -> AppResult<String> {
    state
        .pty
        .spawn_local_shell(app, shell_type, None, cols, rows)
}

// --- PROJECTS (one-click local terminal in a saved folder) ---
#[tauri::command]
fn list_projects(state: State<'_, AppState>) -> AppResult<Vec<ProjectRecord>> {
    state.db.list_projects()
}

#[tauri::command]
fn save_project(state: State<'_, AppState>, input: ProjectInput) -> AppResult<ProjectRecord> {
    state.db.save_project(input)
}

#[tauri::command]
fn delete_project(state: State<'_, AppState>, id: String) -> AppResult<()> {
    state.db.delete_project(&id)
}

#[tauri::command]
fn open_project(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    cols: u16,
    rows: u16,
) -> AppResult<String> {
    let project = state.db.get_project(&id)?;
    let session_id =
        state
            .pty
            .spawn_local_shell(app, Some(project.shell), Some(project.path), cols, rows)?;
    let _ = state.db.touch_project_opened(&id);
    Ok(session_id)
}

#[tauri::command]
async fn connect_ssh_session(
    app: AppHandle,
    state: State<'_, AppState>,
    host_id: String,
    cols: u16,
    rows: u16,
) -> AppResult<String> {
    state
        .ssh
        .connect_ssh_session(app, &state.db, &host_id, cols, rows)
        .await
}

#[tauri::command]
async fn write_terminal_session(
    state: State<'_, AppState>,
    session_id: String,
    data: String,
) -> AppResult<()> {
    if session_id.starts_with("pty-") {
        state.pty.write(&session_id, &data)
    } else {
        state.ssh.write_session(&session_id, &data).await
    }
}

#[tauri::command]
async fn resize_terminal_session(
    state: State<'_, AppState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> AppResult<()> {
    if session_id.starts_with("pty-") {
        state.pty.resize(&session_id, cols, rows)
    } else {
        state.ssh.resize_session(&session_id, cols, rows).await
    }
}

#[tauri::command]
async fn close_terminal_session(state: State<'_, AppState>, session_id: String) -> AppResult<()> {
    state.files.forget(&session_id);
    if session_id.starts_with("pty-") {
        state.pty.close(&session_id)
    } else {
        state.ssh.close_session(&session_id).await
    }
}

// --- SFTP DUAL-PANE OPERATIONS ---
#[tauri::command]
fn list_local_dir(path: Option<String>) -> AppResult<DirListResponse> {
    list_local_fs(path)
}

#[tauri::command]
fn local_delete_entry(local_path: String, is_dir: bool) -> AppResult<()> {
    sftp_manager::delete_local_entry(&local_path, is_dir)
}

#[tauri::command]
fn local_create_dir(local_path: String) -> AppResult<()> {
    sftp_manager::create_local_dir(&local_path)
}

#[tauri::command]
fn local_rename_entry(old_path: String, new_path: String) -> AppResult<()> {
    sftp_manager::rename_local_entry(&old_path, &new_path)
}

#[tauri::command]
async fn connect_sftp(
    state: State<'_, AppState>,
    host_id: String,
) -> AppResult<SftpConnectResponse> {
    state.sftp.connect_sftp(&state.db, &host_id).await
}

#[tauri::command]
async fn list_remote_dir(
    state: State<'_, AppState>,
    sftp_id: String,
    path: String,
) -> AppResult<DirListResponse> {
    state.sftp.list_remote_dir(&sftp_id, &path).await
}

#[tauri::command]
async fn sftp_upload_file(
    state: State<'_, AppState>,
    sftp_id: String,
    local_path: String,
    remote_path: String,
) -> AppResult<()> {
    state
        .sftp
        .upload_file(&sftp_id, &local_path, &remote_path)
        .await
        .map(|_| ())
}

#[tauri::command]
async fn sftp_download_file(
    state: State<'_, AppState>,
    sftp_id: String,
    remote_path: String,
    local_path: String,
) -> AppResult<()> {
    state
        .sftp
        .download_file(&sftp_id, &remote_path, &local_path)
        .await
        .map(|_| ())
}

#[tauri::command]
async fn sftp_create_dir(
    state: State<'_, AppState>,
    sftp_id: String,
    remote_path: String,
) -> AppResult<()> {
    state.sftp.create_remote_dir(&sftp_id, &remote_path).await
}

#[tauri::command]
async fn sftp_delete_entry(
    state: State<'_, AppState>,
    sftp_id: String,
    remote_path: String,
    is_dir: bool,
) -> AppResult<()> {
    state
        .sftp
        .delete_remote_entry(&sftp_id, &remote_path, is_dir)
        .await
}

#[tauri::command]
async fn sftp_rename_entry(
    state: State<'_, AppState>,
    sftp_id: String,
    old_path: String,
    new_path: String,
) -> AppResult<()> {
    state
        .sftp
        .rename_remote_entry(&sftp_id, &old_path, &new_path)
        .await
}

#[tauri::command]
async fn close_sftp(state: State<'_, AppState>, sftp_id: String) -> AppResult<()> {
    state.sftp.close_sftp(&sftp_id).await
}

// --- PORT FORWARDING ---
#[tauri::command]
fn list_port_forwards(state: State<'_, AppState>) -> AppResult<Vec<PortForwardRule>> {
    state.db.list_port_forwards()
}

#[tauri::command]
fn save_port_forward(
    state: State<'_, AppState>,
    input: PortForwardInput,
) -> AppResult<PortForwardRule> {
    state.db.save_port_forward(input)
}

#[tauri::command]
fn delete_port_forward(state: State<'_, AppState>, id: String) -> AppResult<()> {
    let _ = state.forward.stop_forward(&id);
    state.db.delete_port_forward(&id)
}

#[tauri::command]
fn list_port_forward_statuses(state: State<'_, AppState>) -> AppResult<Vec<PortForwardStatus>> {
    Ok(state.forward.list_statuses())
}

#[tauri::command]
async fn start_port_forward(
    state: State<'_, AppState>,
    rule_id: String,
) -> AppResult<PortForwardStatus> {
    state.forward.start_forward(&state.db, &rule_id).await
}

#[tauri::command]
fn stop_port_forward(state: State<'_, AppState>, rule_id: String) -> AppResult<()> {
    state.forward.stop_forward(&rule_id)
}

// --- SNIPPETS ---
#[tauri::command]
fn list_snippets(state: State<'_, AppState>) -> AppResult<Vec<SnippetRecord>> {
    state.db.list_snippets()
}

#[tauri::command]
fn save_snippet(
    state: State<'_, AppState>,
    id: Option<String>,
    label: String,
    command: String,
    category: String,
) -> AppResult<SnippetRecord> {
    state.db.save_snippet(id, label, command, category)
}

#[tauri::command]
fn delete_snippet(state: State<'_, AppState>, id: String) -> AppResult<()> {
    state.db.delete_snippet(&id)
}

// --- CLIPBOARD & DRAG-DROP SCREENSHOT SUPPORT (GREENSHOT / CLAUDE TUI) ---
/// `async` keeps this off the main thread: on Linux the clipboard owner is often our own
/// GTK main loop, and blocking it while reading the clipboard deadlocks the app.
#[tauri::command(async)]
fn read_clipboard_for_terminal() -> AppResult<clipboard_manager::ClipboardTerminalPayload> {
    clipboard_manager::read_clipboard_with_timeout(clipboard_manager::CLIPBOARD_READ_TIMEOUT)
}

#[tauri::command]
fn save_dropped_file_bytes(file_name: String, bytes: Vec<u8>) -> AppResult<String> {
    clipboard_manager::save_dropped_file_bytes(file_name, bytes)
}

#[tauri::command]
fn window_minimize(app: AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.minimize();
    }
}

#[tauri::command]
fn window_toggle_maximize(app: AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        if win.is_maximized().unwrap_or(false) {
            let _ = win.unmaximize();
        } else {
            let _ = win.maximize();
        }
    }
}

#[tauri::command]
fn window_close(app: AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.close();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // WebKitGTK's DMA-BUF renderer shows a blank window on many NVIDIA + Wayland setups
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let app_data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("terminux"));
            let db_path = app_data_dir.join("terminux_vault.sqlite3");

            let db = Arc::new(
                VaultDb::open(db_path).expect("Failed to initialize Terminux SQLite Vault"),
            );

            app.manage(AppState {
                db,
                pty: PtyManager::new(),
                ssh: SshManager::new(),
                sftp: SftpManager::new(),
                forward: ForwardManager::new(),
                files: files::manager::FilesManager::new(),
            });

            if let Some(main_win) = app.get_webview_window("main") {
                let _ = main_win.set_decorations(false);
                // Tiling compositors (Hyprland) size windows below minWidth anyway; GTK then
                // keeps drawing at the minimum and clips the right edge (window controls).
                #[cfg(target_os = "linux")]
                let _ = main_win.set_min_size(None::<tauri::Size>);
                if let Some(icon) = app.default_window_icon().cloned() {
                    let _ = main_win.set_icon(icon);
                }
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_groups,
            save_group,
            delete_group,
            list_hosts,
            save_host,
            delete_host,
            list_ssh_keys,
            generate_ssh_key,
            import_ssh_key,
            delete_ssh_key,
            export_vault,
            import_vault,
            export_ssh_key,
            backup_ssh_keys,
            list_ssh_config_hosts,
            spawn_ssh_config_host,
            spawn_local_shell,
            list_projects,
            save_project,
            delete_project,
            open_project,
            files::commands::files_context,
            files::commands::files_list,
            files::commands::files_read,
            files::commands::files_write,
            files::commands::files_create,
            files::commands::files_rename,
            files::commands::files_delete,
            files::commands::files_stat,
            files::commands::files_reveal,
            files::commands::files_watch,
            connect_ssh_session,
            write_terminal_session,
            resize_terminal_session,
            close_terminal_session,
            list_local_dir,
            local_delete_entry,
            local_create_dir,
            local_rename_entry,
            connect_sftp,
            list_remote_dir,
            sftp_upload_file,
            sftp_download_file,
            sftp_create_dir,
            sftp_delete_entry,
            sftp_rename_entry,
            close_sftp,
            list_port_forwards,
            save_port_forward,
            delete_port_forward,
            list_port_forward_statuses,
            start_port_forward,
            stop_port_forward,
            list_snippets,
            save_snippet,
            delete_snippet,
            read_clipboard_for_terminal,
            save_dropped_file_bytes,
            window_minimize,
            window_toggle_maximize,
            window_close,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Terminux application");
}
