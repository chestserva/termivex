use crate::db::{HostConfig, VaultDb};
use crate::error::{AppError, AppResult};
use crate::pty_manager::{TerminalExitPayload, TerminalOutputPayload};
use crate::utf8_stream::Utf8Stream;
use russh::client::{self, Config, Handle};
use russh::keys::{decode_secret_key, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::{ChannelMsg, ChannelWriteHalf, Disconnect};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use uuid::Uuid;

pub struct ClientHandler;

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

struct ActiveSshSession {
    write_half: Arc<tokio::sync::Mutex<ChannelWriteHalf<client::Msg>>>,
    handle: Arc<tokio::sync::Mutex<Handle<ClientHandler>>>,
    /// Vault host id, or "sshcfg:<alias>" — lets the Files panel reconnect after a drop
    host_id: Option<String>,
}

/// Shared handle of a live SSH terminal session (Files panel opens SFTP/exec on it).
pub type SessionHandle = Arc<tokio::sync::Mutex<Handle<ClientHandler>>>;

pub struct SshManager {
    sessions: Arc<Mutex<HashMap<String, ActiveSshSession>>>,
}

impl SshManager {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn connect_ssh_session(
        &self,
        app: AppHandle,
        db: &VaultDb,
        host_id: &str,
        cols: u16,
        rows: u16,
    ) -> AppResult<String> {
        if let Some(alias) = host_id.strip_prefix("sshcfg:") {
            return self
                .connect_ssh_config_session(app, db, alias, cols, rows)
                .await;
        }

        let host = db.get_host(host_id)?;
        let handle = connect_and_authenticate(db, host_id).await?;

        self.open_pty_shell_from_handle(
            app,
            handle,
            cols,
            rows,
            host.startup_command.as_deref(),
            None,
            Some(host_id.to_string()),
        )
        .await
    }

    /// The connection behind a terminal session, plus the host it came from.
    pub fn session_handle(&self, session_id: &str) -> Option<(SessionHandle, Option<String>)> {
        let guard = self.sessions.lock().ok()?;
        guard
            .get(session_id)
            .map(|s| (s.handle.clone(), s.host_id.clone()))
    }

    pub async fn connect_ssh_config_session(
        &self,
        app: AppHandle,
        db: &VaultDb,
        host_alias: &str,
        cols: u16,
        rows: u16,
    ) -> AppResult<String> {
        let handle = connect_and_authenticate_ssh_config(db, host_alias).await?;
        let banner = format!(
            "\x1b[38;5;42m● [~/.ssh/config] Connected to '{host_alias}' via Terminux Native SSH\x1b[0m\r\n"
        );
        self.open_pty_shell_from_handle(
            app,
            handle,
            cols,
            rows,
            None,
            Some(banner),
            Some(format!("sshcfg:{host_alias}")),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn open_pty_shell_from_handle(
        &self,
        app: AppHandle,
        handle: Handle<ClientHandler>,
        cols: u16,
        rows: u16,
        startup_command: Option<&str>,
        welcome_banner: Option<String>,
        host_id: Option<String>,
    ) -> AppResult<String> {
        let channel = handle
            .channel_open_session()
            .await
            .map_err(|e| AppError::Ssh(format!("Failed to open SSH session channel: {e}")))?;

        channel
            .request_pty(
                true,
                "xterm-256color",
                cols.max(20) as u32,
                rows.max(10) as u32,
                0,
                0,
                &[],
            )
            .await
            .map_err(|e| AppError::Ssh(format!("Failed to request PTY: {e}")))?;

        channel
            .request_shell(true)
            .await
            .map_err(|e| AppError::Ssh(format!("Failed to request remote shell: {e}")))?;

        if let Some(cmd) = startup_command {
            if !cmd.trim().is_empty() {
                let mut cmd_line = cmd.trim().to_string();
                cmd_line.push('\n');
                let _ = channel.data(cmd_line.as_bytes()).await;
            }
        }

        let (mut read_half, write_half) = channel.split();
        let session_id = format!("ssh-{}", Uuid::new_v4());

        let write_half_arc = Arc::new(tokio::sync::Mutex::new(write_half));
        let handle_arc = Arc::new(tokio::sync::Mutex::new(handle));

        if let Ok(mut guard) = self.sessions.lock() {
            guard.insert(
                session_id.clone(),
                ActiveSshSession {
                    write_half: write_half_arc,
                    handle: handle_arc,
                    host_id,
                },
            );
        }

        let sessions_ref = self.sessions.clone();
        let session_id_clone = session_id.clone();

        tokio::spawn(async move {
            if let Some(banner_text) = welcome_banner {
                let _ = app.emit(
                    "terminal-output",
                    TerminalOutputPayload {
                        session_id: session_id_clone.clone(),
                        data: banner_text,
                    },
                );
            }

            let mut exit_code: Option<u32> = None;
            let mut stdout_decoder = Utf8Stream::new();
            let mut stderr_decoder = Utf8Stream::new();

            while let Some(msg) = read_half.wait().await {
                match msg {
                    ChannelMsg::Data { ref data } => {
                        let text = stdout_decoder.decode(data);
                        let _ = app.emit(
                            "terminal-output",
                            TerminalOutputPayload {
                                session_id: session_id_clone.clone(),
                                data: text,
                            },
                        );
                    }
                    ChannelMsg::ExtendedData { ref data, .. } => {
                        let text = stderr_decoder.decode(data);
                        let _ = app.emit(
                            "terminal-output",
                            TerminalOutputPayload {
                                session_id: session_id_clone.clone(),
                                data: text,
                            },
                        );
                    }
                    ChannelMsg::ExitStatus { exit_status } => {
                        exit_code = Some(exit_status);
                    }
                    ChannelMsg::Eof | ChannelMsg::Close => {
                        break;
                    }
                    _ => {}
                }
            }

            if let Ok(mut guard) = sessions_ref.lock() {
                guard.remove(&session_id_clone);
            }
            let _ = app.emit(
                "terminal-exit",
                TerminalExitPayload {
                    session_id: session_id_clone,
                    reason: match exit_code {
                        Some(code) => format!("SSH session exited (status {code})"),
                        None => "SSH connection closed".to_string(),
                    },
                },
            );
        });

        Ok(session_id)
    }

    pub async fn write_session(&self, session_id: &str, data: &str) -> AppResult<()> {
        let write_half = {
            let sessions = self
                .sessions
                .lock()
                .map_err(|_| AppError::Ssh("SSH session lock poisoned".into()))?;
            sessions
                .get(session_id)
                .map(|s| s.write_half.clone())
                .ok_or_else(|| AppError::NotFound(format!("SSH session not found: {session_id}")))?
        };

        let guard = write_half.lock().await;
        guard
            .data(data.as_bytes())
            .await
            .map_err(|e| AppError::Ssh(format!("Failed to write to SSH channel: {e}")))?;
        Ok(())
    }

    pub async fn resize_session(&self, session_id: &str, cols: u16, rows: u16) -> AppResult<()> {
        let write_half = {
            let sessions = self
                .sessions
                .lock()
                .map_err(|_| AppError::Ssh("SSH session lock poisoned".into()))?;
            sessions
                .get(session_id)
                .map(|s| s.write_half.clone())
                .ok_or_else(|| AppError::NotFound(format!("SSH session not found: {session_id}")))?
        };

        let guard = write_half.lock().await;
        guard
            .window_change(cols.max(2) as u32, rows.max(2) as u32, 0, 0)
            .await
            .map_err(|e| AppError::Ssh(format!("Failed to resize SSH PTY: {e}")))?;
        Ok(())
    }

    pub async fn close_session(&self, session_id: &str) -> AppResult<()> {
        let removed = self
            .sessions
            .lock()
            .ok()
            .and_then(|mut g| g.remove(session_id));
        if let Some(session) = removed {
            {
                let write_guard = session.write_half.lock().await;
                let _ = write_guard.eof().await;
                let _ = write_guard.close().await;
            }
            let handle_guard = session.handle.lock().await;
            let _ = handle_guard
                .disconnect(Disconnect::ByApplication, "Closed by user", "en")
                .await;
        }
        Ok(())
    }
}

pub async fn connect_and_authenticate(
    db: &VaultDb,
    host_id: &str,
) -> AppResult<Handle<ClientHandler>> {
    if let Some(alias) = host_id.strip_prefix("sshcfg:") {
        return connect_and_authenticate_ssh_config(db, alias).await;
    }

    let mut chain: Vec<HostConfig> = Vec::new();
    let mut current_id = Some(host_id.to_string());

    while let Some(id) = current_id {
        if chain.len() >= 5 {
            return Err(AppError::Ssh(
                "ProxyJump chain depth exceeded maximum of 5 hops (possible cycle)".into(),
            ));
        }
        if chain.iter().any(|h| h.id == id) {
            return Err(AppError::Ssh(format!(
                "Circular ProxyJump reference detected on host ID {id}"
            )));
        }
        let host = db.get_host(&id)?;
        current_id = host.jump_host_id.clone().filter(|s| !s.is_empty());
        chain.push(host);
    }

    chain.reverse();

    let ssh_config = Arc::new(Config {
        inactivity_timeout: Some(Duration::from_secs(3600)),
        keepalive_interval: Some(Duration::from_secs(30)),
        keepalive_max: 3,
        ..Default::default()
    });

    let first_hop = &chain[0];
    let mut current_handle = client::connect(
        ssh_config.clone(),
        (first_hop.address.as_str(), first_hop.port),
        ClientHandler,
    )
    .await
    .map_err(|e| {
        AppError::Ssh(format!(
            "Failed to connect to {}:{}: {e}",
            first_hop.address, first_hop.port
        ))
    })?;

    authenticate_single_hop(&mut current_handle, db, first_hop).await?;

    for next_hop in chain.iter().skip(1) {
        let jump_channel = current_handle
            .channel_open_direct_tcpip(&next_hop.address, next_hop.port as u32, "127.0.0.1", 22)
            .await
            .map_err(|e| {
                AppError::Ssh(format!(
                    "Failed to open ProxyJump tunnel to {}:{}: {e}",
                    next_hop.address, next_hop.port
                ))
            })?;

        let stream = jump_channel.into_stream();
        let mut next_handle = client::connect_stream(ssh_config.clone(), stream, ClientHandler)
            .await
            .map_err(|e| {
                AppError::Ssh(format!(
                    "Failed SSH handshake over ProxyJump to {}:{}: {e}",
                    next_hop.address, next_hop.port
                ))
            })?;

        authenticate_single_hop(&mut next_handle, db, next_hop).await?;
        current_handle = next_handle;
    }

    let _ = db.touch_host_connected(host_id);
    Ok(current_handle)
}

struct ProxyProcessStream {
    _child: tokio::process::Child,
    stdout: tokio::process::ChildStdout,
    stdin: tokio::process::ChildStdin,
}

impl tokio::io::AsyncRead for ProxyProcessStream {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.stdout).poll_read(cx, buf)
    }
}

impl tokio::io::AsyncWrite for ProxyProcessStream {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::pin::Pin::new(&mut self.stdin).poll_write(cx, buf)
    }

    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.stdin).poll_flush(cx)
    }

    fn poll_shutdown(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.stdin).poll_shutdown(cx)
    }
}

fn expand_ssh_config_path(raw: &str, home: &str) -> std::path::PathBuf {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix(r"~\"))
    {
        if !home.is_empty() {
            return std::path::PathBuf::from(home).join(rest);
        }
    }
    let path = std::path::PathBuf::from(trimmed);
    if path.is_relative() && !home.is_empty() {
        let in_ssh = std::path::PathBuf::from(home).join(".ssh").join(&path);
        if in_ssh.exists() {
            return in_ssh;
        }
        return std::path::PathBuf::from(home).join(path);
    }
    path
}

fn spawn_proxy_command_stream(
    raw_proxy_cmd: &str,
    hostname: &str,
    port: u16,
    username: &str,
    home: &str,
) -> AppResult<ProxyProcessStream> {
    let expanded = raw_proxy_cmd
        .replace("%h", hostname)
        .replace("%p", &port.to_string())
        .replace("%r", username);

    let tokens: Vec<&str> = expanded.split_whitespace().collect();
    if tokens.is_empty() {
        return Err(AppError::Ssh("Empty ProxyCommand in ~/.ssh/config".into()));
    }

    let raw_prog = tokens[0].trim_matches('"');
    let args: Vec<&str> = tokens[1..].iter().map(|s| s.trim_matches('"')).collect();

    let resolved_prog = if raw_prog.eq_ignore_ascii_case("cloudflared")
        || raw_prog.eq_ignore_ascii_case("cloudflared.exe")
    {
        let candidates = [
            std::path::PathBuf::from(home)
                .join(".ssh")
                .join("cloudflared.exe"),
            std::path::PathBuf::from(r"C:\Program Files (x86)\cloudflared\cloudflared.exe"),
            std::path::PathBuf::from(r"C:\Program Files\cloudflared\cloudflared.exe"),
        ];
        candidates
            .into_iter()
            .find(|p| p.exists())
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| raw_prog.to_string())
    } else {
        expand_ssh_config_path(raw_prog, home)
            .to_string_lossy()
            .to_string()
    };

    let mut cmd = tokio::process::Command::new(&resolved_prog);
    cmd.args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);

    #[cfg(windows)]
    {
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }

    let mut child = cmd.spawn().map_err(|e| {
        AppError::Ssh(format!(
            "Failed to spawn ProxyCommand '{resolved_prog}': {e}"
        ))
    })?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AppError::Ssh("Failed to capture ProxyCommand stdout".into()))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| AppError::Ssh("Failed to capture ProxyCommand stdin".into()))?;

    Ok(ProxyProcessStream {
        _child: child,
        stdout,
        stdin,
    })
}

pub async fn connect_and_authenticate_ssh_config(
    db: &VaultDb,
    host_alias: &str,
) -> AppResult<Handle<ClientHandler>> {
    let entries = crate::pty_manager::parse_user_ssh_config()?;
    let entry = entries
        .into_iter()
        .find(|e| {
            e.alias.eq_ignore_ascii_case(host_alias) || e.hostname.eq_ignore_ascii_case(host_alias)
        })
        .ok_or_else(|| {
            AppError::NotFound(format!(
                "Host alias '{host_alias}' not found in ~/.ssh/config"
            ))
        })?;

    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    let username = entry.user.clone().unwrap_or_else(|| "root".to_string());

    let ssh_config = Arc::new(Config {
        inactivity_timeout: Some(Duration::from_secs(3600)),
        keepalive_interval: Some(Duration::from_secs(30)),
        keepalive_max: 3,
        ..Default::default()
    });

    let mut handle = if let Some(ref proxy_cmd) = entry.proxy_command {
        let proxy_stream =
            spawn_proxy_command_stream(proxy_cmd, &entry.hostname, entry.port, &username, &home)?;
        client::connect_stream(ssh_config, proxy_stream, ClientHandler)
            .await
            .map_err(|e| {
                AppError::Ssh(format!(
                    "Failed SSH handshake via ProxyCommand for '{}' ({}:{}): {e}",
                    entry.alias, entry.hostname, entry.port
                ))
            })?
    } else {
        client::connect(
            ssh_config,
            (entry.hostname.as_str(), entry.port),
            ClientHandler,
        )
        .await
        .map_err(|e| {
            AppError::Ssh(format!(
                "Failed to connect to '{}' ({}:{}): {e}",
                entry.alias, entry.hostname, entry.port
            ))
        })?
    };

    let mut candidate_key_paths: Vec<std::path::PathBuf> = Vec::new();
    if let Some(ref id_file) = entry.identity_file {
        candidate_key_paths.push(expand_ssh_config_path(id_file, &home));
    }
    if !home.is_empty() {
        for default_name in ["id_ed25519", "id_rsa", "id_ecdsa"] {
            let p = std::path::PathBuf::from(&home)
                .join(".ssh")
                .join(default_name);
            if p.exists() && !candidate_key_paths.contains(&p) {
                candidate_key_paths.push(p);
            }
        }
    }

    let best_hash = handle
        .best_supported_rsa_hash()
        .await
        .ok()
        .flatten()
        .flatten();

    let mut last_err: Option<String> = None;

    for key_path in &candidate_key_paths {
        if !key_path.exists() {
            last_err = Some(format!("IdentityFile not found: {}", key_path.display()));
            continue;
        }
        let pem = match std::fs::read_to_string(key_path) {
            Ok(s) => s,
            Err(e) => {
                last_err = Some(format!("Failed to read key {}: {e}", key_path.display()));
                continue;
            }
        };
        let key_pair = match decode_secret_key(pem.trim(), None) {
            Ok(kp) => kp,
            Err(e) => {
                last_err = Some(format!("Failed to decode key {}: {e}", key_path.display()));
                continue;
            }
        };

        let key_with_alg = PrivateKeyWithHashAlg::new(Arc::new(key_pair), best_hash);
        match handle.authenticate_publickey(&username, key_with_alg).await {
            Ok(res) if res.success() => return Ok(handle),
            Ok(_) => {
                last_err = Some(format!(
                    "Key {} was rejected for {}@{}",
                    key_path.display(),
                    username,
                    entry.hostname
                ));
            }
            Err(e) => {
                last_err = Some(format!("Auth error with key {}: {e}", key_path.display()));
            }
        }
    }

    // Also try keys stored inside Terminux Keychain Vault if disk keys didn't match
    if let Ok(vault_keys) = db.list_ssh_keys() {
        for vk in vault_keys {
            if let Ok(dec) = db.get_decrypted_ssh_key(&vk.id) {
                if let Ok(kp) =
                    decode_secret_key(dec.private_key_pem.trim(), dec.passphrase.as_deref())
                {
                    let key_with_alg = PrivateKeyWithHashAlg::new(Arc::new(kp), best_hash);
                    if let Ok(res) = handle.authenticate_publickey(&username, key_with_alg).await {
                        if res.success() {
                            return Ok(handle);
                        }
                    }
                }
            }
        }
    }

    Err(AppError::Ssh(last_err.unwrap_or_else(|| {
        format!(
            "Authentication failed for '{}' ({}@{}:{}): no valid IdentityFile or SSH key found",
            entry.alias, username, entry.hostname, entry.port
        )
    })))
}

async fn authenticate_single_hop<H: client::Handler>(
    handle: &mut Handle<H>,
    db: &VaultDb,
    hop: &HostConfig,
) -> AppResult<()> {
    match hop.auth_method.as_str() {
        "key" => {
            let key_id = hop.ssh_key_id.as_deref().ok_or_else(|| {
                AppError::InvalidInput(format!(
                    "Host '{}' is configured for SSH Key authentication but no key is selected",
                    hop.label
                ))
            })?;
            let dec_key = db.get_decrypted_ssh_key(key_id)?;
            let key_pair =
                decode_secret_key(&dec_key.private_key_pem, dec_key.passphrase.as_deref())
                    .map_err(|e| AppError::Ssh(format!("Failed to decode SSH private key: {e}")))?;

            let best_hash = handle
                .best_supported_rsa_hash()
                .await
                .map_err(|e| AppError::Ssh(format!("Failed to query RSA hash support: {e}")))?
                .flatten();

            let key_with_alg = PrivateKeyWithHashAlg::new(Arc::new(key_pair), best_hash);
            let auth_res = handle
                .authenticate_publickey(&hop.username, key_with_alg)
                .await
                .map_err(|e| {
                    AppError::Ssh(format!(
                        "SSH public key authentication error on '{}': {e}",
                        hop.label
                    ))
                })?;

            if !auth_res.success() {
                return Err(AppError::Ssh(format!(
                    "SSH key rejected by server '{}@{}'",
                    hop.username, hop.address
                )));
            }
        }
        _ => {
            let password = hop.password.clone().unwrap_or_default();
            let auth_res = handle
                .authenticate_password(&hop.username, &password)
                .await
                .map_err(|e| {
                    AppError::Ssh(format!(
                        "SSH password authentication error on '{}': {e}",
                        hop.label
                    ))
                })?;

            if !auth_res.success() {
                return Err(AppError::Ssh(format!(
                    "Invalid password for '{}@{}'",
                    hop.username, hop.address
                )));
            }
        }
    }

    Ok(())
}
