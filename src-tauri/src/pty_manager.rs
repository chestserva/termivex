use crate::error::{AppError, AppResult};
use crate::utf8_stream::Utf8Stream;
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
pub struct TerminalOutputPayload {
    pub session_id: String,
    pub data: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TerminalExitPayload {
    pub session_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SshConfigHost {
    pub alias: String,
    pub hostname: String,
    pub user: Option<String>,
    pub port: u16,
    pub identity_file: Option<String>,
    pub proxy_command: Option<String>,
    pub is_cloudflare: bool,
    pub config_path: String,
}

pub fn parse_user_ssh_config() -> AppResult<Vec<SshConfigHost>> {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    if home.is_empty() {
        return Ok(Vec::new());
    }
    let config_path = std::path::PathBuf::from(&home).join(".ssh").join("config");
    let config_path_str = config_path.to_string_lossy().to_string();
    if !config_path.exists() {
        return Ok(Vec::new());
    }

    let content = std::fs::read_to_string(&config_path)?;
    let mut results: Vec<SshConfigHost> = Vec::new();
    let mut current: Option<SshConfigHost> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(2, |c: char| c.is_whitespace() || c == '=');
        let key = parts.next().unwrap_or("").trim().to_lowercase();
        let val = parts
            .next()
            .unwrap_or("")
            .trim()
            .trim_start_matches('=')
            .trim();
        if key.is_empty() || val.is_empty() {
            continue;
        }

        if key == "host" {
            if let Some(prev) = current.take() {
                if !prev.alias.contains('*') && !prev.alias.contains('?') {
                    results.push(prev);
                }
            }
            let first_alias = val.split_whitespace().next().unwrap_or(val).to_string();
            current = Some(SshConfigHost {
                alias: first_alias.clone(),
                hostname: first_alias,
                user: None,
                port: 22,
                identity_file: None,
                proxy_command: None,
                is_cloudflare: false,
                config_path: config_path_str.clone(),
            });
        } else if let Some(ref mut entry) = current {
            match key.as_str() {
                "hostname" => {
                    entry.hostname = val.to_string();
                }
                "user" => {
                    entry.user = Some(val.to_string());
                }
                "port" => {
                    if let Ok(p) = val.parse::<u16>() {
                        entry.port = p;
                    }
                }
                "identityfile" => {
                    entry.identity_file = Some(val.trim_matches('"').to_string());
                }
                "proxycommand" => {
                    let cmd_str = val.to_string();
                    entry.is_cloudflare = cmd_str.to_lowercase().contains("cloudflared");
                    entry.proxy_command = Some(cmd_str);
                }
                _ => {}
            }
        }
    }

    if let Some(prev) = current.take() {
        if !prev.alias.contains('*') && !prev.alias.contains('?') {
            results.push(prev);
        }
    }

    Ok(results)
}

/// Wraps the user's existing PowerShell prompt so every prompt also emits
/// `OSC 9;9;"<cwd>"` (the Windows Terminal convention). PowerShell's `cd` doesn't
/// change the process working directory, so this is how the UI learns a tab's folder.
/// Uses `[char]34` instead of literal quotes to survive Windows argv quoting.
const POWERSHELL_CWD_HOOK: &str = "$global:__terminuxPrompt=$function:prompt;function global:prompt{[Console]::Write([char]27+']9;9;'+[char]34+$PWD.ProviderPath+[char]34+[char]7);& $global:__terminuxPrompt}";

/// Same OSC 9;9 report for cmd.exe via its PROMPT variable (`$e` = ESC, `$P` = cwd).
const CMD_PROMPT_WITH_CWD: &str = "$e]9;9;$P$e\\$P$G";

struct PtySessionHandle {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    killer: Box<dyn portable_pty::ChildKiller + Send + Sync>,
    /// "powershell" | "cmd" | "wsl" | "bash" | "sshcfg"
    shell: String,
    /// Windows PID of the shell (used to detect a nested ssh/wsl for the Files panel)
    pid: Option<u32>,
}

/// What the Files panel needs to know about a PTY tab.
#[derive(Debug, Clone)]
pub struct PtySessionInfo {
    pub shell: String,
    pub pid: Option<u32>,
}

#[derive(Clone, Default)]
pub struct PtyManager {
    sessions: Arc<Mutex<HashMap<String, PtySessionHandle>>>,
}

impl PtyManager {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn spawn_local_shell(
        &self,
        app: AppHandle,
        shell_type: Option<String>,
        cwd: Option<String>,
        cols: u16,
        rows: u16,
    ) -> AppResult<String> {
        let requested_cwd = cwd.map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
        let is_wsl = cfg!(windows) && shell_type.as_deref() == Some("wsl");
        if let Some(dir) = &requested_cwd {
            if !is_wsl && !std::path::Path::new(dir).is_dir() {
                return Err(AppError::Pty(format!("Folder not found: {dir}")));
            }
        }

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: rows.max(10),
                cols: cols.max(20),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| AppError::Pty(format!("Failed to open PTY: {e}")))?;

        // Linux has one choice: the user's login shell (fish by default on CachyOS)
        let system_shell = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/bin/bash".to_string());
        let program: &str = if cfg!(windows) {
            match shell_type.as_deref() {
                Some("cmd") => "cmd.exe",
                Some("wsl") => "wsl.exe",
                _ => "powershell.exe",
            }
        } else {
            system_shell.as_str()
        };

        // Created before spawning: WSL tabs carry it into Linux as their session tag.
        let session_id = format!("pty-{}", Uuid::new_v4());

        let mut cmd = CommandBuilder::new(program);
        match program {
            "powershell.exe" => {
                cmd.args(["-NoExit", "-Command", POWERSHELL_CWD_HOOK]);
            }
            "cmd.exe" => {
                cmd.env("PROMPT", CMD_PROMPT_WITH_CWD);
            }
            "wsl.exe" => {
                // WSL resolves Linux paths (~/x, /mnt/d/x) itself
                if let Some(dir) = &requested_cwd {
                    cmd.args(["--cd", dir.as_str()]);
                }
                // Tag the Linux shell so files::wsl::wsl_cwd can find its folder
                cmd.env("TERMINUX_SESSION", &session_id);
                cmd.env("WSLENV", "TERMINUX_SESSION");
            }
            _ => {}
        }
        if !cfg!(windows) {
            // Started from a desktop launcher these aren't set, and TUIs need them
            cmd.env("TERM", "xterm-256color");
            cmd.env("COLORTERM", "truecolor");
        }
        let shell_name = if cfg!(windows) {
            program.trim_end_matches(".exe").to_string()
        } else {
            "system".to_string()
        };

        let home = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .ok();
        let start_dir = if is_wsl { home } else { requested_cwd.or(home) };
        if let Some(dir) = start_dir {
            cmd.cwd(dir);
        }

        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| AppError::Pty(format!("Failed to spawn {program}: {e}")))?;
        let killer = child.clone_killer();
        let pid = child.process_id();

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| AppError::Pty(format!("Failed to clone PTY reader: {e}")))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| AppError::Pty(format!("Failed to take PTY writer: {e}")))?;

        {
            let mut guard = self
                .sessions
                .lock()
                .map_err(|_| AppError::Pty("PTY mutex poisoned".into()))?;
            guard.insert(
                session_id.clone(),
                PtySessionHandle {
                    master: pair.master,
                    writer,
                    killer,
                    shell: shell_name,
                    pid,
                },
            );
        }

        let sid_clone = session_id.clone();
        let sessions_ref = self.sessions.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut decoder = Utf8Stream::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let text = decoder.decode(&buf[..n]);
                        let _ = app.emit(
                            "terminal-output",
                            TerminalOutputPayload {
                                session_id: sid_clone.clone(),
                                data: text,
                            },
                        );
                    }
                    Err(_) => break,
                }
            }
            let _ = child.wait();
            if let Ok(mut g) = sessions_ref.lock() {
                g.remove(&sid_clone);
            }
            let _ = app.emit(
                "terminal-exit",
                TerminalExitPayload {
                    session_id: sid_clone,
                    reason: "Local shell process exited".into(),
                },
            );
        });

        Ok(session_id)
    }

    /// Spawns native OpenSSH (`ssh <host_alias>`) inside a ConPTY session so that
    /// `~/.ssh/config` directives like `ProxyCommand cloudflared access ssh --hostname %h`
    /// and `IdentityFile` work identically to Tabby / Windows Terminal.
    pub fn spawn_ssh_config_host(
        &self,
        app: AppHandle,
        host_alias: String,
        cols: u16,
        rows: u16,
    ) -> AppResult<String> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: rows.max(10),
                cols: cols.max(20),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| AppError::Pty(format!("Failed to open PTY for ssh config: {e}")))?;

        let ssh_bin = if cfg!(windows) {
            let win_openssh = std::path::Path::new(r"C:\Windows\System32\OpenSSH\ssh.exe");
            if win_openssh.exists() {
                r"C:\Windows\System32\OpenSSH\ssh.exe"
            } else {
                "ssh.exe"
            }
        } else {
            "ssh"
        };

        let mut cmd = CommandBuilder::new(ssh_bin);
        cmd.arg("-tt");
        cmd.arg(&host_alias);
        cmd.env("TERM", "xterm-256color");
        if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
            cmd.cwd(home);
        }

        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| AppError::Pty(format!("Failed to spawn {ssh_bin} {host_alias}: {e}")))?;
        let killer = child.clone_killer();

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| AppError::Pty(format!("Failed to clone PTY reader: {e}")))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| AppError::Pty(format!("Failed to take PTY writer: {e}")))?;

        let session_id = format!("pty-sshcfg-{}", Uuid::new_v4());
        {
            let mut guard = self
                .sessions
                .lock()
                .map_err(|_| AppError::Pty("PTY mutex poisoned".into()))?;
            guard.insert(
                session_id.clone(),
                PtySessionHandle {
                    master: pair.master,
                    writer,
                    killer,
                    shell: "sshcfg".to_string(),
                    pid: child.process_id(),
                },
            );
        }

        let sid_clone = session_id.clone();
        let alias_clone = host_alias.clone();
        let sessions_ref = self.sessions.clone();
        std::thread::spawn(move || {
            let banner = format!(
                "\x1b[38;5;39m● [~/.ssh/config] Connecting to host alias '{alias_clone}' (ProxyCommand / IdentityFile active)...\x1b[0m\r\n"
            );
            let _ = app.emit(
                "terminal-output",
                TerminalOutputPayload {
                    session_id: sid_clone.clone(),
                    data: banner,
                },
            );

            let mut buf = [0u8; 4096];
            let mut decoder = Utf8Stream::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let text = decoder.decode(&buf[..n]);
                        let _ = app.emit(
                            "terminal-output",
                            TerminalOutputPayload {
                                session_id: sid_clone.clone(),
                                data: text,
                            },
                        );
                    }
                    Err(_) => break,
                }
            }
            let _ = child.wait();
            if let Ok(mut g) = sessions_ref.lock() {
                g.remove(&sid_clone);
            }
            let _ = app.emit(
                "terminal-exit",
                TerminalExitPayload {
                    session_id: sid_clone,
                    reason: format!("SSH session ({alias_clone}) exited"),
                },
            );
        });

        Ok(session_id)
    }

    pub fn session_info(&self, session_id: &str) -> Option<PtySessionInfo> {
        let guard = self.sessions.lock().ok()?;
        guard.get(session_id).map(|s| PtySessionInfo {
            shell: s.shell.clone(),
            pid: s.pid,
        })
    }

    pub fn write(&self, session_id: &str, data: &str) -> AppResult<()> {
        let mut guard = self
            .sessions
            .lock()
            .map_err(|_| AppError::Pty("PTY mutex poisoned".into()))?;
        let session = guard
            .get_mut(session_id)
            .ok_or_else(|| AppError::NotFound(format!("PTY session {session_id} not found")))?;
        session.writer.write_all(data.as_bytes())?;
        session.writer.flush()?;
        Ok(())
    }

    pub fn resize(&self, session_id: &str, cols: u16, rows: u16) -> AppResult<()> {
        let guard = self
            .sessions
            .lock()
            .map_err(|_| AppError::Pty("PTY mutex poisoned".into()))?;
        let session = guard
            .get(session_id)
            .ok_or_else(|| AppError::NotFound(format!("PTY session {session_id} not found")))?;
        session
            .master
            .resize(PtySize {
                rows: rows.max(2),
                cols: cols.max(2),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| AppError::Pty(format!("Failed to resize PTY: {e}")))?;
        Ok(())
    }

    pub fn close(&self, session_id: &str) -> AppResult<()> {
        let mut guard = self
            .sessions
            .lock()
            .map_err(|_| AppError::Pty("PTY mutex poisoned".into()))?;
        if let Some(mut session) = guard.remove(session_id) {
            let _ = session.killer.kill();
        }
        Ok(())
    }
}
