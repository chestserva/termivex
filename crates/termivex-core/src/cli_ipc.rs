//! CLI argument parser, `ssh://` URI parser, single-instance local IPC, and OS `ssh://`
//! URL handler registration across Linux, Windows, and macOS (zero new crates).

use crate::error::{AppError, AppResult};
use crate::key_export::restrict_to_current_user;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshUriTarget {
    pub username: Option<String>,
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum IpcAction {
    Connect { target: String },
    OpenSftp { target: String },
    OpenSshUri(SshUriTarget),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
    Gui,
    Action(IpcAction),
    RegisterSshHandler,
    Help,
    Version,
}

pub const CLI_USAGE: &str = "\
Termivex — Native GPU-accelerated SSH, SFTP & Terminal Manager

USAGE:
  termivex                         Launch Termivex desktop app
  termivex connect <host-alias>    Open an SSH tab for a Vault or ~/.ssh/config host
  termivex open --sftp <alias>     Open SFTP view connected to <alias>
  termivex ssh://[user@]host[:port] Connect via ssh:// URL handler
  termivex register-ssh-handler    Register Termivex as the OS ssh:// URL handler
  termivex --version | --help      Show version or help
";

/// Parse an `ssh://[user@]host[:port]` URI strictly without executing any shell commands.
pub fn parse_ssh_uri(raw: &str) -> AppResult<SshUriTarget> {
    let trimmed = raw.trim();
    let rest = trimmed
        .strip_prefix("ssh://")
        .or_else(|| trimmed.strip_prefix("SSH://"))
        .ok_or_else(|| AppError::InvalidInput("URI must start with ssh://".into()))?;

    // Strip optional trailing slash / path / query
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("").trim();
    if authority.is_empty() {
        return Err(AppError::InvalidInput("Missing host in ssh:// URI".into()));
    }

    let (username, hostport) = match authority.rsplit_once('@') {
        Some((u, hp)) => {
            let u = u.trim();
            if u.is_empty()
                || u.chars()
                    .any(|c| c.is_whitespace() || matches!(c, ';' | '|' | '&' | '$' | '`'))
            {
                return Err(AppError::InvalidInput(
                    "Invalid username in ssh:// URI".into(),
                ));
            }
            (Some(u.to_string()), hp)
        }
        None => (None, authority),
    };

    let (host, port) = if let Some(after_bracket) = hostport.strip_prefix('[') {
        // IPv6 literal: [::1] or [::1]:2222
        let (ipv6, rem) = after_bracket
            .split_once(']')
            .ok_or_else(|| AppError::InvalidInput("Unclosed IPv6 bracket in ssh:// URI".into()))?;
        let port = if let Some(p_str) = rem.strip_prefix(':') {
            parse_port(p_str)?
        } else if rem.is_empty() {
            22
        } else {
            return Err(AppError::InvalidInput(
                "Invalid port syntax in ssh:// URI".into(),
            ));
        };
        (ipv6.to_string(), port)
    } else if let Some((h, p_str)) = hostport.rsplit_once(':') {
        (h.to_string(), parse_port(p_str)?)
    } else {
        (hostport.to_string(), 22)
    };

    if host.is_empty()
        || host
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, ';' | '|' | '&' | '$' | '`' | '/'))
    {
        return Err(AppError::InvalidInput("Invalid host in ssh:// URI".into()));
    }

    Ok(SshUriTarget {
        username,
        host,
        port,
    })
}

fn parse_port(s: &str) -> AppResult<u16> {
    let p = s
        .trim()
        .parse::<u16>()
        .map_err(|_| AppError::InvalidInput(format!("Invalid port '{s}' in ssh:// URI")))?;
    if p == 0 {
        return Err(AppError::InvalidInput(
            "Port must be between 1 and 65535".into(),
        ));
    }
    Ok(p)
}

/// Parse command-line arguments (excluding argv[0]).
pub fn parse_cli_args(args: &[String]) -> AppResult<CliCommand> {
    if args.is_empty() {
        return Ok(CliCommand::Gui);
    }

    match args[0].as_str() {
        "-h" | "--help" | "help" => Ok(CliCommand::Help),
        "-V" | "--version" | "version" => Ok(CliCommand::Version),
        "register-ssh-handler" => Ok(CliCommand::RegisterSshHandler),
        "connect" => {
            let target = args
                .get(1)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    AppError::InvalidInput("Usage: termivex connect <host-alias>".into())
                })?;
            if target.starts_with("ssh://") || target.starts_with("SSH://") {
                Ok(CliCommand::Action(IpcAction::OpenSshUri(parse_ssh_uri(
                    target,
                )?)))
            } else {
                Ok(CliCommand::Action(IpcAction::Connect {
                    target: target.to_string(),
                }))
            }
        }
        "open" => {
            let mut sftp = false;
            let mut target: Option<String> = None;
            for arg in &args[1..] {
                if arg == "--sftp" || arg == "-s" {
                    sftp = true;
                } else if !arg.starts_with('-') && target.is_none() {
                    target = Some(arg.clone());
                }
            }
            let target = target.ok_or_else(|| {
                AppError::InvalidInput("Usage: termivex open --sftp <host-alias>".into())
            })?;
            if sftp {
                Ok(CliCommand::Action(IpcAction::OpenSftp { target }))
            } else {
                Ok(CliCommand::Action(IpcAction::Connect { target }))
            }
        }
        first if first.starts_with("ssh://") || first.starts_with("SSH://") => Ok(
            CliCommand::Action(IpcAction::OpenSshUri(parse_ssh_uri(first)?)),
        ),
        other => Err(AppError::InvalidInput(format!(
            "Unknown argument '{other}'. Run `termivex --help` for usage."
        ))),
    }
}

#[derive(Serialize, Deserialize)]
struct IpcEnvelope {
    token: Option<String>,
    action: IpcAction,
}

#[cfg(unix)]
pub fn default_ipc_socket_path() -> PathBuf {
    crate::default_app_data_dir().join("termivex-ipc.sock")
}

#[cfg(windows)]
#[derive(Serialize, Deserialize)]
struct WindowsIpcInfo {
    port: u16,
    token: String,
}

#[cfg(windows)]
fn default_windows_ipc_info_path() -> PathBuf {
    crate::default_app_data_dir().join("termivex-ipc.json")
}

/// Try to send `action` to an already-running Termivex instance.
/// Returns `Ok(true)` if an existing instance accepted the command, `Ok(false)` if no instance is running.
pub fn try_send_ipc_to_running_instance(action: &IpcAction) -> bool {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return false;
    };
    rt.block_on(send_ipc_async(action))
}

async fn send_ipc_async(action: &IpcAction) -> bool {
    #[cfg(unix)]
    {
        let path = default_ipc_socket_path();
        if !path.exists() {
            return false;
        }
        let Ok(Ok(mut stream)) = tokio::time::timeout(
            std::time::Duration::from_millis(800),
            tokio::net::UnixStream::connect(&path),
        )
        .await
        else {
            return false;
        };
        let payload = match serde_json::to_vec(&IpcEnvelope {
            token: None,
            action: action.clone(),
        }) {
            Ok(p) => p,
            Err(_) => return false,
        };
        if stream.write_all(&payload).await.is_err() {
            return false;
        }
        let _ = stream.shutdown().await;
        let mut ack = [0u8; 2];
        matches!(
            tokio::time::timeout(
                std::time::Duration::from_millis(800),
                stream.read_exact(&mut ack)
            )
            .await,
            Ok(Ok(_)) if &ack == b"OK"
        )
    }

    #[cfg(windows)]
    {
        let info_path = default_windows_ipc_info_path();
        let Ok(raw) = std::fs::read_to_string(&info_path) else {
            return false;
        };
        let Ok(info) = serde_json::from_str::<WindowsIpcInfo>(&raw) else {
            return false;
        };
        let Ok(Ok(mut stream)) = tokio::time::timeout(
            std::time::Duration::from_millis(800),
            tokio::net::TcpStream::connect(("127.0.0.1", info.port)),
        )
        .await
        else {
            return false;
        };
        let payload = match serde_json::to_vec(&IpcEnvelope {
            token: Some(info.token),
            action: action.clone(),
        }) {
            Ok(p) => p,
            Err(_) => return false,
        };
        if stream.write_all(&payload).await.is_err() {
            return false;
        }
        let _ = stream.shutdown().await;
        let mut ack = [0u8; 2];
        matches!(
            tokio::time::timeout(
                std::time::Duration::from_millis(800),
                stream.read_exact(&mut ack)
            )
            .await,
            Ok(Ok(_)) if &ack == b"OK"
        )
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = action;
        false
    }
}

/// Start the single-instance local IPC listener in the running Termivex desktop app.
/// Returns a receiver that yields incoming `IpcAction` commands from CLI invocations or `ssh://` URLs.
pub fn start_ipc_server(
    rt: &tokio::runtime::Handle,
) -> Option<tokio::sync::mpsc::UnboundedReceiver<IpcAction>> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<IpcAction>();

    #[cfg(unix)]
    {
        let path = default_ipc_socket_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::remove_file(&path);
        let _guard = rt.enter();
        let listener = tokio::net::UnixListener::bind(&path).ok()?;
        let _ = restrict_to_current_user(&path, false);

        rt.spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = Vec::new();
                if tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    stream.read_to_end(&mut buf),
                )
                .await
                .is_ok()
                    && let Ok(env) = serde_json::from_slice::<IpcEnvelope>(&buf)
                {
                    let _ = tx.send(env.action);
                    let _ = stream.write_all(b"OK").await;
                }
            }
        });
        Some(rx)
    }

    #[cfg(windows)]
    {
        let info_path = default_windows_ipc_info_path();
        if let Some(parent) = info_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let std_listener = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
        std_listener.set_nonblocking(true).ok()?;
        let port = std_listener.local_addr().ok()?.port();
        let token_bytes: [u8; 32] = rand::random();
        let token = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, token_bytes);
        let info = WindowsIpcInfo {
            port,
            token: token.clone(),
        };
        let json = serde_json::to_string(&info).ok()?;
        std::fs::write(&info_path, json).ok()?;
        let _ = restrict_to_current_user(&info_path, false);

        let _guard = rt.enter();
        let listener = tokio::net::TcpListener::from_std(std_listener).ok()?;
        rt.spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = Vec::new();
                if tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    stream.read_to_end(&mut buf),
                )
                .await
                .is_ok()
                    && let Ok(env) = serde_json::from_slice::<IpcEnvelope>(&buf)
                    && env.token.as_deref() == Some(token.as_str())
                {
                    let _ = tx.send(env.action);
                    let _ = stream.write_all(b"OK").await;
                }
            }
        });
        Some(rx)
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = (rt, tx);
        None
    }
}

/// Register the currently running Termivex binary as the OS `ssh://` URL scheme handler.
pub fn register_ssh_url_handler() -> AppResult<String> {
    let exe = std::env::current_exe().map_err(|e| {
        AppError::InvalidInput(format!("Could not locate Termivex executable: {e}"))
    })?;
    let exe_str = exe.to_string_lossy().to_string();

    #[cfg(target_os = "linux")]
    {
        let apps_dir = directories::BaseDirs::new()
            .ok_or_else(|| AppError::InvalidInput("Could not locate XDG data directory".into()))?
            .data_local_dir()
            .join("applications");
        std::fs::create_dir_all(&apps_dir)?;
        let desktop_file = apps_dir.join("termivex-ssh.desktop");
        let desktop_contents = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Termivex SSH Handler\n\
             Exec=\"{exe_str}\" %u\n\
             Terminal=false\n\
             NoDisplay=true\n\
             MimeType=x-scheme-handler/ssh;\n"
        );
        std::fs::write(&desktop_file, desktop_contents)?;
        let _ = std::process::Command::new("xdg-mime")
            .args(["default", "termivex-ssh.desktop", "x-scheme-handler/ssh"])
            .status();
        Ok(format!(
            "Registered Termivex as Linux ssh:// URL handler ({}).",
            desktop_file.display()
        ))
    }

    #[cfg(target_os = "windows")]
    {
        let cmd_val = format!("\"{exe_str}\" \"%1\"");
        let steps: [&[&str]; 3] = [
            &[
                "add",
                r"HKCU\Software\Classes\ssh",
                "/ve",
                "/d",
                "URL:SSH Protocol",
                "/f",
            ],
            &[
                "add",
                r"HKCU\Software\Classes\ssh",
                "/v",
                "URL Protocol",
                "/d",
                "",
                "/f",
            ],
            &[
                "add",
                r"HKCU\Software\Classes\ssh\shell\open\command",
                "/ve",
                "/d",
                &cmd_val,
                "/f",
            ],
        ];
        for args in steps {
            let status = std::process::Command::new("reg")
                .args(args)
                .status()
                .map_err(|e| AppError::InvalidInput(format!("Failed to run reg.exe: {e}")))?;
            if !status.success() {
                return Err(AppError::InvalidInput(
                    "Windows Registry update for ssh:// handler failed".into(),
                ));
            }
        }
        Ok("Registered Termivex as Windows HKCU ssh:// URL handler.".into())
    }

    #[cfg(target_os = "macos")]
    {
        // Locate enclosing .app bundle if running from one
        let mut cur = exe.parent();
        let mut bundle: Option<PathBuf> = None;
        while let Some(p) = cur {
            if p.extension().and_then(|s| s.to_str()) == Some("app") {
                bundle = Some(p.to_path_buf());
                break;
            }
            cur = p.parent();
        }
        if let Some(app_bundle) = bundle {
            let _ = std::process::Command::new(
                "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister",
            )
            .args(["-f", &app_bundle.to_string_lossy()])
            .status();
            Ok(format!(
                "Registered Termivex bundle ({}) with macOS LaunchServices for ssh:// URLs.",
                app_bundle.display()
            ))
        } else {
            Ok("macOS ssh:// URL registration requires launching Termivex from Termivex.app (CFBundleURLTypes).".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ssh_uris_including_ipv6_and_rejects_malformed() {
        assert_eq!(
            parse_ssh_uri("ssh://ops@prod.example.com:2222").unwrap(),
            SshUriTarget {
                username: Some("ops".into()),
                host: "prod.example.com".into(),
                port: 2222,
            }
        );
        assert_eq!(
            parse_ssh_uri("ssh://10.0.0.5").unwrap(),
            SshUriTarget {
                username: None,
                host: "10.0.0.5".into(),
                port: 22,
            }
        );
        assert_eq!(
            parse_ssh_uri("ssh://root@[::1]:2200/").unwrap(),
            SshUriTarget {
                username: Some("root".into()),
                host: "::1".into(),
                port: 2200,
            }
        );
        assert!(parse_ssh_uri("http://example.com").is_err());
        assert!(parse_ssh_uri("ssh://user;rm@host").is_err());
        assert!(parse_ssh_uri("ssh://host:0").is_err());
    }

    #[test]
    fn parses_cli_subcommands_cleanly() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(parse_cli_args(&s(&[])).unwrap(), CliCommand::Gui);
        assert_eq!(
            parse_cli_args(&s(&["connect", "prod-api"])).unwrap(),
            CliCommand::Action(IpcAction::Connect {
                target: "prod-api".into()
            })
        );
        assert_eq!(
            parse_cli_args(&s(&["open", "--sftp", "staging"])).unwrap(),
            CliCommand::Action(IpcAction::OpenSftp {
                target: "staging".into()
            })
        );
        assert_eq!(
            parse_cli_args(&s(&["ssh://deploy@box.lan:2222"])).unwrap(),
            CliCommand::Action(IpcAction::OpenSshUri(SshUriTarget {
                username: Some("deploy".into()),
                host: "box.lan".into(),
                port: 2222,
            }))
        );
        assert_eq!(
            parse_cli_args(&s(&["register-ssh-handler"])).unwrap(),
            CliCommand::RegisterSshHandler
        );
    }
}
