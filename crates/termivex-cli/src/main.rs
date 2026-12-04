//! `tvx` — Lightweight CLI adapter for the Termivex AI Agent Broker.
//!
//! Talks to the running Termivex desktop app over the local user-only broker RPC socket
//! using `TERMIVEX_AGENT_TOKEN` (injected per agent session).

use std::io::Read;
use std::path::PathBuf;
use termivex_core::agent::{
    BrokerRequest, BrokerToolCall, ENV_AGENT_TOKEN, ENV_BROKER_ADDR, run_live_mcp_stdio_server,
    send_broker_request,
};

const USAGE: &str = "\
tvx — Termivex AI Agent Broker CLI

USAGE:
  tvx hosts                                           List agent-accessible hosts (metadata only)
  tvx check <host>                                    Test SSH login connectivity & latency
  tvx status <host>                                   Inspect CPU, RAM, disk, load, uptime & failed units
  tvx run <host> [--reason TXT] [--timeout N] -- CMD  Run a command on one host
  tvx run-many --hosts a,b [--reason TXT] -- CMD      Run a command across multiple hosts
  tvx read <host> <path> [--offset N] [--lines N]     Read remote file via SFTP (redacted)
  tvx propose-edit <host> <path> (--file F | --stdin) [--reason TXT]
                                                      Propose remote file edit with diff & backup
  tvx docker <host> <ps|logs|inspect|start|stop|restart> [container] [--tail N] [--reason TXT]
                                                      Inspect or manage remote Docker/Podman containers
  tvx audit [--limit N]                               Show this session's recent audited actions
  tvx mcp                                             Start stdio MCP server exposing Termivex Broker tools

OPTIONS:
  --json                 Force raw JSON output (default for structured tools)
  -h, --help             Show this help
  -V, --version          Show version

ENVIRONMENT:
  TERMIVEX_AGENT_TOKEN   Required per-session agent token minted by Termivex
  TERMIVEX_BROKER_ADDR   Optional override path to the local broker socket/endpoint
";

fn parse_tool_call(args: &[String]) -> Result<(BrokerToolCall, bool), String> {
    if args.is_empty() {
        return Err(USAGE.to_string());
    }

    let mut json_mode = false;
    let mut filtered: Vec<String> = Vec::with_capacity(args.len());
    let mut after_dd = false;
    for a in args {
        if a == "--" {
            after_dd = true;
            filtered.push(a.clone());
        } else if !after_dd && a == "--json" {
            json_mode = true;
        } else {
            filtered.push(a.clone());
        }
    }

    if filtered.is_empty() {
        return Err(USAGE.to_string());
    }

    let sub = filtered[0].as_str();
    let rest = &filtered[1..];

    let call = match sub {
        "hosts" | "list-hosts" => BrokerToolCall::ListHosts,
        "check" | "check-access" => {
            let host = rest
                .first()
                .ok_or_else(|| "Usage: tvx check <host>".to_string())?;
            BrokerToolCall::CheckAccess { host: host.clone() }
        }
        "status" | "host-status" => {
            let host = rest
                .first()
                .ok_or_else(|| "Usage: tvx status <host>".to_string())?;
            BrokerToolCall::HostStatus { host: host.clone() }
        }
        "run" => {
            let host = rest
                .first()
                .ok_or_else(|| {
                    "Usage: tvx run <host> [--reason TXT] [--timeout N] -- <cmd>".to_string()
                })?
                .clone();
            let mut reason: Option<String> = None;
            let mut timeout_secs: Option<u64> = None;
            let mut cmd_parts: Vec<String> = Vec::new();
            let mut i = 1;
            let mut literal = false;
            while i < rest.len() {
                if !literal && rest[i] == "--" {
                    literal = true;
                    i += 1;
                    continue;
                }
                if !literal && rest[i] == "--reason" {
                    reason = rest.get(i + 1).cloned();
                    i += 2;
                    continue;
                }
                if !literal && rest[i] == "--timeout" {
                    timeout_secs = rest.get(i + 1).and_then(|s| s.parse::<u64>().ok());
                    i += 2;
                    continue;
                }
                cmd_parts.push(rest[i].clone());
                i += 1;
            }
            let command = cmd_parts.join(" ").trim().to_string();
            if command.is_empty() {
                return Err("Missing command. Usage: tvx run <host> -- <command>".into());
            }
            BrokerToolCall::Run {
                host,
                command,
                reason,
                timeout_secs,
            }
        }
        "run-many" => {
            let mut hosts: Vec<String> = Vec::new();
            let mut reason: Option<String> = None;
            let mut timeout_secs: Option<u64> = None;
            let mut cmd_parts: Vec<String> = Vec::new();
            let mut i = 0;
            let mut literal = false;
            while i < rest.len() {
                if !literal && rest[i] == "--" {
                    literal = true;
                    i += 1;
                    continue;
                }
                if !literal && (rest[i] == "--hosts" || rest[i] == "-H") {
                    if let Some(val) = rest.get(i + 1) {
                        hosts.extend(
                            val.split(',')
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string),
                        );
                    }
                    i += 2;
                    continue;
                }
                if !literal && rest[i] == "--reason" {
                    reason = rest.get(i + 1).cloned();
                    i += 2;
                    continue;
                }
                if !literal && rest[i] == "--timeout" {
                    timeout_secs = rest.get(i + 1).and_then(|s| s.parse::<u64>().ok());
                    i += 2;
                    continue;
                }
                cmd_parts.push(rest[i].clone());
                i += 1;
            }
            let command = cmd_parts.join(" ").trim().to_string();
            if hosts.is_empty() || command.is_empty() {
                return Err("Usage: tvx run-many --hosts h1,h2 [--reason TXT] -- <command>".into());
            }
            BrokerToolCall::RunMany {
                hosts,
                command,
                reason,
                timeout_secs,
            }
        }
        "read" | "read-file" => {
            let host = rest
                .first()
                .ok_or_else(|| {
                    "Usage: tvx read <host> <path> [--offset N] [--lines N]".to_string()
                })?
                .clone();
            let path = rest
                .get(1)
                .ok_or_else(|| {
                    "Usage: tvx read <host> <path> [--offset N] [--lines N]".to_string()
                })?
                .clone();
            let mut offset_line = None;
            let mut max_lines = None;
            let mut i = 2;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--offset" => {
                        offset_line = rest.get(i + 1).and_then(|s| s.parse().ok());
                        i += 2;
                    }
                    "--lines" => {
                        max_lines = rest.get(i + 1).and_then(|s| s.parse().ok());
                        i += 2;
                    }
                    _ => i += 1,
                }
            }
            BrokerToolCall::ReadFile {
                host,
                path,
                offset_line,
                max_lines,
            }
        }
        "propose-edit" => {
            let host = rest
                .first()
                .ok_or_else(|| {
                    "Usage: tvx propose-edit <host> <path> (--file F | --stdin) [--reason TXT]"
                        .to_string()
                })?
                .clone();
            let path = rest
                .get(1)
                .ok_or_else(|| {
                    "Usage: tvx propose-edit <host> <path> (--file F | --stdin) [--reason TXT]"
                        .to_string()
                })?
                .clone();
            let mut from_file: Option<String> = None;
            let mut from_stdin = false;
            let mut reason: Option<String> = None;
            let mut i = 2;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--file" | "-f" => {
                        from_file = rest.get(i + 1).cloned();
                        i += 2;
                    }
                    "--stdin" => {
                        from_stdin = true;
                        i += 1;
                    }
                    "--reason" => {
                        reason = rest.get(i + 1).cloned();
                        i += 2;
                    }
                    _ => i += 1,
                }
            }
            let new_content = if let Some(fp) = from_file {
                std::fs::read_to_string(&fp)
                    .map_err(|e| format!("Failed reading local file '{fp}': {e}"))?
            } else if from_stdin {
                let mut buf = String::new();
                std::io::stdin()
                    .read_to_string(&mut buf)
                    .map_err(|e| format!("Failed reading stdin: {e}"))?;
                buf
            } else {
                return Err("propose-edit requires either --file <path> or --stdin".into());
            };
            BrokerToolCall::ProposeEdit {
                host,
                path,
                new_content,
                reason,
            }
        }
        "docker" => {
            let host = rest
                .first()
                .ok_or_else(|| {
                    "Usage: tvx docker <host> <ps|logs|inspect|start|stop|restart> [container]"
                        .to_string()
                })?
                .clone();
            let action = rest.get(1).cloned().unwrap_or_else(|| "ps".to_string());
            let mut container: Option<String> = None;
            let mut tail: Option<u32> = None;
            let mut reason: Option<String> = None;
            let mut i = 2;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--tail" => {
                        tail = rest.get(i + 1).and_then(|s| s.parse().ok());
                        i += 2;
                    }
                    "--reason" => {
                        reason = rest.get(i + 1).cloned();
                        i += 2;
                    }
                    other if !other.starts_with('-') && container.is_none() => {
                        container = Some(other.to_string());
                        i += 1;
                    }
                    _ => i += 1,
                }
            }
            BrokerToolCall::Docker {
                host,
                action,
                container,
                tail,
                reason,
            }
        }
        "audit" | "audit-tail" => {
            let mut limit = None;
            let mut i = 0;
            while i < rest.len() {
                if rest[i] == "--limit" {
                    limit = rest.get(i + 1).and_then(|s| s.parse().ok());
                    i += 2;
                } else {
                    i += 1;
                }
            }
            BrokerToolCall::AuditTail { limit }
        }
        other => {
            return Err(format!(
                "Unknown subcommand '{other}'. Run `tvx --help` for usage."
            ));
        }
    };

    Ok((call, json_mode))
}

/// `tvx` started as `ssh` / `scp` / `sftp` through the guard symlinks Termivex puts first on
/// a harness's `PATH`: refuse Vault hosts (agents must use the broker), otherwise exec the
/// real program with the original arguments. Never returns.
fn run_ssh_guard(program: &str, args: Vec<String>) -> ! {
    use termivex_core::agent::ssh_guard::{
        find_real_program, guarded_destinations, parse_ssh_g_output,
    };

    let Some(real) = find_real_program(program) else {
        eprintln!("{program}: command not found (Termivex guard could not locate the real binary)");
        std::process::exit(127);
    };

    let mut targets = guarded_destinations(program, &args);
    if !targets.is_empty() {
        // Resolve `~/.ssh/config` aliases, `Match` blocks and ProxyJump to real hostnames.
        if let Some(real_ssh) = find_real_program("ssh") {
            let probes: Vec<Vec<String>> = if program == "ssh" {
                vec![args.clone()]
            } else {
                targets.iter().map(|t| vec![t.clone()]).collect()
            };
            for probe in probes {
                if let Ok(out) = std::process::Command::new(&real_ssh)
                    .arg("-G")
                    .args(&probe)
                    .stdin(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .output()
                    && out.status.success()
                {
                    targets.extend(parse_ssh_g_output(&String::from_utf8_lossy(&out.stdout)));
                }
            }
        }
        targets.sort();
        targets.dedup();

        // Inside a guarded harness environment a missing token fails closed.
        let Some(token) = std::env::var(ENV_AGENT_TOKEN)
            .ok()
            .filter(|t| !t.trim().is_empty())
        else {
            eprintln!(
                "Termivex blocked direct `{program}`: no Termivex agent session. Use `tvx run <host> \"<command>\"`."
            );
            std::process::exit(255);
        };
        let endpoint = std::env::var(ENV_BROKER_ADDR)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from);
        let command = std::iter::once(program.to_string())
            .chain(args.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ");
        let verdict = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())
            .and_then(|rt| {
                rt.block_on(send_broker_request(
                    endpoint.as_deref(),
                    BrokerRequest {
                        token,
                        tool: BrokerToolCall::GuardDirectSsh {
                            program: program.to_string(),
                            command,
                            targets,
                        },
                    },
                ))
                .map_err(|e| e.to_string())
            });
        match verdict {
            Ok(resp) if resp.ok => {}
            Ok(resp) => {
                eprintln!(
                    "{}",
                    resp.error.unwrap_or_else(|| "Blocked by Termivex.".into())
                );
                std::process::exit(255);
            }
            Err(e) => {
                eprintln!("Termivex blocked direct `{program}`: broker unreachable ({e}).");
                std::process::exit(255);
            }
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = std::process::Command::new(&real)
            .arg0(program)
            .args(&args)
            .exec();
        eprintln!("{program}: {err}");
        std::process::exit(126);
    }
    #[cfg(not(unix))]
    {
        let status = std::process::Command::new(&real).args(&args).status();
        std::process::exit(status.ok().and_then(|s| s.code()).unwrap_or(126));
    }
}

fn main() {
    let invoked_as = std::env::args_os()
        .next()
        .map(PathBuf::from)
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
        .unwrap_or_default();
    if termivex_core::agent::ssh_guard::GUARDED_PROGRAMS.contains(&invoked_as.as_str()) {
        run_ssh_guard(&invoked_as, std::env::args().skip(1).collect());
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print!("{USAGE}");
        return;
    }
    if matches!(args[0].as_str(), "-V" | "--version" | "version") {
        println!("tvx {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    if args[0] == "mcp" {
        let token = match std::env::var(ENV_AGENT_TOKEN) {
            Ok(t) if !t.trim().is_empty() => t,
            _ => {
                eprintln!(
                    "Error: {ENV_AGENT_TOKEN} is not set. Run `tvx mcp` inside a Termivex Agent session."
                );
                std::process::exit(1);
            }
        };
        let endpoint = std::env::var(ENV_BROKER_ADDR)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from);
        if let Err(e) = run_live_mcp_stdio_server(token, endpoint) {
            eprintln!("MCP stdio server error: {e}");
            std::process::exit(1);
        }
        return;
    }

    let (tool, _json_mode) = match parse_tool_call(&args) {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("Error: {msg}");
            std::process::exit(2);
        }
    };

    let token = match std::env::var(ENV_AGENT_TOKEN) {
        Ok(t) if !t.trim().is_empty() => t,
        _ => {
            eprintln!(
                "Error: {ENV_AGENT_TOKEN} is not set. Run `tvx` inside a Termivex Agent session."
            );
            std::process::exit(1);
        }
    };
    let endpoint = std::env::var(ENV_BROKER_ADDR)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("Failed to start Tokio runtime");

    let res = rt.block_on(send_broker_request(
        endpoint.as_deref(),
        BrokerRequest { token, tool },
    ));

    match res {
        Ok(resp) => {
            if resp.ok {
                let val = resp.data.unwrap_or(serde_json::json!({}));
                println!(
                    "{}",
                    serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string())
                );
            } else {
                eprintln!(
                    "Broker denied/error: {}",
                    resp.error.unwrap_or_else(|| "Unknown error".into())
                );
                std::process::exit(1);
            }
        }
        Err(e) => {
            eprintln!("Error: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(list: &[&str]) -> Vec<String> {
        list.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn parses_all_broker_subcommands() {
        assert!(matches!(
            parse_tool_call(&s(&["hosts"])).unwrap().0,
            BrokerToolCall::ListHosts
        ));
        assert!(matches!(
            parse_tool_call(&s(&["check", "prod-api"])).unwrap().0,
            BrokerToolCall::CheckAccess { host } if host == "prod-api"
        ));
        assert!(matches!(
            parse_tool_call(&s(&["status", "prod-api"])).unwrap().0,
            BrokerToolCall::HostStatus { host } if host == "prod-api"
        ));
        assert!(matches!(
            parse_tool_call(&s(&["run", "staging", "--reason", "check load", "--", "uptime"])).unwrap().0,
            BrokerToolCall::Run { host, command, reason, .. }
            if host == "staging" && command == "uptime" && reason.as_deref() == Some("check load")
        ));
        assert!(matches!(
            parse_tool_call(&s(&["run-many", "--hosts", "web1,web2", "--", "df", "-h"])).unwrap().0,
            BrokerToolCall::RunMany { hosts, command, .. }
            if hosts == vec!["web1", "web2"] && command == "df -h"
        ));
        assert!(matches!(
            parse_tool_call(&s(&["read", "web1", "/etc/nginx/nginx.conf", "--offset", "10", "--lines", "50"])).unwrap().0,
            BrokerToolCall::ReadFile { host, path, offset_line: Some(10), max_lines: Some(50) }
            if host == "web1" && path == "/etc/nginx/nginx.conf"
        ));
        assert!(matches!(
            parse_tool_call(&s(&["docker", "web1", "logs", "api", "--tail", "80"])).unwrap().0,
            BrokerToolCall::Docker { host, action, container: Some(c), tail: Some(80), .. }
            if host == "web1" && action == "logs" && c == "api"
        ));
        assert!(matches!(
            parse_tool_call(&s(&["audit", "--limit", "15"])).unwrap().0,
            BrokerToolCall::AuditTail { limit: Some(15) }
        ));
    }
}
