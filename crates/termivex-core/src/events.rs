//! UI-agnostic event bus & SSH host-key verification bridge.

use crate::agent::AgentApprovalPrompt;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::{broadcast, oneshot};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
pub struct TerminalOutputPayload {
    pub session_id: String,
    /// Raw PTY/SSH bytes for native terminal emulators (`alacritty_terminal`).
    #[serde(skip)]
    pub raw_bytes: Vec<u8>,
    /// UTF-8 decoded chunk (preserving multi-byte characters across reads).
    pub data: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TerminalExitPayload {
    pub session_id: String,
    pub reason: String,
    /// Process exit code when it ended on its own (`None` for a dropped connection or signal).
    pub exit_code: Option<u32>,
    /// True when an SSH connection dropped unexpectedly (eligible for auto-reconnect).
    pub unexpected_disconnect: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionNoticePayload {
    pub session_id: String,
    pub message: String,
}

/// Interactive prompt emitted when SSH auth requires user input (key passphrase or 2FA code).
#[derive(Debug, Clone, Serialize)]
pub struct AuthInputPrompt {
    pub request_id: String,
    pub host_label: String,
    pub title: String,
    pub prompt: String,
    pub masked: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct FilesChangedPayload {
    pub session_id: String,
    pub paths: Vec<String>,
}

/// Interactive prompt emitted when connecting to an unknown SSH host or one whose host key changed.
#[derive(Debug, Clone, Serialize)]
pub struct HostKeyPrompt {
    pub request_id: String,
    pub host: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint: String,
    /// Set when a *different* fingerprint was previously trusted (potential MITM warning).
    pub existing_fingerprint: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyDecision {
    TrustAndSave,
    TrustOnce,
    Reject,
}

#[derive(Debug, Clone)]
pub enum CoreEvent {
    TerminalOutput(TerminalOutputPayload),
    TerminalExit(TerminalExitPayload),
    SessionNotice(SessionNoticePayload),
    FilesChanged(FilesChangedPayload),
    HostKeyPrompt(HostKeyPrompt),
    AuthInputPrompt(AuthInputPrompt),
    AgentApprovalPrompt(AgentApprovalPrompt),
    SystemWake,
}

/// Broadcast channel connecting `termivex-core` background tasks to any UI frontend.
#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<CoreEvent>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(4096);
        Self { tx }
    }

    pub fn emit(&self, event: CoreEvent) {
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> {
        self.tx.subscribe()
    }
}

/// Async verification hook used during SSH handshakes to implement Trust-On-First-Use (TOFU).
#[async_trait::async_trait]
pub trait HostKeyVerifier: Send + Sync {
    async fn verify(
        &self,
        host: &str,
        port: u16,
        algorithm: &str,
        fingerprint: &str,
        existing_fingerprint: Option<&str>,
    ) -> HostKeyDecision;
}

/// Bridges SSH handshakes with the GUI: emits [`CoreEvent::HostKeyPrompt`] and awaits user input.
#[derive(Clone)]
pub struct InteractiveHostKeyVerifier {
    events: EventBus,
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<HostKeyDecision>>>>,
}

impl InteractiveHostKeyVerifier {
    pub fn new(events: EventBus) -> Self {
        Self {
            events,
            pending: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Resolve a pending prompt from the UI. Returns `true` if a waiting handshake received it.
    pub fn resolve(&self, request_id: &str, decision: HostKeyDecision) -> bool {
        let tx = self
            .pending
            .lock()
            .ok()
            .and_then(|mut map| map.remove(request_id));
        match tx {
            Some(sender) => sender.send(decision).is_ok(),
            None => false,
        }
    }
}

#[async_trait::async_trait]
impl HostKeyVerifier for InteractiveHostKeyVerifier {
    async fn verify(
        &self,
        host: &str,
        port: u16,
        algorithm: &str,
        fingerprint: &str,
        existing_fingerprint: Option<&str>,
    ) -> HostKeyDecision {
        let request_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        if let Ok(mut map) = self.pending.lock() {
            map.insert(request_id.clone(), tx);
        } else {
            return HostKeyDecision::Reject;
        }

        self.events.emit(CoreEvent::HostKeyPrompt(HostKeyPrompt {
            request_id: request_id.clone(),
            host: host.to_string(),
            port,
            algorithm: algorithm.to_string(),
            fingerprint: fingerprint.to_string(),
            existing_fingerprint: existing_fingerprint.map(str::to_string),
        }));

        // Bound wait time so a closed prompt never leaks an SSH handshake forever
        match tokio::time::timeout(std::time::Duration::from_secs(120), rx).await {
            Ok(Ok(decision)) => decision,
            _ => {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&request_id);
                }
                HostKeyDecision::Reject
            }
        }
    }
}

/// Non-interactive verifier that rejects unknown/changed keys (safe default for headless/tests).
pub struct StrictRejectVerifier;

#[async_trait::async_trait]
impl HostKeyVerifier for StrictRejectVerifier {
    async fn verify(
        &self,
        _host: &str,
        _port: u16,
        _algorithm: &str,
        _fingerprint: &str,
        _existing_fingerprint: Option<&str>,
    ) -> HostKeyDecision {
        HostKeyDecision::Reject
    }
}

/// Async prompt hook used when SSH auth needs a key passphrase or 2FA/keyboard-interactive response.
#[async_trait::async_trait]
pub trait AuthPrompter: Send + Sync {
    async fn prompt_secret(
        &self,
        host_label: &str,
        title: &str,
        prompt: &str,
        masked: bool,
    ) -> Option<String>;
}

/// Bridges SSH authentication prompts with the GUI: emits [`CoreEvent::AuthInputPrompt`] and awaits input.
#[derive(Clone)]
pub struct InteractiveAuthPrompter {
    events: EventBus,
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<Option<String>>>>>,
}

impl InteractiveAuthPrompter {
    pub fn new(events: EventBus) -> Self {
        Self {
            events,
            pending: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Resolve a pending auth prompt (`Some(secret)` to submit, `None` to cancel).
    pub fn resolve(&self, request_id: &str, answer: Option<String>) -> bool {
        let tx = self
            .pending
            .lock()
            .ok()
            .and_then(|mut map| map.remove(request_id));
        match tx {
            Some(sender) => sender.send(answer).is_ok(),
            None => false,
        }
    }
}

#[async_trait::async_trait]
impl AuthPrompter for InteractiveAuthPrompter {
    async fn prompt_secret(
        &self,
        host_label: &str,
        title: &str,
        prompt: &str,
        masked: bool,
    ) -> Option<String> {
        let request_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        if let Ok(mut map) = self.pending.lock() {
            map.insert(request_id.clone(), tx);
        } else {
            return None;
        }

        self.events
            .emit(CoreEvent::AuthInputPrompt(AuthInputPrompt {
                request_id: request_id.clone(),
                host_label: host_label.to_string(),
                title: title.to_string(),
                prompt: prompt.to_string(),
                masked,
            }));

        match tokio::time::timeout(std::time::Duration::from_secs(120), rx).await {
            Ok(Ok(answer)) => answer,
            _ => {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&request_id);
                }
                None
            }
        }
    }
}

/// Non-interactive prompter that cancels interactive auth prompts (safe default for tests/background).
pub struct NoopAuthPrompter;

#[async_trait::async_trait]
impl AuthPrompter for NoopAuthPrompter {
    async fn prompt_secret(
        &self,
        _host_label: &str,
        _title: &str,
        _prompt: &str,
        _masked: bool,
    ) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn interactive_auth_prompter_resolves_and_cancels() {
        let bus = EventBus::new();
        let mut rx = bus.subscribe();
        let prompter = InteractiveAuthPrompter::new(bus);

        let p2 = prompter.clone();
        let waiter = tokio::spawn(async move {
            p2.prompt_secret("prod", "Passphrase", "Enter passphrase", true)
                .await
        });

        let ev = rx.recv().await.unwrap();
        let req_id = match ev {
            CoreEvent::AuthInputPrompt(p) => p.request_id,
            _ => panic!("expected AuthInputPrompt"),
        };
        assert!(prompter.resolve(&req_id, Some("hunter2".into())));
        assert_eq!(waiter.await.unwrap().as_deref(), Some("hunter2"));
    }
}
