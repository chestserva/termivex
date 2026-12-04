//! Pure Docker & Podman CLI command builders, JSON parsers, and error classifiers.
//!
//! Operates over an existing SSH session's exec channel without installing any agent
//! on the remote server.

use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Single lightweight probe detecting whether `docker` or `podman` is installed.
pub const DETECT_CONTAINER_RUNTIME_CMD: &str = r#"sh -c 'if command -v docker >/dev/null 2>&1; then echo "RUNTIME=docker"; elif command -v podman >/dev/null 2>&1; then echo "RUNTIME=podman"; else echo "RUNTIME=none"; fi'"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContainerRuntime {
    Docker,
    Podman,
}

impl ContainerRuntime {
    pub fn binary(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Podman => "podman",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Docker => "Docker",
            Self::Podman => "Podman",
        }
    }

    pub fn list_containers_cmd(self) -> &'static str {
        match self {
            Self::Docker => "docker ps -a --format '{{json .}}'",
            Self::Podman => "podman ps -a --format json",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockerAction {
    Start,
    Stop,
    Restart,
}

impl DockerAction {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::Stop => "Stop",
            Self::Restart => "Restart",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerInfo {
    pub id: String,
    pub short_id: String,
    pub name: String,
    pub image: String,
    /// Lowercase normalized state: `"running"`, `"exited"`, `"paused"`, `"restarting"`, `"created"`, `"dead"`.
    pub state: String,
    pub status: String,
    pub ports: String,
    pub command: String,
}

impl ContainerInfo {
    pub fn is_running(&self) -> bool {
        self.state == "running"
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockerPanelError {
    NotInstalled,
    PermissionDenied {
        runtime: ContainerRuntime,
        detail: String,
    },
    DaemonNotRunning {
        runtime: ContainerRuntime,
        detail: String,
    },
    CommandFailed(String),
}

impl DockerPanelError {
    pub fn user_message(&self) -> String {
        match self {
            Self::NotInstalled => "Neither Docker nor Podman was found on this host.".into(),
            Self::PermissionDenied { runtime, .. } => format!(
                "Permission denied accessing {} socket. Add your user to the `docker` group (`sudo usermod -aG docker $USER` and re-login) or configure rootless {}.",
                runtime.display_name(),
                runtime.display_name()
            ),
            Self::DaemonNotRunning { runtime, .. } => format!(
                "{} daemon does not appear to be running. Start it on the host (e.g. `sudo systemctl start {}`).",
                runtime.display_name(),
                runtime.binary()
            ),
            Self::CommandFailed(msg) => msg.clone(),
        }
    }
}

/// Parse the output of `DETECT_CONTAINER_RUNTIME_CMD`.
pub fn parse_runtime_detection(stdout: &str) -> Option<ContainerRuntime> {
    for line in stdout.lines() {
        match line.trim() {
            "RUNTIME=docker" => return Some(ContainerRuntime::Docker),
            "RUNTIME=podman" => return Some(ContainerRuntime::Podman),
            "RUNTIME=none" => return None,
            _ => {}
        }
    }
    None
}

/// Strictly validate container IDs/names to prevent shell injection before building remote commands.
pub fn validate_container_id(id: &str) -> AppResult<&str> {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err(AppError::InvalidInput("Invalid container ID length".into()));
    }
    let first = trimmed.as_bytes()[0];
    if !first.is_ascii_alphanumeric() {
        return Err(AppError::InvalidInput(
            "Container ID must start with an alphanumeric character".into(),
        ));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        return Err(AppError::InvalidInput(
            "Container ID contains disallowed characters".into(),
        ));
    }
    Ok(trimmed)
}

pub fn build_action_cmd(
    runtime: ContainerRuntime,
    action: DockerAction,
    container_id: &str,
) -> AppResult<String> {
    let id = validate_container_id(container_id)?;
    Ok(format!("{} {} {}", runtime.binary(), action.verb(), id))
}

pub fn build_logs_cmd(
    runtime: ContainerRuntime,
    container_id: &str,
    tail: u32,
) -> AppResult<String> {
    let id = validate_container_id(container_id)?;
    let tail = tail.clamp(10, 2000);
    Ok(format!("{} logs -f --tail {tail} {id}", runtime.binary()))
}

pub fn build_exec_shell_cmd(runtime: ContainerRuntime, container_id: &str) -> AppResult<String> {
    let id = validate_container_id(container_id)?;
    Ok(format!(
        "{} exec -it {id} sh -c 'if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi'",
        runtime.binary()
    ))
}

/// Classify Docker/Podman stderr when a command exits non-zero.
pub fn classify_docker_error(runtime: ContainerRuntime, stderr: &str) -> DockerPanelError {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("permission denied")
        || lower.contains("got permission denied")
        || (lower.contains("docker.sock") && lower.contains("denied"))
    {
        return DockerPanelError::PermissionDenied {
            runtime,
            detail: stderr.trim().to_string(),
        };
    }
    if lower.contains("cannot connect to the docker daemon")
        || lower.contains("is the docker daemon running")
        || lower.contains("cannot connect to podman")
        || lower.contains("connection refused")
    {
        return DockerPanelError::DaemonNotRunning {
            runtime,
            detail: stderr.trim().to_string(),
        };
    }
    let detail = stderr.trim();
    DockerPanelError::CommandFailed(if detail.is_empty() {
        format!("{} command failed", runtime.display_name())
    } else {
        detail.chars().take(280).collect()
    })
}

/// Parse container list JSON from either:
/// - `docker ps -a --format '{{json .}}'` (NDJSON, one JSON object per line)
/// - `podman ps -a --format json` (JSON array)
/// - `podman ps -a --format '{{json .}}'` (NDJSON)
pub fn parse_containers_json(raw: &str) -> AppResult<Vec<ContainerInfo>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let values: Vec<Value> = if trimmed.starts_with('[') {
        serde_json::from_str::<Vec<Value>>(trimmed).map_err(|e| {
            AppError::InvalidInput(format!("Could not parse container JSON array: {e}"))
        })?
    } else {
        let mut items = Vec::new();
        for line in trimmed.lines() {
            let l = line.trim();
            if l.is_empty() {
                continue;
            }
            let val: Value = serde_json::from_str(l).map_err(|e| {
                AppError::InvalidInput(format!("Could not parse container NDJSON line: {e}"))
            })?;
            items.push(val);
        }
        items
    };

    let mut containers = Vec::with_capacity(values.len());
    for val in values {
        if let Some(info) = value_to_container(&val) {
            containers.push(info);
        }
    }

    // Running containers first, then alphabetical by name
    containers.sort_by(|a, b| {
        b.is_running()
            .cmp(&a.is_running())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(containers)
}

fn value_to_container(v: &Value) -> Option<ContainerInfo> {
    let obj = v.as_object()?;
    let id = get_str(obj, &["ID", "Id", "id"])?;
    if id.is_empty() {
        return None;
    }
    let short_id: String = id.chars().take(12).collect();
    let name = extract_names(obj).unwrap_or_else(|| short_id.clone());
    let image = get_str(obj, &["Image", "image"]).unwrap_or_default();
    let state = get_str(obj, &["State", "state"])
        .unwrap_or_else(|| "unknown".into())
        .to_ascii_lowercase();
    let status = get_str(obj, &["Status", "status"]).unwrap_or_else(|| state.clone());
    let ports = extract_ports(obj);
    let command = extract_command(obj);

    Some(ContainerInfo {
        id,
        short_id,
        name,
        image,
        state,
        status,
        ports,
        command,
    })
}

fn get_str(obj: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    for &k in keys {
        if let Some(s) = obj.get(k).and_then(Value::as_str) {
            return Some(s.trim().to_string());
        }
    }
    None
}

fn extract_names(obj: &serde_json::Map<String, Value>) -> Option<String> {
    let val = obj.get("Names").or_else(|| obj.get("names"))?;
    match val {
        Value::String(s) => {
            let clean = s.trim().trim_start_matches('/');
            if clean.is_empty() {
                None
            } else {
                Some(clean.to_string())
            }
        }
        Value::Array(arr) => {
            let names: Vec<String> = arr
                .iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().trim_start_matches('/').to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if names.is_empty() {
                None
            } else {
                Some(names.join(", "))
            }
        }
        _ => None,
    }
}

fn extract_ports(obj: &serde_json::Map<String, Value>) -> String {
    let Some(val) = obj.get("Ports").or_else(|| obj.get("ports")) else {
        return String::new();
    };
    match val {
        Value::String(s) => s.trim().to_string(),
        Value::Array(arr) => {
            let mut parts = Vec::new();
            for p in arr {
                if let Some(s) = p.as_str() {
                    if !s.trim().is_empty() {
                        parts.push(s.trim().to_string());
                    }
                } else if let Some(po) = p.as_object() {
                    let host_port = po
                        .get("host_port")
                        .or_else(|| po.get("hostPort"))
                        .and_then(Value::as_u64);
                    let cont_port = po
                        .get("container_port")
                        .or_else(|| po.get("containerPort"))
                        .and_then(Value::as_u64);
                    let proto = po.get("protocol").and_then(Value::as_str).unwrap_or("tcp");
                    if let Some(cp) = cont_port {
                        if let Some(hp) = host_port.filter(|&x| x > 0) {
                            parts.push(format!("{hp}->{cp}/{proto}"));
                        } else {
                            parts.push(format!("{cp}/{proto}"));
                        }
                    }
                }
            }
            parts.join(", ")
        }
        _ => String::new(),
    }
}

fn extract_command(obj: &serde_json::Map<String, Value>) -> String {
    let Some(val) = obj.get("Command").or_else(|| obj.get("command")) else {
        return String::new();
    };
    match val {
        Value::String(s) => s.trim().trim_matches('"').to_string(),
        Value::Array(arr) => arr
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

/// Strip ANSI CSI/OSC escape sequences from streamed container log lines for clean display.
pub fn strip_ansi_codes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for ch in chars.by_ref() {
                        if ('@'..='~').contains(&ch) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(ch) = chars.next() {
                        if ch == '\x07' {
                            break;
                        }
                        if ch == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
        } else if c != '\r' {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOCKER_NDJSON_FIXTURE: &str = r#"{"Command":"\"nginx -g 'daemon off;'\"","CreatedAt":"2026-01-10 08:12:00 +0000 UTC","ID":"a1b2c3d4e5f6","Image":"nginx:alpine","Names":"web-proxy","Ports":"0.0.0.0:80->80/tcp, 0.0.0.0:443->443/tcp","State":"running","Status":"Up 3 days"}
{"Command":"\"postgres\"","CreatedAt":"2026-01-08 04:00:00 +0000 UTC","ID":"998877665544","Image":"postgres:16","Names":"app-db","Ports":"5432/tcp","State":"exited","Status":"Exited (0) 2 hours ago"}
"#;

    const PODMAN_ARRAY_FIXTURE: &str = r#"[
  {
    "Id": "f0e1d2c3b4a59687766554433221100ffeeddccbbaa99887766554433221100a",
    "Names": ["redis-cache"],
    "Image": "docker.io/library/redis:7-alpine",
    "Command": ["redis-server", "--appendonly", "yes"],
    "State": "running",
    "Status": "Up 12 hours",
    "Ports": [{"host_port": 6379, "container_port": 6379, "protocol": "tcp"}]
  },
  {
    "Id": "11223344556677889900aabbccddeeff",
    "Names": ["worker-old"],
    "Image": "ghcr.io/org/worker:latest",
    "Command": ["./worker"],
    "State": "exited",
    "Status": "Exited (1) 5 days ago",
    "Ports": null
  }
]"#;

    #[test]
    fn parses_docker_ndjson_fixture() {
        let list = parse_containers_json(DOCKER_NDJSON_FIXTURE).unwrap();
        assert_eq!(list.len(), 2);
        // Running sorted first
        assert_eq!(list[0].name, "web-proxy");
        assert!(list[0].is_running());
        assert_eq!(list[0].image, "nginx:alpine");
        assert!(list[0].ports.contains("0.0.0.0:80->80/tcp"));

        assert_eq!(list[1].name, "app-db");
        assert!(!list[1].is_running());
        assert_eq!(list[1].state, "exited");
    }

    #[test]
    fn parses_podman_json_array_fixture() {
        let list = parse_containers_json(PODMAN_ARRAY_FIXTURE).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "redis-cache");
        assert_eq!(list[0].short_id, "f0e1d2c3b4a5");
        assert_eq!(list[0].ports, "6379->6379/tcp");
        assert_eq!(list[0].command, "redis-server --appendonly yes");
        assert!(list[0].is_running());

        assert_eq!(list[1].name, "worker-old");
        assert!(!list[1].is_running());
    }

    #[test]
    fn classifies_docker_permission_and_daemon_errors() {
        let perm = classify_docker_error(
            ContainerRuntime::Docker,
            "permission denied while trying to connect to the Docker daemon socket at unix:///var/run/docker.sock",
        );
        assert!(matches!(perm, DockerPanelError::PermissionDenied { .. }));
        assert!(perm.user_message().contains("usermod -aG docker"));

        let down = classify_docker_error(
            ContainerRuntime::Docker,
            "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?",
        );
        assert!(matches!(down, DockerPanelError::DaemonNotRunning { .. }));
    }

    #[test]
    fn validates_container_ids_against_shell_injection() {
        assert!(validate_container_id("a1b2c3d4e5f6").is_ok());
        assert!(validate_container_id("web_proxy-01.prod").is_ok());
        assert!(validate_container_id("abc; rm -rf /").is_err());
        assert!(validate_container_id("$(whoami)").is_err());
        assert!(validate_container_id("-flag").is_err());
        assert!(validate_container_id("").is_err());

        let cmd = build_exec_shell_cmd(ContainerRuntime::Podman, "a1b2c3d4").unwrap();
        assert!(cmd.starts_with("podman exec -it a1b2c3d4 "));
    }

    #[test]
    fn strips_ansi_escape_sequences_from_logs() {
        assert_eq!(
            strip_ansi_codes("\x1b[32mINFO\x1b[0m server started\r\n"),
            "INFO server started\n"
        );
    }
}
