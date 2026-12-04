use crate::db::{HostConfig, HostKeyLookup, VaultDb};
use crate::error::{AppError, AppResult};
use crate::events::{
    AuthPrompter, CoreEvent, EventBus, HostKeyDecision, HostKeyVerifier, NoopAuthPrompter,
    SessionNoticePayload, TerminalExitPayload, TerminalOutputPayload,
};
use crate::reconnect::{DEFAULT_KEEPALIVE_SECS, KEEPALIVE_MAX_MISSED, MultiplexerKind};
use crate::ssh_agent::{
    FIDO2_AGENT_GUIDANCE, authenticate_with_agent, looks_like_fido2_key_file,
    spawn_agent_forward_bridge,
};
use crate::utf8_stream::Utf8Stream;
use russh::client::{self, AuthResult, Config, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::{
    PrivateKeyWithHashAlg, PublicKeyOrCertificate, decode_secret_key, ssh_key::HashAlg,
};
use russh::{ChannelMsg, ChannelOpenFailure, ChannelWriteHalf, Disconnect, MethodKind};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;

/// SSH client handler with Trust-On-First-Use (TOFU) host key verification backed by `VaultDb`.
pub struct ClientHandler {
    host: String,
    port: u16,
    db: Arc<VaultDb>,
    verifier: Arc<dyn HostKeyVerifier>,
    allow_agent_forwarding: bool,
}

impl ClientHandler {
    pub fn new(
        host: impl Into<String>,
        port: u16,
        db: Arc<VaultDb>,
        verifier: Arc<dyn HostKeyVerifier>,
    ) -> Self {
        Self {
            host: host.into(),
            port,
            db,
            verifier,
            allow_agent_forwarding: false,
        }
    }

    pub fn with_agent_forwarding(mut self, allow: bool) -> Self {
        self.allow_agent_forwarding = allow;
        self
    }
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let pk = server_public_key.public_key();
        let algorithm = pk.algorithm().to_string();
        let fingerprint = pk.fingerprint(HashAlg::Sha256).to_string();

        let lookup = match self
            .db
            .check_known_host(&self.host, self.port, &algorithm, &fingerprint)
        {
            Ok(l) => l,
            Err(_) => return Ok(false),
        };

        match lookup {
            HostKeyLookup::Matched => Ok(true),
            HostKeyLookup::Unknown => {
                match self
                    .verifier
                    .verify(&self.host, self.port, &algorithm, &fingerprint, None)
                    .await
                {
                    HostKeyDecision::TrustAndSave => {
                        let _ = self.db.save_known_host(
                            &self.host,
                            self.port,
                            &algorithm,
                            &fingerprint,
                        );
                        Ok(true)
                    }
                    HostKeyDecision::TrustOnce => Ok(true),
                    HostKeyDecision::Reject => Ok(false),
                }
            }
            HostKeyLookup::Mismatch {
                existing_fingerprint,
            } => {
                match self
                    .verifier
                    .verify(
                        &self.host,
                        self.port,
                        &algorithm,
                        &fingerprint,
                        Some(&existing_fingerprint),
                    )
                    .await
                {
                    HostKeyDecision::TrustAndSave => {
                        let _ = self.db.save_known_host(
                            &self.host,
                            self.port,
                            &algorithm,
                            &fingerprint,
                        );
                        Ok(true)
                    }
                    HostKeyDecision::TrustOnce => Ok(true),
                    HostKeyDecision::Reject => Ok(false),
                }
            }
        }
    }

    async fn server_channel_open_agent_forward(
        &mut self,
        channel: russh::Channel<client::Msg>,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        if self.allow_agent_forwarding {
            reply.accept().await;
            spawn_agent_forward_bridge(channel);
        } else {
            reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
        }
        Ok(())
    }
}

struct ActiveSshSession {
    write_half: Arc<tokio::sync::Mutex<ChannelWriteHalf<client::Msg>>>,
    handle: Arc<tokio::sync::Mutex<Handle<ClientHandler>>>,
    host_id: Option<String>,
    user_closed: Arc<AtomicBool>,
    disconnect_on_close: bool,
}

/// Result of running a non-interactive exec command over a separate channel of a live SSH session.
#[derive(Debug, Clone)]
pub struct ExecOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<u32>,
}

/// Shared handle of a live SSH terminal session (Files panel opens SFTP/exec on it).
pub type SessionHandle = Arc<tokio::sync::Mutex<Handle<ClientHandler>>>;

#[derive(Default)]
pub struct SshManager {
    sessions: Arc<Mutex<HashMap<String, ActiveSshSession>>>,
}

impl SshManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn connect_ssh_session(
        &self,
        events: EventBus,
        db: Arc<VaultDb>,
        verifier: Arc<dyn HostKeyVerifier>,
        host_id: &str,
        cols: u16,
        rows: u16,
    ) -> AppResult<String> {
        self.connect_ssh_session_with_prompter(
            events,
            db,
            verifier,
            Arc::new(NoopAuthPrompter),
            host_id,
            cols,
            rows,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn connect_ssh_session_with_prompter(
        &self,
        events: EventBus,
        db: Arc<VaultDb>,
        verifier: Arc<dyn HostKeyVerifier>,
        prompter: Arc<dyn AuthPrompter>,
        host_id: &str,
        cols: u16,
        rows: u16,
        welcome_banner_override: Option<String>,
    ) -> AppResult<String> {
        if let Some(alias) = host_id.strip_prefix("sshcfg:") {
            return self
                .connect_ssh_config_session_with_prompter(
                    events,
                    db,
                    verifier,
                    prompter,
                    alias,
                    cols,
                    rows,
                    welcome_banner_override,
                )
                .await;
        }

        let host = db.get_host(host_id)?;
        let handle =
            connect_and_authenticate_with_prompter(db.clone(), verifier, prompter, host_id).await?;
        let mux = host
            .multiplexer
            .as_deref()
            .and_then(MultiplexerKind::parse)
            .map(|kind| (kind, host.multiplexer_session.clone()));

        self.open_pty_shell_from_handle(
            events,
            handle,
            cols,
            rows,
            host.startup_command.as_deref(),
            welcome_banner_override,
            Some(host_id.to_string()),
            mux,
            Some(host.label.clone()),
            host.forward_agent,
        )
        .await
    }

    pub fn session_handle(&self, session_id: &str) -> Option<(SessionHandle, Option<String>)> {
        let guard = self.sessions.lock().ok()?;
        guard
            .get(session_id)
            .map(|s| (s.handle.clone(), s.host_id.clone()))
    }

    pub async fn connect_ssh_config_session(
        &self,
        events: EventBus,
        db: Arc<VaultDb>,
        verifier: Arc<dyn HostKeyVerifier>,
        host_alias: &str,
        cols: u16,
        rows: u16,
    ) -> AppResult<String> {
        self.connect_ssh_config_session_with_prompter(
            events,
            db,
            verifier,
            Arc::new(NoopAuthPrompter),
            host_alias,
            cols,
            rows,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn connect_ssh_config_session_with_prompter(
        &self,
        events: EventBus,
        db: Arc<VaultDb>,
        verifier: Arc<dyn HostKeyVerifier>,
        prompter: Arc<dyn AuthPrompter>,
        host_alias: &str,
        cols: u16,
        rows: u16,
        welcome_banner_override: Option<String>,
    ) -> AppResult<String> {
        let handle =
            connect_and_authenticate_ssh_config_with_prompter(db, verifier, prompter, host_alias)
                .await?;
        let banner = welcome_banner_override.unwrap_or_else(|| {
            format!(
                "\x1b[38;5;42m● [~/.ssh/config] Connected to '{host_alias}' via Termivex Native SSH\x1b[0m\r\n"
            )
        });
        self.open_pty_shell_from_handle(
            events,
            handle,
            cols,
            rows,
            None,
            Some(banner),
            Some(format!("sshcfg:{host_alias}")),
            None,
            Some(host_alias.to_string()),
            false,
        )
        .await
    }

    /// Probes all active SSH sessions after a system wake-from-sleep event.
    /// Any handle that fails or times out is disconnected immediately so its reader
    /// loop emits `unexpected_disconnect = true` and triggers fast auto-reconnect.
    pub async fn probe_active_sessions(&self) {
        let snapshot: Vec<SessionHandle> = {
            let Ok(guard) = self.sessions.lock() else {
                return;
            };
            guard.values().map(|s| s.handle.clone()).collect()
        };

        for handle_arc in snapshot {
            tokio::spawn(async move {
                let probe = tokio::time::timeout(Duration::from_secs(4), async {
                    let h = handle_arc.lock().await;
                    h.channel_open_session().await
                })
                .await;

                match probe {
                    Ok(Ok(ch)) => {
                        let _ = ch.close().await;
                    }
                    _ => {
                        if let Ok(h) =
                            tokio::time::timeout(Duration::from_secs(1), handle_arc.lock()).await
                        {
                            let _ = h
                                .disconnect(
                                    Disconnect::ConnectionLost,
                                    "Connection lost after system wake",
                                    "en",
                                )
                                .await;
                        }
                    }
                }
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn open_pty_shell_from_handle(
        &self,
        events: EventBus,
        handle: Handle<ClientHandler>,
        cols: u16,
        rows: u16,
        startup_command: Option<&str>,
        welcome_banner: Option<String>,
        host_id: Option<String>,
        multiplexer: Option<(MultiplexerKind, Option<String>)>,
        host_display: Option<String>,
        forward_agent: bool,
    ) -> AppResult<String> {
        let mut attach_exec_cmd: Option<String> = None;
        let mut missing_mux_notice: Option<String> = None;

        if let Some((mux_kind, session_name)) = multiplexer {
            let available = probe_remote_command(&handle, &mux_kind.probe_command()).await;
            if available {
                attach_exec_cmd = Some(mux_kind.attach_command(session_name.as_deref()));
            } else {
                let host_name = host_display.as_deref().unwrap_or("remote host");
                missing_mux_notice = Some(format!(
                    "{} is not installed on '{}' — started a plain shell instead.",
                    mux_kind.binary_name(),
                    host_name
                ));
            }
        }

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

        if forward_agent {
            let _ = channel.agent_forward(true).await;
        }

        if let Some(exec_cmd) = attach_exec_cmd {
            channel
                .exec(true, exec_cmd)
                .await
                .map_err(|e| AppError::Ssh(format!("Failed to launch remote multiplexer: {e}")))?;
        } else {
            channel
                .request_shell(true)
                .await
                .map_err(|e| AppError::Ssh(format!("Failed to request remote shell: {e}")))?;

            if let Some(cmd) = startup_command
                && !cmd.trim().is_empty()
            {
                let mut cmd_line = cmd.trim().to_string();
                cmd_line.push('\n');
                let _ = channel.data(cmd_line.as_bytes()).await;
            }
        }

        let (mut read_half, write_half) = channel.split();
        let session_id = format!("ssh-{}", Uuid::new_v4());

        let write_half_arc = Arc::new(tokio::sync::Mutex::new(write_half));
        let handle_arc = Arc::new(tokio::sync::Mutex::new(handle));
        let user_closed = Arc::new(AtomicBool::new(false));

        if let Ok(mut guard) = self.sessions.lock() {
            guard.insert(
                session_id.clone(),
                ActiveSshSession {
                    write_half: write_half_arc,
                    handle: handle_arc,
                    host_id,
                    user_closed: user_closed.clone(),
                    disconnect_on_close: true,
                },
            );
        }

        if let Some(notice) = missing_mux_notice {
            events.emit(CoreEvent::SessionNotice(SessionNoticePayload {
                session_id: session_id.clone(),
                message: notice,
            }));
        }

        let sessions_ref = self.sessions.clone();
        let session_id_clone = session_id.clone();

        tokio::spawn(async move {
            if let Some(banner_text) = welcome_banner {
                events.emit(CoreEvent::TerminalOutput(TerminalOutputPayload {
                    session_id: session_id_clone.clone(),
                    raw_bytes: banner_text.as_bytes().to_vec(),
                    data: banner_text,
                }));
            }

            let mut exit_code: Option<u32> = None;
            let mut stdout_decoder = Utf8Stream::new();
            let mut stderr_decoder = Utf8Stream::new();

            while let Some(msg) = read_half.wait().await {
                match msg {
                    ChannelMsg::Data { ref data } => {
                        let raw_bytes = data.to_vec();
                        let text = stdout_decoder.decode(&raw_bytes);
                        events.emit(CoreEvent::TerminalOutput(TerminalOutputPayload {
                            session_id: session_id_clone.clone(),
                            raw_bytes,
                            data: text,
                        }));
                    }
                    ChannelMsg::ExtendedData { ref data, .. } => {
                        let raw_bytes = data.to_vec();
                        let text = stderr_decoder.decode(&raw_bytes);
                        events.emit(CoreEvent::TerminalOutput(TerminalOutputPayload {
                            session_id: session_id_clone.clone(),
                            raw_bytes,
                            data: text,
                        }));
                    }
                    ChannelMsg::ExitStatus { exit_status } => {
                        exit_code = Some(exit_status);
                    }
                    // OpenSSH sends EOF *before* exit-status, so only Close ends the session.
                    ChannelMsg::Close => {
                        break;
                    }
                    _ => {}
                }
            }

            if let Ok(mut guard) = sessions_ref.lock() {
                guard.remove(&session_id_clone);
            }
            let unexpected_disconnect = exit_code.is_none() && !user_closed.load(Ordering::SeqCst);
            events.emit(CoreEvent::TerminalExit(TerminalExitPayload {
                session_id: session_id_clone,
                reason: match exit_code {
                    Some(code) => format!("SSH session exited (status {code})"),
                    None if unexpected_disconnect => "SSH connection lost".to_string(),
                    None => "SSH connection closed".to_string(),
                },
                exit_code,
                unexpected_disconnect,
            }));
        });

        Ok(session_id)
    }

    pub async fn write_session(&self, session_id: &str, data: &[u8]) -> AppResult<()> {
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
            .data(data)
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

    /// Run a non-interactive command over an independent exec channel on an existing live SSH session.
    /// Does not interfere with the interactive PTY channel or scrollback.
    pub async fn exec_on_session(
        &self,
        session_id: &str,
        command: &str,
        timeout: Duration,
    ) -> AppResult<ExecOutput> {
        let handle = {
            let guard = self
                .sessions
                .lock()
                .map_err(|_| AppError::Ssh("SSH session table lock poisoned".into()))?;
            guard
                .get(session_id)
                .map(|s| s.handle.clone())
                .ok_or_else(|| AppError::NotFound(format!("SSH session {session_id} not found")))?
        };

        let mut ch = tokio::time::timeout(timeout, async {
            let h = handle.lock().await;
            h.channel_open_session().await
        })
        .await
        .map_err(|_| AppError::Ssh("Timed out opening SSH exec channel".into()))?
        .map_err(|e| AppError::Ssh(format!("Could not open SSH exec channel: {e}")))?;

        let exec_res = tokio::time::timeout(timeout, async {
            ch.exec(true, command)
                .await
                .map_err(|e| AppError::Ssh(format!("SSH exec failed: {e}")))?;
            let mut stdout = Vec::new();
            let mut stderr = Vec::new();
            let mut exit_code: Option<u32> = None;
            while let Some(msg) = ch.wait().await {
                match msg {
                    ChannelMsg::Data { data } => {
                        if stdout.len() < 1024 * 1024 {
                            stdout.extend_from_slice(&data);
                        }
                    }
                    ChannelMsg::ExtendedData { data, ext } => {
                        if ext == 1 && stderr.len() < 256 * 1024 {
                            stderr.extend_from_slice(&data);
                        }
                    }
                    ChannelMsg::ExitStatus { exit_status } => exit_code = Some(exit_status),
                    ChannelMsg::Close => break,
                    _ => {}
                }
            }
            let _ = ch.close().await;
            Ok::<ExecOutput, AppError>(ExecOutput {
                stdout: String::from_utf8_lossy(&stdout).to_string(),
                stderr: String::from_utf8_lossy(&stderr).to_string(),
                exit_code,
            })
        })
        .await
        .map_err(|_| AppError::Ssh("SSH exec command timed out".into()))??;

        Ok(exec_res)
    }

    /// Connect to a Vault or `~/.ssh/config` host, run a single non-interactive command with
    /// timeout, collect stdout/stderr/exit_code, and disconnect cleanly (used by Multi-Host Snippets).
    pub async fn run_oneshot_exec(
        db: Arc<VaultDb>,
        verifier: Arc<dyn HostKeyVerifier>,
        prompter: Arc<dyn AuthPrompter>,
        host_id: &str,
        command: &str,
        timeout: Duration,
    ) -> AppResult<ExecOutput> {
        let handle = if let Some(alias) = host_id.strip_prefix("sshcfg:") {
            connect_and_authenticate_ssh_config_with_prompter(db, verifier, prompter, alias).await?
        } else {
            connect_and_authenticate_with_prompter(db, verifier, prompter, host_id).await?
        };

        let mut ch = tokio::time::timeout(timeout, handle.channel_open_session())
            .await
            .map_err(|_| AppError::Ssh("Timed out opening SSH exec channel".into()))?
            .map_err(|e| AppError::Ssh(format!("Failed to open SSH exec channel: {e}")))?;

        let exec_res = tokio::time::timeout(timeout, async {
            ch.exec(true, command)
                .await
                .map_err(|e| AppError::Ssh(format!("SSH exec failed: {e}")))?;
            let mut stdout = Vec::new();
            let mut stderr = Vec::new();
            let mut exit_code: Option<u32> = None;
            while let Some(msg) = ch.wait().await {
                match msg {
                    ChannelMsg::Data { data } => {
                        if stdout.len() < 1024 * 1024 {
                            stdout.extend_from_slice(&data);
                        }
                    }
                    ChannelMsg::ExtendedData { data, ext } => {
                        if ext == 1 && stderr.len() < 256 * 1024 {
                            stderr.extend_from_slice(&data);
                        }
                    }
                    ChannelMsg::ExitStatus { exit_status } => exit_code = Some(exit_status),
                    ChannelMsg::Close => break,
                    _ => {}
                }
            }
            let _ = ch.close().await;
            Ok::<ExecOutput, AppError>(ExecOutput {
                stdout: String::from_utf8_lossy(&stdout).to_string(),
                stderr: String::from_utf8_lossy(&stderr).to_string(),
                exit_code,
            })
        })
        .await
        .map_err(|_| AppError::Ssh("Remote command timed out".into()))??;

        let _ = handle
            .disconnect(Disconnect::ByApplication, "Done", "en")
            .await;
        Ok(exec_res)
    }

    /// Open an independent streaming exec channel on an existing live SSH session
    /// (e.g. `docker logs -f --tail 200 <id>`). Dropping or sending on the returned
    /// `oneshot::Sender<()>` immediately terminates the channel cleanly.
    pub async fn spawn_streaming_exec(
        &self,
        session_id: &str,
        command: &str,
    ) -> AppResult<(
        tokio::sync::mpsc::UnboundedReceiver<String>,
        tokio::sync::oneshot::Sender<()>,
    )> {
        let handle = {
            let guard = self
                .sessions
                .lock()
                .map_err(|_| AppError::Ssh("SSH session table lock poisoned".into()))?;
            guard
                .get(session_id)
                .map(|s| s.handle.clone())
                .ok_or_else(|| AppError::NotFound(format!("SSH session {session_id} not found")))?
        };

        let mut ch = tokio::time::timeout(Duration::from_secs(6), async {
            let h = handle.lock().await;
            h.channel_open_session().await
        })
        .await
        .map_err(|_| AppError::Ssh("Timed out opening SSH log stream channel".into()))?
        .map_err(|e| AppError::Ssh(format!("Could not open SSH log stream channel: {e}")))?;

        ch.exec(true, command)
            .await
            .map_err(|e| AppError::Ssh(format!("SSH streaming exec failed: {e}")))?;

        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();

        tokio::spawn(async move {
            let mut decoder = Utf8Stream::new();
            let mut err_decoder = Utf8Stream::new();
            loop {
                tokio::select! {
                    _ = &mut stop_rx => {
                        let _ = ch.eof().await;
                        let _ = ch.close().await;
                        break;
                    }
                    msg = ch.wait() => {
                        match msg {
                            Some(ChannelMsg::Data { ref data }) => {
                                let text = decoder.decode(data);
                                if tx.send(text).is_err() {
                                    let _ = ch.close().await;
                                    break;
                                }
                            }
                            Some(ChannelMsg::ExtendedData { ref data, .. }) => {
                                let text = err_decoder.decode(data);
                                if tx.send(text).is_err() {
                                    let _ = ch.close().await;
                                    break;
                                }
                            }
                            Some(ChannelMsg::Close) | None => break,
                            _ => {}
                        }
                    }
                }
            }
        });

        Ok((rx, stop_tx))
    }

    /// Open a new interactive PTY terminal session executing `command` directly over an
    /// existing authenticated SSH connection (e.g. `docker exec -it <id> bash/sh`).
    /// Closing this child session only closes its channel and never disconnects the parent SSH tab.
    pub async fn open_pty_command_on_session(
        &self,
        events: EventBus,
        source_session_id: &str,
        command: &str,
        cols: u16,
        rows: u16,
        welcome_banner: Option<String>,
    ) -> AppResult<String> {
        let (handle_arc, host_id) = {
            let guard = self
                .sessions
                .lock()
                .map_err(|_| AppError::Ssh("SSH session table lock poisoned".into()))?;
            guard
                .get(source_session_id)
                .map(|s| (s.handle.clone(), s.host_id.clone()))
                .ok_or_else(|| {
                    AppError::NotFound(format!("SSH session {source_session_id} not found"))
                })?
        };

        let channel = {
            let h = handle_arc.lock().await;
            h.channel_open_session()
                .await
                .map_err(|e| AppError::Ssh(format!("Failed to open SSH PTY channel: {e}")))?
        };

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
            .map_err(|e| AppError::Ssh(format!("Failed to request container PTY: {e}")))?;

        channel
            .exec(true, command)
            .await
            .map_err(|e| AppError::Ssh(format!("Failed to exec container shell: {e}")))?;

        let (mut read_half, write_half) = channel.split();
        let session_id = format!("ssh-exec-{}", Uuid::new_v4());
        let write_half_arc = Arc::new(tokio::sync::Mutex::new(write_half));
        let user_closed = Arc::new(AtomicBool::new(false));

        if let Ok(mut guard) = self.sessions.lock() {
            guard.insert(
                session_id.clone(),
                ActiveSshSession {
                    write_half: write_half_arc,
                    handle: handle_arc,
                    host_id,
                    user_closed: user_closed.clone(),
                    disconnect_on_close: false,
                },
            );
        }

        let sessions_ref = self.sessions.clone();
        let session_id_clone = session_id.clone();

        tokio::spawn(async move {
            if let Some(banner_text) = welcome_banner {
                events.emit(CoreEvent::TerminalOutput(TerminalOutputPayload {
                    session_id: session_id_clone.clone(),
                    raw_bytes: banner_text.as_bytes().to_vec(),
                    data: banner_text,
                }));
            }

            let mut exit_code: Option<u32> = None;
            let mut stdout_decoder = Utf8Stream::new();
            let mut stderr_decoder = Utf8Stream::new();

            while let Some(msg) = read_half.wait().await {
                match msg {
                    ChannelMsg::Data { ref data } => {
                        let raw_bytes = data.to_vec();
                        let text = stdout_decoder.decode(&raw_bytes);
                        events.emit(CoreEvent::TerminalOutput(TerminalOutputPayload {
                            session_id: session_id_clone.clone(),
                            raw_bytes,
                            data: text,
                        }));
                    }
                    ChannelMsg::ExtendedData { ref data, .. } => {
                        let raw_bytes = data.to_vec();
                        let text = stderr_decoder.decode(&raw_bytes);
                        events.emit(CoreEvent::TerminalOutput(TerminalOutputPayload {
                            session_id: session_id_clone.clone(),
                            raw_bytes,
                            data: text,
                        }));
                    }
                    ChannelMsg::ExitStatus { exit_status } => exit_code = Some(exit_status),
                    ChannelMsg::Close => break,
                    _ => {}
                }
            }

            if let Ok(mut guard) = sessions_ref.lock() {
                guard.remove(&session_id_clone);
            }
            events.emit(CoreEvent::TerminalExit(TerminalExitPayload {
                session_id: session_id_clone,
                exit_code,
                reason: match exit_code {
                    Some(code) => format!("Container shell exited (status {code})"),
                    None => "Container shell closed".to_string(),
                },
                unexpected_disconnect: false,
            }));
        });

        Ok(session_id)
    }

    pub async fn close_session(&self, session_id: &str) -> AppResult<()> {
        let removed = self
            .sessions
            .lock()
            .ok()
            .and_then(|mut g| g.remove(session_id));
        if let Some(session) = removed {
            session.user_closed.store(true, Ordering::SeqCst);
            {
                let write_guard = session.write_half.lock().await;
                let _ = write_guard.eof().await;
                let _ = write_guard.close().await;
            }
            if session.disconnect_on_close {
                let handle_guard = session.handle.lock().await;
                let _ = handle_guard
                    .disconnect(Disconnect::ByApplication, "Closed by user", "en")
                    .await;
            }
        }
        Ok(())
    }
}

async fn probe_remote_command(handle: &Handle<ClientHandler>, cmd: &str) -> bool {
    let res = tokio::time::timeout(Duration::from_secs(5), async {
        let mut ch = handle.channel_open_session().await.ok()?;
        ch.exec(true, cmd).await.ok()?;
        let mut status: Option<u32> = None;
        while let Some(msg) = ch.wait().await {
            match msg {
                ChannelMsg::ExitStatus { exit_status } => status = Some(exit_status),
                ChannelMsg::Close => break,
                _ => {}
            }
        }
        Some(status == Some(0))
    })
    .await;
    matches!(res, Ok(Some(true)))
}

pub async fn connect_and_authenticate(
    db: Arc<VaultDb>,
    verifier: Arc<dyn HostKeyVerifier>,
    host_id: &str,
) -> AppResult<Handle<ClientHandler>> {
    connect_and_authenticate_with_prompter(db, verifier, Arc::new(NoopAuthPrompter), host_id).await
}

pub async fn connect_and_authenticate_with_prompter(
    db: Arc<VaultDb>,
    verifier: Arc<dyn HostKeyVerifier>,
    prompter: Arc<dyn AuthPrompter>,
    host_id: &str,
) -> AppResult<Handle<ClientHandler>> {
    if let Some(alias) = host_id.strip_prefix("sshcfg:") {
        return connect_and_authenticate_ssh_config_with_prompter(db, verifier, prompter, alias)
            .await;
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

    let keepalive_secs = chain
        .last()
        .and_then(|h| h.keepalive_interval_secs)
        .unwrap_or(DEFAULT_KEEPALIVE_SECS)
        .clamp(5, 300);

    let ssh_config = Arc::new(Config {
        inactivity_timeout: Some(Duration::from_secs(3600)),
        keepalive_interval: Some(Duration::from_secs(keepalive_secs as u64)),
        keepalive_max: KEEPALIVE_MAX_MISSED,
        ..Default::default()
    });

    let first_hop = &chain[0];
    let first_handler = ClientHandler::new(
        &first_hop.address,
        first_hop.port,
        db.clone(),
        verifier.clone(),
    )
    .with_agent_forwarding(chain.len() == 1 && first_hop.forward_agent);
    let mut current_handle = if let Some(ref proxy_cmd) = first_hop.proxy_command
        && !proxy_cmd.trim().is_empty()
    {
        let home = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_default();
        let proxy_stream = spawn_proxy_command_stream(
            proxy_cmd,
            &first_hop.address,
            first_hop.port,
            &first_hop.username,
            &home,
        )?;
        client::connect_stream(ssh_config.clone(), proxy_stream, first_handler)
            .await
            .map_err(|e| {
                AppError::Ssh(format!(
                    "Failed SSH handshake via ProxyCommand for '{}' ({}:{}): {e}",
                    first_hop.label, first_hop.address, first_hop.port
                ))
            })?
    } else {
        client::connect(
            ssh_config.clone(),
            (first_hop.address.as_str(), first_hop.port),
            first_handler,
        )
        .await
        .map_err(|e| {
            AppError::Ssh(format!(
                "Failed to connect to {}:{}: {e}",
                first_hop.address, first_hop.port
            ))
        })?
    };

    authenticate_single_hop(&mut current_handle, &db, first_hop, prompter.as_ref()).await?;

    let total_hops = chain.len();
    for (idx, next_hop) in chain.iter().enumerate().skip(1) {
        let is_final_hop = idx + 1 == total_hops;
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
        let next_handler = ClientHandler::new(
            &next_hop.address,
            next_hop.port,
            db.clone(),
            verifier.clone(),
        )
        .with_agent_forwarding(is_final_hop && next_hop.forward_agent);
        let mut next_handle = client::connect_stream(ssh_config.clone(), stream, next_handler)
            .await
            .map_err(|e| {
                AppError::Ssh(format!(
                    "Failed SSH handshake over ProxyJump to {}:{}: {e}",
                    next_hop.address, next_hop.port
                ))
            })?;

        authenticate_single_hop(&mut next_handle, &db, next_hop, prompter.as_ref()).await?;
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
        && !home.is_empty()
    {
        return std::path::PathBuf::from(home).join(rest);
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

fn resolve_proxy_program(raw_prog: &str, home: &str) -> String {
    let lower = raw_prog.to_ascii_lowercase();
    let is_cloudflared = lower == "cloudflared"
        || lower == "cloudflared.exe"
        || lower.ends_with("/cloudflared")
        || lower.ends_with("/cloudflared.exe")
        || lower.ends_with(r"\cloudflared")
        || lower.ends_with(r"\cloudflared.exe");

    if is_cloudflared {
        #[cfg(windows)]
        {
            let candidates = [
                std::path::PathBuf::from(home)
                    .join(".ssh")
                    .join("cloudflared.exe"),
                std::path::PathBuf::from(r"C:\Program Files (x86)\cloudflared\cloudflared.exe"),
                std::path::PathBuf::from(r"C:\Program Files\cloudflared\cloudflared.exe"),
                std::path::PathBuf::from(r"C:\ProgramData\chocolatey\bin\cloudflared.exe"),
            ];
            if let Some(found) = candidates.into_iter().find(|p| p.exists()) {
                return found.to_string_lossy().to_string();
            }
            return "cloudflared.exe".to_string();
        }
        #[cfg(not(windows))]
        {
            // Never execute a Windows `.exe` on Unix even if `~/.ssh/cloudflared.exe` exists.
            let candidates = [
                std::path::PathBuf::from("/usr/bin/cloudflared"),
                std::path::PathBuf::from("/usr/local/bin/cloudflared"),
                std::path::PathBuf::from("/opt/homebrew/bin/cloudflared"),
                std::path::PathBuf::from(home)
                    .join(".local")
                    .join("bin")
                    .join("cloudflared"),
                std::path::PathBuf::from(home)
                    .join(".ssh")
                    .join("cloudflared"),
            ];
            if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
                return found.to_string_lossy().to_string();
            }
            return "cloudflared".to_string();
        }
    }

    if raw_prog.starts_with('~') || raw_prog.contains('/') || raw_prog.contains('\\') {
        expand_ssh_config_path(raw_prog, home)
            .to_string_lossy()
            .to_string()
    } else {
        // Bare executable name (e.g. `nc`, `socat`, `ssh`): let OS resolve from $PATH.
        raw_prog.to_string()
    }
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

    let raw_prog = tokens[0].trim_matches('"').trim_matches('\'');
    let args: Vec<&str> = tokens[1..]
        .iter()
        .map(|s| s.trim_matches('"').trim_matches('\''))
        .collect();

    let resolved_prog = resolve_proxy_program(raw_prog, home);

    let mut cmd = tokio::process::Command::new(&resolved_prog);
    cmd.args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);

    #[cfg(windows)]
    {
        cmd.creation_flags(0x08000000);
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
    db: Arc<VaultDb>,
    verifier: Arc<dyn HostKeyVerifier>,
    host_alias: &str,
) -> AppResult<Handle<ClientHandler>> {
    connect_and_authenticate_ssh_config_with_prompter(
        db,
        verifier,
        Arc::new(NoopAuthPrompter),
        host_alias,
    )
    .await
}

pub async fn connect_and_authenticate_ssh_config_with_prompter(
    db: Arc<VaultDb>,
    verifier: Arc<dyn HostKeyVerifier>,
    prompter: Arc<dyn AuthPrompter>,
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
        keepalive_interval: Some(Duration::from_secs(DEFAULT_KEEPALIVE_SECS as u64)),
        keepalive_max: KEEPALIVE_MAX_MISSED,
        ..Default::default()
    });

    let handler = ClientHandler::new(&entry.hostname, entry.port, db.clone(), verifier);

    let mut handle = if let Some(ref proxy_cmd) = entry.proxy_command {
        let proxy_stream =
            spawn_proxy_command_stream(proxy_cmd, &entry.hostname, entry.port, &username, &home)?;
        client::connect_stream(ssh_config, proxy_stream, handler)
            .await
            .map_err(|e| {
                AppError::Ssh(format!(
                    "Failed SSH handshake via ProxyCommand for '{}' ({}:{}): {e}",
                    entry.alias, entry.hostname, entry.port
                ))
            })?
    } else {
        client::connect(ssh_config, (entry.hostname.as_str(), entry.port), handler)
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

    // Try local SSH Agent first (matches OpenSSH order and supports 1Password / Bitwarden / FIDO2)
    if let Ok(true) = authenticate_with_agent(&mut handle, &username).await {
        return Ok(handle);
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
        if looks_like_fido2_key_file(&pem) {
            last_err = Some(FIDO2_AGENT_GUIDANCE.into());
            continue;
        }
        let key_pair = match decode_secret_key(pem.trim(), None) {
            Ok(kp) => kp,
            Err(_) => {
                match prompter
                    .prompt_secret(
                        &entry.alias,
                        "SSH Key Passphrase",
                        &format!("Enter passphrase for '{}':", key_path.display()),
                        true,
                    )
                    .await
                {
                    Some(pass) => match decode_secret_key(pem.trim(), Some(&pass)) {
                        Ok(kp) => kp,
                        Err(e) => {
                            last_err =
                                Some(format!("Failed to decode key {}: {e}", key_path.display()));
                            continue;
                        }
                    },
                    None => {
                        last_err = Some("Authentication cancelled by user".into());
                        break;
                    }
                }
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

    if let Ok(vault_keys) = db.list_ssh_keys() {
        for vk in vault_keys {
            if let Ok(dec) = db.get_decrypted_ssh_key(&vk.id)
                && let Ok(kp) =
                    decode_secret_key(dec.private_key_pem.trim(), dec.passphrase.as_deref())
            {
                let key_with_alg = PrivateKeyWithHashAlg::new(Arc::new(kp), best_hash);
                if let Ok(res) = handle.authenticate_publickey(&username, key_with_alg).await
                    && res.success()
                {
                    return Ok(handle);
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
    prompter: &dyn AuthPrompter,
) -> AppResult<()> {
    let auth_res = match hop.auth_method.as_str() {
        "agent" => {
            if authenticate_with_agent(handle, &hop.username).await? {
                return Ok(());
            }
            return Err(AppError::Ssh(format!(
                "SSH agent authentication failed for '{}': none of the loaded agent keys were accepted by {}@{}",
                hop.label, hop.username, hop.address
            )));
        }
        "key" => {
            let key_pair = if let Some(key_id) = hop.ssh_key_id.as_deref() {
                let dec_key = db.get_decrypted_ssh_key(key_id)?;
                match decode_secret_key(&dec_key.private_key_pem, dec_key.passphrase.as_deref()) {
                    Ok(kp) => kp,
                    Err(_) => {
                        let pass = prompter
                            .prompt_secret(
                                &hop.label,
                                "SSH Key Passphrase",
                                &format!(
                                    "Enter passphrase for key '{}' on '{}':",
                                    dec_key.label, hop.label
                                ),
                                true,
                            )
                            .await
                            .ok_or_else(|| {
                                AppError::Ssh("Authentication cancelled by user".into())
                            })?;
                        decode_secret_key(&dec_key.private_key_pem, Some(&pass)).map_err(|e| {
                            AppError::Ssh(format!("Failed to decode SSH private key: {e}"))
                        })?
                    }
                }
            } else if let Some(id_path) = hop
                .identity_file_path
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                let home = std::env::var("USERPROFILE")
                    .or_else(|_| std::env::var("HOME"))
                    .unwrap_or_default();
                let resolved = expand_ssh_config_path(id_path, &home);
                let pem = std::fs::read_to_string(&resolved).map_err(|e| {
                    AppError::Ssh(format!(
                        "Failed to read linked identity file '{}': {e}",
                        resolved.display()
                    ))
                })?;
                if looks_like_fido2_key_file(&pem) {
                    if let Ok(true) = authenticate_with_agent(handle, &hop.username).await {
                        return Ok(());
                    }
                    return Err(AppError::Ssh(FIDO2_AGENT_GUIDANCE.into()));
                }
                match decode_secret_key(pem.trim(), None) {
                    Ok(kp) => kp,
                    Err(_) => {
                        let pass = prompter
                            .prompt_secret(
                                &hop.label,
                                "SSH Key Passphrase",
                                &format!("Enter passphrase for '{}':", resolved.display()),
                                true,
                            )
                            .await
                            .ok_or_else(|| {
                                AppError::Ssh("Authentication cancelled by user".into())
                            })?;
                        decode_secret_key(pem.trim(), Some(&pass)).map_err(|e| {
                            AppError::Ssh(format!(
                                "Failed to decode linked identity file '{}': {e}",
                                resolved.display()
                            ))
                        })?
                    }
                }
            } else {
                return Err(AppError::InvalidInput(format!(
                    "Host '{}' is configured for SSH Key authentication but no key or identity file is configured",
                    hop.label
                )));
            };

            let best_hash = handle
                .best_supported_rsa_hash()
                .await
                .map_err(|e| AppError::Ssh(format!("Failed to query RSA hash support: {e}")))?
                .flatten();

            let key_with_alg = PrivateKeyWithHashAlg::new(Arc::new(key_pair), best_hash);
            handle
                .authenticate_publickey(&hop.username, key_with_alg)
                .await
                .map_err(|e| {
                    AppError::Ssh(format!(
                        "SSH public key authentication error on '{}': {e}",
                        hop.label
                    ))
                })?
        }
        _ => {
            let password = hop.password.clone().unwrap_or_default();
            handle
                .authenticate_password(&hop.username, &password)
                .await
                .map_err(|e| {
                    AppError::Ssh(format!(
                        "SSH password authentication error on '{}': {e}",
                        hop.label
                    ))
                })?
        }
    };

    match auth_res {
        AuthResult::Success => Ok(()),
        AuthResult::Failure {
            remaining_methods,
            partial_success,
        } => {
            if (partial_success || remaining_methods.contains(&MethodKind::KeyboardInteractive))
                && authenticate_keyboard_interactive(handle, &hop.username, &hop.label, prompter)
                    .await?
            {
                return Ok(());
            }
            if hop.auth_method == "key" {
                Err(AppError::Ssh(format!(
                    "SSH key rejected by server '{}@{}'",
                    hop.username, hop.address
                )))
            } else {
                Err(AppError::Ssh(format!(
                    "Invalid password for '{}@{}'",
                    hop.username, hop.address
                )))
            }
        }
    }
}

async fn authenticate_keyboard_interactive<H: client::Handler>(
    handle: &mut Handle<H>,
    username: &str,
    host_label: &str,
    prompter: &dyn AuthPrompter,
) -> AppResult<bool> {
    let mut resp = handle
        .authenticate_keyboard_interactive_start(username, None)
        .await
        .map_err(|e| AppError::Ssh(format!("Keyboard-interactive auth error: {e}")))?;

    for _ in 0..5 {
        match resp {
            KeyboardInteractiveAuthResponse::Success => return Ok(true),
            KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(false),
            KeyboardInteractiveAuthResponse::InfoRequest {
                name,
                instructions,
                prompts,
            } => {
                let mut answers = Vec::with_capacity(prompts.len());
                for p in prompts {
                    let title = if name.trim().is_empty() {
                        "SSH Verification (2FA)".to_string()
                    } else {
                        name.clone()
                    };
                    let prompt_text = if instructions.trim().is_empty() {
                        p.prompt
                    } else {
                        format!("{}\n{}", instructions.trim(), p.prompt)
                    };
                    let answer = prompter
                        .prompt_secret(host_label, &title, &prompt_text, !p.echo)
                        .await
                        .ok_or_else(|| AppError::Ssh("Authentication cancelled by user".into()))?;
                    answers.push(answer);
                }
                resp = handle
                    .authenticate_keyboard_interactive_respond(answers)
                    .await
                    .map_err(|e| {
                        AppError::Ssh(format!("Keyboard-interactive response error: {e}"))
                    })?;
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::resolve_proxy_program;

    #[test]
    fn resolves_cloudflared_safely_for_current_os() {
        let resolved = resolve_proxy_program("cloudflared", "/nonexistent-home");
        #[cfg(not(windows))]
        assert!(
            !resolved.ends_with(".exe"),
            "Unix must never resolve cloudflared to a Windows .exe: {resolved}"
        );
        #[cfg(windows)]
        assert!(resolved.to_ascii_lowercase().contains("cloudflared"));
    }

    #[test]
    fn preserves_bare_path_commands_without_prefixing_home() {
        assert_eq!(resolve_proxy_program("nc", "/home/example"), "nc");
        assert_eq!(resolve_proxy_program("socat", "/home/example"), "socat");
    }
}
