use crate::db::{PortForwardRule, VaultDb};
use crate::error::{AppError, AppResult};
use crate::events::HostKeyVerifier;
use crate::ssh_manager::connect_and_authenticate;
use russh::Disconnect;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortForwardStatus {
    pub rule_id: String,
    pub active: bool,
    pub connections: usize,
    pub bytes_transferred: u64,
    pub error: Option<String>,
}

struct ActiveTunnel {
    stop_tx: watch::Sender<bool>,
    connections: Arc<AtomicUsize>,
    bytes_transferred: Arc<AtomicU64>,
    error: Arc<Mutex<Option<String>>>,
}

#[derive(Default)]
pub struct ForwardManager {
    tunnels: Arc<Mutex<HashMap<String, ActiveTunnel>>>,
}

impl ForwardManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn start_forward(
        &self,
        db: Arc<VaultDb>,
        verifier: Arc<dyn HostKeyVerifier>,
        rule_id: &str,
    ) -> AppResult<PortForwardStatus> {
        if self
            .tunnels
            .lock()
            .map_err(|_| AppError::Ssh("Forward mutex poisoned".into()))?
            .contains_key(rule_id)
        {
            return self.get_status(rule_id);
        }

        let rule = db
            .list_port_forwards()?
            .into_iter()
            .find(|r| r.id == rule_id)
            .ok_or_else(|| AppError::NotFound(format!("Port forward rule not found: {rule_id}")))?;

        let handle = Arc::new(connect_and_authenticate(db, verifier, &rule.host_id).await?);
        let (stop_tx, stop_rx) = watch::channel(false);
        let connections = Arc::new(AtomicUsize::new(0));
        let bytes_transferred = Arc::new(AtomicU64::new(0));
        let error = Arc::new(Mutex::new(None));

        match rule.forward_type.as_str() {
            "dynamic" => {
                self.spawn_socks5_forward(
                    rule.clone(),
                    handle,
                    stop_rx,
                    connections.clone(),
                    bytes_transferred.clone(),
                    error.clone(),
                )
                .await?;
            }
            "remote" => {
                self.spawn_remote_forward(
                    rule.clone(),
                    handle,
                    stop_rx,
                    connections.clone(),
                    bytes_transferred.clone(),
                    error.clone(),
                )
                .await?;
            }
            _ => {
                self.spawn_local_forward(
                    rule.clone(),
                    handle,
                    stop_rx,
                    connections.clone(),
                    bytes_transferred.clone(),
                    error.clone(),
                )
                .await?;
            }
        }

        if let Ok(mut guard) = self.tunnels.lock() {
            guard.insert(
                rule_id.to_string(),
                ActiveTunnel {
                    stop_tx,
                    connections: connections.clone(),
                    bytes_transferred: bytes_transferred.clone(),
                    error: error.clone(),
                },
            );
        }

        Ok(PortForwardStatus {
            rule_id: rule_id.to_string(),
            active: true,
            connections: connections.load(Ordering::Relaxed),
            bytes_transferred: bytes_transferred.load(Ordering::Relaxed),
            error: error.lock().ok().and_then(|g| g.clone()),
        })
    }

    async fn spawn_local_forward(
        &self,
        rule: PortForwardRule,
        handle: Arc<russh::client::Handle<crate::ssh_manager::ClientHandler>>,
        mut stop_rx: watch::Receiver<bool>,
        connections: Arc<AtomicUsize>,
        bytes_transferred: Arc<AtomicU64>,
        error: Arc<Mutex<Option<String>>>,
    ) -> AppResult<()> {
        let bind_addr = format!("{}:{}", rule.bind_address, rule.bind_port);
        let listener = TcpListener::bind(&bind_addr).await?;

        let target_host = if rule.target_address.trim().is_empty() {
            "127.0.0.1".to_string()
        } else {
            rule.target_address.trim().to_string()
        };
        let target_port = rule.target_port as u32;
        let tunnels_ref = self.tunnels.clone();
        let rule_id = rule.id.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = stop_rx.changed() => {
                        if *stop_rx.borrow() {
                            break;
                        }
                    }
                    accept_res = listener.accept() => {
                        match accept_res {
                            Ok((mut tcp_stream, peer_addr)) => {
                                let ssh_handle = handle.clone();
                                let dest_host = target_host.clone();
                                let conn_counter = connections.clone();
                                let byte_counter = bytes_transferred.clone();
                                conn_counter.fetch_add(1, Ordering::Relaxed);

                                tokio::spawn(async move {
                                    let orig_ip = peer_addr.ip().to_string();
                                    let orig_port = peer_addr.port() as u32;
                                    if let Ok(channel) = ssh_handle
                                        .channel_open_direct_tcpip(&dest_host, target_port, &orig_ip, orig_port)
                                        .await
                                    {
                                        let mut ssh_stream = channel.into_stream();
                                        if let Ok((a, b)) = tokio::io::copy_bidirectional(&mut tcp_stream, &mut ssh_stream).await {
                                            byte_counter.fetch_add(a + b, Ordering::Relaxed);
                                        }
                                    }
                                    conn_counter.fetch_sub(1, Ordering::Relaxed);
                                });
                            }
                            Err(e) => {
                                if let Ok(mut g) = error.lock() {
                                    *g = Some(format!("Accept error: {e}"));
                                }
                                break;
                            }
                        }
                    }
                }
            }

            let _ = handle
                .disconnect(
                    Disconnect::ByApplication,
                    "Local port forward stopped",
                    "en",
                )
                .await;
            if let Ok(mut g) = tunnels_ref.lock() {
                g.remove(&rule_id);
            }
        });

        Ok(())
    }

    async fn spawn_socks5_forward(
        &self,
        rule: PortForwardRule,
        handle: Arc<russh::client::Handle<crate::ssh_manager::ClientHandler>>,
        mut stop_rx: watch::Receiver<bool>,
        connections: Arc<AtomicUsize>,
        bytes_transferred: Arc<AtomicU64>,
        error: Arc<Mutex<Option<String>>>,
    ) -> AppResult<()> {
        let bind_addr = format!("{}:{}", rule.bind_address, rule.bind_port);
        let listener = TcpListener::bind(&bind_addr).await?;

        let tunnels_ref = self.tunnels.clone();
        let rule_id = rule.id.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = stop_rx.changed() => {
                        if *stop_rx.borrow() {
                            break;
                        }
                    }
                    accept_res = listener.accept() => {
                        match accept_res {
                            Ok((tcp_stream, peer_addr)) => {
                                let ssh_handle = handle.clone();
                                let conn_counter = connections.clone();
                                let byte_counter = bytes_transferred.clone();
                                conn_counter.fetch_add(1, Ordering::Relaxed);

                                tokio::spawn(async move {
                                    let _ = handle_socks5_connection(
                                        tcp_stream,
                                        peer_addr.ip().to_string(),
                                        peer_addr.port() as u32,
                                        ssh_handle,
                                        byte_counter,
                                    ).await;
                                    conn_counter.fetch_sub(1, Ordering::Relaxed);
                                });
                            }
                            Err(e) => {
                                if let Ok(mut g) = error.lock() {
                                    *g = Some(format!("SOCKS5 accept error: {e}"));
                                }
                                break;
                            }
                        }
                    }
                }
            }

            let _ = handle
                .disconnect(Disconnect::ByApplication, "SOCKS5 forward stopped", "en")
                .await;
            if let Ok(mut g) = tunnels_ref.lock() {
                g.remove(&rule_id);
            }
        });

        Ok(())
    }

    async fn spawn_remote_forward(
        &self,
        rule: PortForwardRule,
        handle: Arc<russh::client::Handle<crate::ssh_manager::ClientHandler>>,
        mut stop_rx: watch::Receiver<bool>,
        _connections: Arc<AtomicUsize>,
        _bytes_transferred: Arc<AtomicU64>,
        _error: Arc<Mutex<Option<String>>>,
    ) -> AppResult<()> {
        let bind_addr = rule.bind_address.clone();
        let bind_port = rule.bind_port as u32;

        handle
            .tcpip_forward(&bind_addr, bind_port)
            .await
            .map_err(|e| {
                AppError::Ssh(format!(
                    "Remote server rejected tcpip_forward on {bind_addr}:{bind_port}: {e}"
                ))
            })?;

        let tunnels_ref = self.tunnels.clone();
        let rule_id = rule.id.clone();

        tokio::spawn(async move {
            loop {
                if stop_rx.changed().await.is_err() || *stop_rx.borrow() {
                    break;
                }
            }
            let _ = handle.cancel_tcpip_forward(&bind_addr, bind_port).await;
            let _ = handle
                .disconnect(Disconnect::ByApplication, "Remote forward stopped", "en")
                .await;
            if let Ok(mut g) = tunnels_ref.lock() {
                g.remove(&rule_id);
            }
        });

        Ok(())
    }

    pub fn stop_forward(&self, rule_id: &str) -> AppResult<()> {
        if let Ok(mut g) = self.tunnels.lock()
            && let Some(tunnel) = g.remove(rule_id)
        {
            let _ = tunnel.stop_tx.send(true);
        }
        Ok(())
    }

    pub fn get_status(&self, rule_id: &str) -> AppResult<PortForwardStatus> {
        let guard = self
            .tunnels
            .lock()
            .map_err(|_| AppError::Ssh("Forward mutex poisoned".into()))?;
        if let Some(t) = guard.get(rule_id) {
            Ok(PortForwardStatus {
                rule_id: rule_id.to_string(),
                active: true,
                connections: t.connections.load(Ordering::Relaxed),
                bytes_transferred: t.bytes_transferred.load(Ordering::Relaxed),
                error: t.error.lock().ok().and_then(|g| g.clone()),
            })
        } else {
            Ok(PortForwardStatus {
                rule_id: rule_id.to_string(),
                active: false,
                connections: 0,
                bytes_transferred: 0,
                error: None,
            })
        }
    }

    pub fn list_statuses(&self) -> Vec<PortForwardStatus> {
        let Ok(guard) = self.tunnels.lock() else {
            return Vec::new();
        };
        guard
            .iter()
            .map(|(id, t)| PortForwardStatus {
                rule_id: id.clone(),
                active: true,
                connections: t.connections.load(Ordering::Relaxed),
                bytes_transferred: t.bytes_transferred.load(Ordering::Relaxed),
                error: t.error.lock().ok().and_then(|g| g.clone()),
            })
            .collect()
    }
}

async fn handle_socks5_connection(
    mut stream: TcpStream,
    orig_ip: String,
    orig_port: u32,
    ssh_handle: Arc<russh::client::Handle<crate::ssh_manager::ClientHandler>>,
    byte_counter: Arc<AtomicU64>,
) -> Result<(), std::io::Error> {
    let mut header = [0u8; 2];
    stream.read_exact(&mut header).await?;
    if header[0] != 0x05 {
        return Ok(());
    }
    let nmethods = header[1] as usize;
    let mut methods = vec![0u8; nmethods];
    stream.read_exact(&mut methods).await?;

    stream.write_all(&[0x05, 0x00]).await?;

    let mut req_head = [0u8; 4];
    stream.read_exact(&mut req_head).await?;
    if req_head[0] != 0x05 || req_head[1] != 0x01 {
        let _ = stream
            .write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
            .await;
        return Ok(());
    }

    let dest_host = match req_head[3] {
        0x01 => {
            let mut ip = [0u8; 4];
            stream.read_exact(&mut ip).await?;
            std::net::Ipv4Addr::from(ip).to_string()
        }
        0x03 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len).await?;
            let mut domain = vec![0u8; len[0] as usize];
            stream.read_exact(&mut domain).await?;
            String::from_utf8_lossy(&domain).to_string()
        }
        0x04 => {
            let mut ip = [0u8; 16];
            stream.read_exact(&mut ip).await?;
            std::net::Ipv6Addr::from(ip).to_string()
        }
        _ => {
            let _ = stream
                .write_all(&[0x05, 0x08, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await;
            return Ok(());
        }
    };

    let mut port_bytes = [0u8; 2];
    stream.read_exact(&mut port_bytes).await?;
    let dest_port = u16::from_be_bytes(port_bytes) as u32;

    match ssh_handle
        .channel_open_direct_tcpip(&dest_host, dest_port, &orig_ip, orig_port)
        .await
    {
        Ok(channel) => {
            stream
                .write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await?;
            let mut ssh_stream = channel.into_stream();
            if let Ok((a, b)) = tokio::io::copy_bidirectional(&mut stream, &mut ssh_stream).await {
                byte_counter.fetch_add(a + b, Ordering::Relaxed);
            }
        }
        Err(_) => {
            let _ = stream
                .write_all(&[0x05, 0x04, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await;
        }
    }

    Ok(())
}
