//! Local user-only RPC transport between the `tvx` CLI / MCP adapter and the running
//! Termivex Agent Broker (`0600` Unix domain socket on Linux/macOS; owner-only
//! authenticated loopback info file on Windows).

use crate::agent::broker::AgentBroker;
use crate::agent::protocol::{BrokerRequest, BrokerResponse};
use crate::error::{AppError, AppResult};
use crate::key_export::restrict_to_current_user;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const ENV_AGENT_TOKEN: &str = "TERMIVEX_AGENT_TOKEN";
pub const ENV_BROKER_ADDR: &str = "TERMIVEX_BROKER_ADDR";

const MAX_RPC_FRAME_BYTES: usize = 2 * 1024 * 1024;

#[cfg(unix)]
pub fn default_broker_endpoint() -> PathBuf {
    crate::default_app_data_dir().join("termivex-broker.sock")
}

#[cfg(windows)]
pub fn default_broker_endpoint() -> PathBuf {
    crate::default_app_data_dir().join("termivex-broker.json")
}

#[cfg(windows)]
#[derive(Serialize, Deserialize)]
struct WindowsBrokerInfo {
    port: u16,
    transport_secret: String,
}

#[derive(Serialize, Deserialize)]
struct RpcEnvelope {
    #[serde(default)]
    transport_secret: Option<String>,
    request: BrokerRequest,
}

/// Start the local Agent Broker RPC server on `endpoint` (or default app data path).
pub fn start_broker_rpc_server(
    rt: &tokio::runtime::Handle,
    broker: Arc<AgentBroker>,
    endpoint: Option<PathBuf>,
) -> AppResult<PathBuf> {
    let ep = endpoint.unwrap_or_else(default_broker_endpoint);
    if let Some(parent) = ep.parent() {
        std::fs::create_dir_all(parent)?;
    }

    #[cfg(unix)]
    {
        let _ = std::fs::remove_file(&ep);
        let _guard = rt.enter();
        let listener = tokio::net::UnixListener::bind(&ep)
            .map_err(|e| AppError::InvalidInput(format!("Failed binding broker socket: {e}")))?;
        restrict_to_current_user(&ep, false)?;

        rt.spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let broker = broker.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let read_res = tokio::time::timeout(
                        std::time::Duration::from_secs(10),
                        (&mut stream)
                            .take(MAX_RPC_FRAME_BYTES as u64)
                            .read_to_end(&mut buf),
                    )
                    .await;

                    let response = match read_res {
                        Ok(Ok(_)) => match serde_json::from_slice::<RpcEnvelope>(&buf) {
                            Ok(env) => broker.handle_request(env.request).await,
                            Err(e) => BrokerResponse::err(format!("Malformed RPC request: {e}")),
                        },
                        _ => BrokerResponse::err("Timed out reading broker RPC request."),
                    };

                    if let Ok(payload) = serde_json::to_vec(&response) {
                        let _ = stream.write_all(&payload).await;
                        let _ = stream.shutdown().await;
                    }
                });
            }
        });
        Ok(ep)
    }

    #[cfg(windows)]
    {
        let std_listener = std::net::TcpListener::bind("127.0.0.1:0")
            .map_err(|e| AppError::InvalidInput(format!("Failed binding broker loopback: {e}")))?;
        std_listener.set_nonblocking(true)?;
        let port = std_listener.local_addr()?.port();
        let secret_bytes: [u8; 32] = rand::random();
        let secret =
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, secret_bytes);
        let info = WindowsBrokerInfo {
            port,
            transport_secret: secret.clone(),
        };
        let encoded = serde_json::to_string(&info)
            .map_err(|e| AppError::InvalidInput(format!("Failed encoding broker info: {e}")))?;
        std::fs::write(&ep, encoded)?;
        restrict_to_current_user(&ep, false)?;

        let _guard = rt.enter();
        let listener = tokio::net::TcpListener::from_std(std_listener)?;
        rt.spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let broker = broker.clone();
                let expected = secret.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let read_res = tokio::time::timeout(
                        std::time::Duration::from_secs(10),
                        (&mut stream)
                            .take(MAX_RPC_FRAME_BYTES as u64)
                            .read_to_end(&mut buf),
                    )
                    .await;
                    let response = match read_res {
                        Ok(Ok(_)) => match serde_json::from_slice::<RpcEnvelope>(&buf) {
                            Ok(env)
                                if env.transport_secret.as_deref() == Some(expected.as_str()) =>
                            {
                                broker.handle_request(env.request).await
                            }
                            Ok(_) => BrokerResponse::err("Unauthorized broker transport secret."),
                            Err(e) => BrokerResponse::err(format!("Malformed RPC request: {e}")),
                        },
                        _ => BrokerResponse::err("Timed out reading broker RPC request."),
                    };
                    if let Ok(payload) = serde_json::to_vec(&response) {
                        let _ = stream.write_all(&payload).await;
                        let _ = stream.shutdown().await;
                    }
                });
            }
        });
        Ok(ep)
    }
}

/// Client helper used by `tvx` CLI and MCP adapters to invoke the running Agent Broker.
pub async fn send_broker_request(
    endpoint: Option<&Path>,
    request: BrokerRequest,
) -> AppResult<BrokerResponse> {
    let default_ep = default_broker_endpoint();
    let ep = endpoint.unwrap_or(&default_ep);

    #[cfg(unix)]
    {
        let mut stream = tokio::net::UnixStream::connect(ep).await.map_err(|e| {
            AppError::InvalidInput(format!(
                "Could not connect to Termivex Agent Broker at {}: {e}. Is Termivex running?",
                ep.display()
            ))
        })?;
        let payload = serde_json::to_vec(&RpcEnvelope {
            transport_secret: None,
            request,
        })
        .map_err(|e| AppError::InvalidInput(format!("Failed encoding broker request: {e}")))?;
        stream.write_all(&payload).await?;
        stream.shutdown().await?;

        let mut resp_buf = Vec::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(140),
            stream
                .take(MAX_RPC_FRAME_BYTES as u64)
                .read_to_end(&mut resp_buf),
        )
        .await
        .map_err(|_| AppError::InvalidInput("Broker RPC request timed out.".into()))??;

        serde_json::from_slice::<BrokerResponse>(&resp_buf)
            .map_err(|e| AppError::InvalidInput(format!("Invalid broker RPC response: {e}")))
    }

    #[cfg(windows)]
    {
        let raw = std::fs::read_to_string(ep).map_err(|e| {
            AppError::InvalidInput(format!(
                "Could not read Termivex Agent Broker endpoint at {}: {e}. Is Termivex running?",
                ep.display()
            ))
        })?;
        let info: WindowsBrokerInfo = serde_json::from_str(&raw)
            .map_err(|e| AppError::InvalidInput(format!("Invalid broker info file: {e}")))?;
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", info.port))
            .await
            .map_err(|e| {
                AppError::InvalidInput(format!(
                    "Could not connect to Termivex Agent Broker on 127.0.0.1:{}: {e}",
                    info.port
                ))
            })?;
        let payload = serde_json::to_vec(&RpcEnvelope {
            transport_secret: Some(info.transport_secret),
            request,
        })
        .map_err(|e| AppError::InvalidInput(format!("Failed encoding broker request: {e}")))?;
        stream.write_all(&payload).await?;
        stream.shutdown().await?;

        let mut resp_buf = Vec::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(140),
            stream
                .take(MAX_RPC_FRAME_BYTES as u64)
                .read_to_end(&mut resp_buf),
        )
        .await
        .map_err(|_| AppError::InvalidInput("Broker RPC request timed out.".into()))??;

        serde_json::from_slice::<BrokerResponse>(&resp_buf)
            .map_err(|e| AppError::InvalidInput(format!("Invalid broker RPC response: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::broker::{AgentApprover, AgentExecutor};
    use crate::agent::protocol::{AgentApprovalDecision, AgentApprovalPrompt, BrokerToolCall};
    use crate::db::{HostInput, VaultDb};
    use crate::ssh_manager::ExecOutput;
    use uuid::Uuid;

    struct DummyExec;
    #[async_trait::async_trait]
    impl AgentExecutor for DummyExec {
        async fn check_access(&self, _host_id: &str) -> AppResult<u64> {
            Ok(5)
        }
        async fn exec_command(
            &self,
            _host_id: &str,
            command: &str,
            _timeout: std::time::Duration,
        ) -> AppResult<ExecOutput> {
            Ok(ExecOutput {
                stdout: format!("ok:{command}"),
                stderr: String::new(),
                exit_code: Some(0),
            })
        }
        async fn read_remote_file(&self, _: &str, _: &str, _: usize) -> AppResult<String> {
            Ok("hello".into())
        }
        async fn write_remote_file_with_backup(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> AppResult<Option<String>> {
            Ok(None)
        }
    }

    struct DenyAllApprover;
    #[async_trait::async_trait]
    impl AgentApprover for DenyAllApprover {
        async fn request_approval(&self, _: AgentApprovalPrompt) -> AgentApprovalDecision {
            AgentApprovalDecision::Deny
        }
        fn cancel_all(&self) {}
    }

    #[tokio::test]
    async fn local_rpc_roundtrip_enforces_token_and_returns_visible_hosts() {
        let dir = std::env::temp_dir().join(format!("termivex-rpc-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Arc::new(VaultDb::open_for_tests(dir.join("vault.sqlite3")).unwrap());
        db.save_host(HostInput {
            id: None,
            label: "dev-box".into(),
            address: "10.0.0.2".into(),
            port: 22,
            username: "dev".into(),
            auth_method: "agent".into(),
            password: None,
            ssh_key_id: None,
            identity_file_path: None,
            jump_host_id: None,
            proxy_command: None,
            group_id: None,
            tags: vec!["dev".into()],
            startup_command: None,
            auto_reconnect: true,
            keepalive_interval_secs: None,
            multiplexer: None,
            multiplexer_session: None,
            status_bar_enabled: true,
            status_poll_secs: None,
            forward_agent: false,
            agent_access: "read-only".into(),
        })
        .unwrap();

        let broker = Arc::new(AgentBroker::new(
            db,
            Arc::new(DummyExec),
            Arc::new(DenyAllApprover),
        ));
        let (_sid, token) = broker.create_session("RPC Test");
        let ep = start_broker_rpc_server(
            &tokio::runtime::Handle::current(),
            broker.clone(),
            Some(dir.join("broker.sock")),
        )
        .unwrap();

        // Bad token rejected
        let bad = send_broker_request(
            Some(&ep),
            BrokerRequest {
                token: "wrong-token".into(),
                tool: BrokerToolCall::ListHosts,
            },
        )
        .await
        .unwrap();
        assert!(!bad.ok);

        // Valid token succeeds
        let good = send_broker_request(
            Some(&ep),
            BrokerRequest {
                token,
                tool: BrokerToolCall::ListHosts,
            },
        )
        .await
        .unwrap();
        assert!(good.ok);
        assert_eq!(good.data.unwrap()["hosts"][0]["alias"], "dev-box");

        let _ = std::fs::remove_dir_all(dir);
    }
}
