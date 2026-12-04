//! Cross-platform SSH Agent discovery, authentication, forwarding bridge, and FIDO2 helpers.
//!
//! Supported agents:
//! - Unix (Linux / macOS): `SSH_AUTH_SOCK` + well-known 1Password / Bitwarden sockets.
//! - Windows: OpenSSH Agent named pipe (`\\.\pipe\openssh-ssh-agent`, also used by 1Password &
//!   Bitwarden) with automatic fallback to PuTTY Pageant.
//!
//! FIDO2 / Hardware Security Keys (`sk-ssh-ed25519@openssh.com`, `sk-ecdsa-sha2-nistp256@openssh.com`):
//! - Supported seamlessly when the hardware key is loaded into an SSH agent (`ssh-add -K`,
//!   `ssh-add ~/.ssh/id_ed25519_sk`, 1Password, Bitwarden). `russh 0.64.1` natively encodes the
//!   5-byte SK `flags + counter` signature trailer for agent signatures.
//! - Direct USB/CTAP2 signing of an on-disk `sk-*` private key file without an SSH agent is not
//!   implemented in `russh 0.64.1`; `looks_like_fido2_key_file` detects those files so Termivex
//!   can surface clear instructions instead of failing cryptically.

use crate::error::{AppError, AppResult};
use russh::client::Handle;
use russh::keys::HashAlg;
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::{AgentClient, AgentStream};
use russh::keys::ssh_key::Algorithm;
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub type DynamicAgentClient = AgentClient<Box<dyn AgentStream + Send + Unpin>>;
pub type DynamicAgentStream = Box<dyn AgentStream + Send + Unpin>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentKeyInfo {
    pub algorithm: String,
    pub fingerprint: String,
    pub comment: String,
    pub is_certificate: bool,
    pub is_hardware_key: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AgentStatus {
    pub available: bool,
    pub source_label: String,
    pub identities: Vec<AgentKeyInfo>,
    pub error: Option<String>,
}

/// Returns `true` for FIDO2 / security-key SSH algorithms (`sk-ssh-ed25519@openssh.com`,
/// `sk-ecdsa-sha2-nistp256@openssh.com`, and their `-cert-v01@openssh.com` variants).
pub fn is_fido2_key_algorithm(alg: &str) -> bool {
    let lower = alg.trim().to_ascii_lowercase();
    lower.starts_with("sk-ssh-ed25519") || lower.starts_with("sk-ecdsa-sha2-")
}

/// Detect whether raw key file contents (public or OpenSSH private key) appear to reference a
/// FIDO2 security key (`sk-ssh-ed25519@openssh.com` / `sk-ecdsa-sha2-nistp256@openssh.com`).
pub fn looks_like_fido2_key_file(raw_content: &str) -> bool {
    let trimmed = raw_content.trim();
    if trimmed.starts_with("sk-ssh-ed25519@openssh.com ")
        || trimmed.starts_with("sk-ecdsa-sha2-nistp256@openssh.com ")
    {
        return true;
    }
    // Check base64-decoded OpenSSH private key header for `sk-ssh-ed25519@openssh.com` / `sk-ecdsa-sha2-nistp256@openssh.com`
    if trimmed.contains("BEGIN OPENSSH PRIVATE KEY") {
        let b64: String = trimmed
            .lines()
            .filter(|l| !l.starts_with("-----"))
            .map(str::trim)
            .collect();
        if let Ok(decoded) = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64)
        {
            let text = String::from_utf8_lossy(&decoded);
            if text.contains("sk-ssh-ed25519@openssh.com")
                || text.contains("sk-ecdsa-sha2-nistp256@openssh.com")
            {
                return true;
            }
        }
    }
    false
}

/// User-facing guidance when a user attempts direct key-file auth with a FIDO2 hardware key.
pub const FIDO2_AGENT_GUIDANCE: &str = "FIDO2 hardware security keys (`sk-ssh-ed25519@openssh.com`) require an SSH agent in Termivex. Load your key into your system SSH agent (`ssh-add -K` or `ssh-add ~/.ssh/id_ed25519_sk`, or via 1Password/Bitwarden) and set Auth Method to SSH Agent.";

#[cfg(unix)]
fn candidate_unix_agent_sockets() -> Vec<(std::path::PathBuf, String)> {
    let mut candidates = Vec::new();
    if let Ok(sock) = std::env::var("SSH_AUTH_SOCK")
        && !sock.trim().is_empty()
    {
        let label = if sock.contains("1password") || sock.contains("2BUA8C4S2C") {
            "1Password SSH Agent (SSH_AUTH_SOCK)".into()
        } else if sock.contains("bitwarden") {
            "Bitwarden SSH Agent (SSH_AUTH_SOCK)".into()
        } else {
            "System SSH Agent (SSH_AUTH_SOCK)".into()
        };
        candidates.push((std::path::PathBuf::from(sock), label));
    }

    if let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) {
        let well_known = [
            (
                home.join(".1password/agent.sock"),
                "1Password SSH Agent".to_string(),
            ),
            (
                home.join("Library/Group Containers/2BUA8C4S2C.com.1password/t/agent.sock"),
                "1Password SSH Agent (macOS)".to_string(),
            ),
            (
                home.join(".bitwarden-ssh-agent.sock"),
                "Bitwarden SSH Agent".to_string(),
            ),
            (
                home.join(
                    "Library/Containers/com.bitwarden.desktop/Data/.bitwarden-ssh-agent.sock",
                ),
                "Bitwarden SSH Agent (macOS)".to_string(),
            ),
        ];
        for (path, label) in well_known {
            if path.exists() && !candidates.iter().any(|(p, _)| p == &path) {
                candidates.push((path, label));
            }
        }
    }
    candidates
}

/// Connect to the active system SSH agent, returning `(client, source_label)`.
pub async fn connect_system_agent() -> AppResult<(DynamicAgentClient, String)> {
    #[cfg(unix)]
    {
        let candidates = candidate_unix_agent_sockets();
        let mut last_err = None;
        for (path, label) in candidates {
            match tokio::time::timeout(Duration::from_secs(3), AgentClient::connect_uds(&path))
                .await
            {
                Ok(Ok(client)) => return Ok((client.dynamic(), label)),
                Ok(Err(e)) => last_err = Some(format!("{}: {e}", path.display())),
                Err(_) => last_err = Some(format!("{}: connection timed out", path.display())),
            }
        }
        Err(AppError::Ssh(match last_err {
            Some(detail) => format!("Could not connect to SSH agent ({detail})"),
            None => "No SSH agent detected (SSH_AUTH_SOCK is unset and no 1Password/Bitwarden agent socket found)".into(),
        }))
    }

    #[cfg(windows)]
    {
        const OPENSSH_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";
        if let Ok(Ok(client)) = tokio::time::timeout(
            Duration::from_secs(3),
            AgentClient::connect_named_pipe(OPENSSH_PIPE),
        )
        .await
        {
            return Ok((client.dynamic(), "OpenSSH Agent (Named Pipe)".into()));
        }

        if let Ok(Ok(client)) =
            tokio::time::timeout(Duration::from_secs(3), AgentClient::connect_pageant()).await
        {
            return Ok((client.dynamic(), "PuTTY Pageant".into()));
        }

        Err(AppError::Ssh(
            "No Windows SSH agent detected. Start the OpenSSH Authentication Agent service, 1Password/Bitwarden SSH agent, or Pageant.".into(),
        ))
    }

    #[cfg(not(any(unix, windows)))]
    {
        Err(AppError::Ssh(
            "SSH agent is not supported on this platform".into(),
        ))
    }
}

/// Open a raw bidirectional agent stream suitable for SSH Agent Forwarding (`ssh -A`).
pub async fn connect_system_agent_stream() -> AppResult<DynamicAgentStream> {
    let (client, _) = connect_system_agent().await?;
    Ok(client.into_inner())
}

fn identity_to_info(identity: &AgentIdentity) -> AgentKeyInfo {
    match identity {
        AgentIdentity::PublicKey { key, comment } => {
            let alg = key.algorithm().to_string();
            let fp = key.fingerprint(HashAlg::Sha256).to_string();
            let is_hw = is_fido2_key_algorithm(&alg);
            AgentKeyInfo {
                algorithm: alg,
                fingerprint: fp,
                comment: comment.clone(),
                is_certificate: false,
                is_hardware_key: is_hw,
            }
        }
        AgentIdentity::Certificate {
            certificate,
            comment,
        } => {
            let alg = certificate.algorithm().to_string();
            let fp = russh::keys::PublicKey::from(certificate.public_key().clone())
                .fingerprint(HashAlg::Sha256)
                .to_string();
            let is_hw = is_fido2_key_algorithm(&alg);
            AgentKeyInfo {
                algorithm: alg,
                fingerprint: fp,
                comment: comment.clone(),
                is_certificate: true,
                is_hardware_key: is_hw,
            }
        }
    }
}

/// Probe the local system SSH agent and list currently loaded identities (read-only).
pub async fn probe_agent_status() -> AgentStatus {
    match connect_system_agent().await {
        Ok((mut client, source_label)) => {
            match tokio::time::timeout(Duration::from_secs(4), client.request_identities()).await {
                Ok(Ok(ids)) => AgentStatus {
                    available: true,
                    source_label,
                    identities: ids.iter().map(identity_to_info).collect(),
                    error: None,
                },
                Ok(Err(e)) => AgentStatus {
                    available: true,
                    source_label,
                    identities: Vec::new(),
                    error: Some(format!("Agent connected, but listing keys failed: {e}")),
                },
                Err(_) => AgentStatus {
                    available: true,
                    source_label,
                    identities: Vec::new(),
                    error: Some("Timed out requesting identities from SSH agent".into()),
                },
            }
        }
        Err(e) => AgentStatus {
            available: false,
            source_label: "No SSH agent detected".into(),
            identities: Vec::new(),
            error: Some(e.to_string()),
        },
    }
}

/// Attempt public-key authentication against `handle` using all identities exposed by the local
/// SSH agent (including FIDO2 `sk-ssh-ed25519@openssh.com` keys and RSA SHA-256/512 keys).
pub async fn authenticate_with_agent<H: russh::client::Handler>(
    handle: &mut Handle<H>,
    username: &str,
) -> AppResult<bool> {
    let (mut agent, source_label) = connect_system_agent().await?;
    let identities = tokio::time::timeout(Duration::from_secs(5), agent.request_identities())
        .await
        .map_err(|_| AppError::Ssh("Timed out listing keys from SSH agent".into()))?
        .map_err(|e| AppError::Ssh(format!("SSH agent identity request failed: {e}")))?;

    if identities.is_empty() {
        return Err(AppError::Ssh(format!(
            "{source_label} is running but has 0 loaded keys. Add a key with `ssh-add` or unlock 1Password/Bitwarden."
        )));
    }

    let best_rsa_hash = handle
        .best_supported_rsa_hash()
        .await
        .ok()
        .flatten()
        .flatten();

    for identity in identities {
        let (pub_key, hash_alg) = match &identity {
            AgentIdentity::PublicKey { key, .. } => {
                let hash = match key.algorithm() {
                    Algorithm::Rsa { .. } => best_rsa_hash.or(Some(HashAlg::Sha512)),
                    _ => None,
                };
                (key.clone(), hash)
            }
            AgentIdentity::Certificate { certificate, .. } => {
                let pub_key = russh::keys::PublicKey::from(certificate.public_key().clone());
                let hash = match pub_key.algorithm() {
                    Algorithm::Rsa { .. } => best_rsa_hash.or(Some(HashAlg::Sha512)),
                    _ => None,
                };
                (pub_key, hash)
            }
        };

        // Allow generous timeout (30s) in case a FIDO2 hardware key waits for physical user touch
        // or 1Password/Bitwarden shows a biometric approval prompt.
        let auth_res = tokio::time::timeout(
            Duration::from_secs(30),
            handle.authenticate_publickey_with(username, pub_key, hash_alg, &mut agent),
        )
        .await;

        if let Ok(Ok(res)) = auth_res
            && res.success()
        {
            return Ok(true);
        }
    }

    Ok(false)
}

/// Bridge an accepted remote SSH agent-forwarding channel bidirectionally to a fresh local
/// SSH agent stream.
pub fn spawn_agent_forward_bridge(channel: russh::Channel<russh::client::Msg>) {
    tokio::spawn(async move {
        let Ok(mut local_agent) = connect_system_agent_stream().await else {
            let _ = channel.close().await;
            return;
        };
        let mut remote_stream = channel.into_stream();
        let _ = tokio::io::copy_bidirectional(&mut remote_stream, &mut local_agent).await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_fido2_algorithms_and_key_files() {
        assert!(is_fido2_key_algorithm("sk-ssh-ed25519@openssh.com"));
        assert!(is_fido2_key_algorithm("sk-ecdsa-sha2-nistp256@openssh.com"));
        assert!(is_fido2_key_algorithm(
            "sk-ssh-ed25519-cert-v01@openssh.com"
        ));
        assert!(!is_fido2_key_algorithm("ssh-ed25519"));
        assert!(!is_fido2_key_algorithm("ssh-rsa"));

        assert!(looks_like_fido2_key_file(
            "sk-ssh-ed25519@openssh.com AAAAGnNrLXNzaC1lZDI1NTE5QG9wZW5zc2guY29t user@yubikey"
        ));
        assert!(!looks_like_fido2_key_file(
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI... user@laptop"
        ));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unix_agent_client_reads_identities_from_mock_socket() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::UnixListener;
        use uuid::Uuid;

        let dir = std::env::temp_dir().join(format!("termivex-agent-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock_path = dir.join("agent.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();

        // Build a real Ed25519 public key blob to serve from our mock agent
        let generated =
            crate::crypto::generate_ssh_keypair("ed25519", "agent-test@termivex").unwrap();
        let pk: russh::keys::PublicKey = generated.public_key.parse().unwrap();
        let pk_blob = pk.to_bytes().unwrap();

        let srv = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut len_buf = [0u8; 4];
            stream.read_exact(&mut len_buf).await.unwrap();
            let req_len = u32::from_be_bytes(len_buf) as usize;
            let mut req_body = vec![0u8; req_len];
            stream.read_exact(&mut req_body).await.unwrap();
            assert_eq!(req_body[0], 11); // SSH_AGENTC_REQUEST_IDENTITIES

            // Build SSH_AGENT_IDENTITIES_ANSWER (type = 12, count = 1)
            let comment = b"yubikey-sim";
            let mut payload = Vec::new();
            payload.push(12u8);
            payload.extend_from_slice(&1u32.to_be_bytes());
            payload.extend_from_slice(&(pk_blob.len() as u32).to_be_bytes());
            payload.extend_from_slice(&pk_blob);
            payload.extend_from_slice(&(comment.len() as u32).to_be_bytes());
            payload.extend_from_slice(comment);

            let mut frame = Vec::new();
            frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            frame.extend_from_slice(&payload);
            stream.write_all(&frame).await.unwrap();
        });

        let mut client = AgentClient::connect_uds(&sock_path).await.unwrap();
        let ids = client.request_identities().await.unwrap();
        assert_eq!(ids.len(), 1);
        let info = identity_to_info(&ids[0]);
        assert_eq!(info.algorithm, "ssh-ed25519");
        assert_eq!(info.comment, "yubikey-sim");
        assert!(!info.is_hardware_key);
        assert!(info.fingerprint.starts_with("SHA256:"));

        srv.await.unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }
}
