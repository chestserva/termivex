use crate::crypto::{
    VaultCrypto, generate_ssh_keypair, inspect_private_key, load_or_create_vault_key,
};
use crate::error::{AppError, AppResult};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostGroup {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub color: String,
    pub created_at: String,
}

fn default_true() -> bool {
    true
}

fn default_agent_access() -> String {
    "none".to_string()
}

/// Encrypted local audit record for every AI Agent Broker tool call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentAuditRecord {
    pub id: String,
    pub session_id: String,
    pub session_label: String,
    pub tool: String,
    pub host_id: Option<String>,
    pub host_label: Option<String>,
    pub command_or_path: String,
    pub policy_decision: String,
    pub approval_outcome: Option<String>,
    pub risk_flags: Vec<String>,
    pub output_sha256: Option<String>,
    pub redacted_count: usize,
    pub exit_code: Option<i32>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomAgentRecord {
    pub id: String,
    pub name: String,
    pub binary_path: String,
    pub adapter: String, // "cli" | "mcp"
    pub context_file: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentChatThreadRecord {
    pub id: String,
    pub harness_id: String,
    pub title: String,
    pub resume_session_id: Option<String>,
    pub model: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub context_window: u64,
    pub messages_json: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct CustomAgentInput {
    pub name: String,
    pub binary_path: String,
    pub adapter: String,
    pub context_file: String,
}

#[derive(Debug, Clone)]
pub struct AgentAuditInput {
    pub session_id: String,
    pub session_label: String,
    pub tool: String,
    pub host_id: Option<String>,
    pub host_label: Option<String>,
    pub command_or_path: String,
    pub policy_decision: String,
    pub approval_outcome: Option<String>,
    pub risk_flags: Vec<String>,
    pub output_sha256: Option<String>,
    pub redacted_count: usize,
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostConfig {
    pub id: String,
    pub label: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub auth_method: String, // "password" | "key"
    pub password: Option<String>,
    pub ssh_key_id: Option<String>,
    #[serde(default)]
    pub identity_file_path: Option<String>,
    pub jump_host_id: Option<String>,
    #[serde(default)]
    pub proxy_command: Option<String>,
    pub group_id: Option<String>,
    pub tags: Vec<String>,
    pub startup_command: Option<String>,
    #[serde(default = "default_true")]
    pub auto_reconnect: bool,
    #[serde(default)]
    pub keepalive_interval_secs: Option<u16>,
    #[serde(default)]
    pub multiplexer: Option<String>, // None | Some("tmux") | Some("zellij")
    #[serde(default)]
    pub multiplexer_session: Option<String>,
    #[serde(default = "default_true")]
    pub status_bar_enabled: bool,
    #[serde(default)]
    pub status_poll_secs: Option<u32>,
    #[serde(default)]
    pub forward_agent: bool,
    #[serde(default = "default_agent_access")]
    pub agent_access: String,
    pub created_at: String,
    pub last_connected_at: Option<String>,
}

/// Safe host projection for UI lists — never carries plaintext passwords.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostSummary {
    pub id: String,
    pub label: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub auth_method: String,
    pub has_password: bool,
    pub ssh_key_id: Option<String>,
    #[serde(default)]
    pub identity_file_path: Option<String>,
    pub jump_host_id: Option<String>,
    #[serde(default)]
    pub proxy_command: Option<String>,
    pub group_id: Option<String>,
    pub tags: Vec<String>,
    pub startup_command: Option<String>,
    #[serde(default = "default_true")]
    pub auto_reconnect: bool,
    #[serde(default)]
    pub keepalive_interval_secs: Option<u16>,
    #[serde(default)]
    pub multiplexer: Option<String>,
    #[serde(default)]
    pub multiplexer_session: Option<String>,
    #[serde(default = "default_true")]
    pub status_bar_enabled: bool,
    #[serde(default)]
    pub status_poll_secs: Option<u32>,
    #[serde(default)]
    pub forward_agent: bool,
    #[serde(default = "default_agent_access")]
    pub agent_access: String,
    pub created_at: String,
    pub last_connected_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostInput {
    pub id: Option<String>,
    pub label: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub auth_method: String,
    pub password: Option<String>,
    pub ssh_key_id: Option<String>,
    #[serde(default)]
    pub identity_file_path: Option<String>,
    pub jump_host_id: Option<String>,
    #[serde(default)]
    pub proxy_command: Option<String>,
    pub group_id: Option<String>,
    pub tags: Vec<String>,
    pub startup_command: Option<String>,
    #[serde(default = "default_true")]
    pub auto_reconnect: bool,
    #[serde(default)]
    pub keepalive_interval_secs: Option<u16>,
    #[serde(default)]
    pub multiplexer: Option<String>,
    #[serde(default)]
    pub multiplexer_session: Option<String>,
    #[serde(default = "default_true")]
    pub status_bar_enabled: bool,
    #[serde(default)]
    pub status_poll_secs: Option<u32>,
    #[serde(default)]
    pub forward_agent: bool,
    #[serde(default = "default_agent_access")]
    pub agent_access: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshKeyRecord {
    pub id: String,
    pub label: String,
    pub algorithm: String,
    pub public_key: String,
    pub fingerprint: String,
    pub has_passphrase: bool,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct DecryptedSshKey {
    pub id: String,
    pub label: String,
    pub private_key_pem: String,
    pub passphrase: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortForwardRule {
    pub id: String,
    pub label: String,
    pub host_id: String,
    pub forward_type: String, // "local" | "remote" | "dynamic"
    pub bind_address: String,
    pub bind_port: u16,
    pub target_address: String,
    pub target_port: u16,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortForwardInput {
    pub id: Option<String>,
    pub label: String,
    pub host_id: String,
    pub forward_type: String,
    pub bind_address: String,
    pub bind_port: u16,
    pub target_address: String,
    pub target_port: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnippetRecord {
    pub id: String,
    pub label: String,
    pub command: String,
    pub category: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRecord {
    pub id: String,
    pub name: String,
    pub path: String,
    pub shell: String, // "powershell" | "cmd" | "wsl" | "system"
    pub created_at: String,
    pub last_opened_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectInput {
    pub id: Option<String>,
    pub name: String,
    pub path: String,
    pub shell: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KnownHostRecord {
    pub host: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint: String,
    pub first_seen_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostKeyLookup {
    Matched,
    Unknown,
    Mismatch { existing_fingerprint: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortableKey {
    pub id: String,
    pub label: String,
    pub algorithm: String,
    pub public_key: String,
    pub fingerprint: String,
    pub private_key_pem: String,
    pub passphrase: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VaultData {
    pub groups: Vec<HostGroup>,
    pub hosts: Vec<HostConfig>,
    pub ssh_keys: Vec<PortableKey>,
    pub port_forwards: Vec<PortForwardRule>,
    pub snippets: Vec<SnippetRecord>,
    pub projects: Vec<ProjectRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredSyncConfig {
    pub backend_type: String,
    pub config_json: String,
    pub secret_json: String,
    pub remember_passphrase: bool,
    pub last_synced_at: Option<String>,
    pub last_etag: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct TransferSummary {
    pub groups: usize,
    pub hosts: usize,
    pub ssh_keys: usize,
    pub port_forwards: usize,
    pub snippets: usize,
    pub projects: usize,
    pub skipped: usize,
}

pub struct VaultDb {
    db_path: PathBuf,
    conn: Mutex<Connection>,
    crypto: VaultCrypto,
}

impl VaultDb {
    pub fn db_path(&self) -> &std::path::Path {
        &self.db_path
    }
    /// Opens the production application vault, storing its 256-bit key in the OS Keyring
    /// (falling back to a user-only restricted keyfile when headless).
    pub fn open(db_path: PathBuf) -> AppResult<Self> {
        Self::open_internal(db_path, true)
    }

    /// Opens an isolated vault backed by a local restricted keyfile (never touches OS keyring).
    pub fn open_for_tests(db_path: PathBuf) -> AppResult<Self> {
        Self::open_internal(db_path, false)
    }

    fn open_internal(db_path: PathBuf, use_os_keyring: bool) -> AppResult<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let key = load_or_create_vault_key(&db_path, use_os_keyring)?;
        let conn = Connection::open(&db_path)?;
        let crypto = VaultCrypto::from_raw_key(key);

        let db = Self {
            db_path,
            conn: Mutex::new(conn),
            crypto,
        };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;

        conn.execute_batch(
            "
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS groups (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                icon TEXT NOT NULL DEFAULT 'server',
                color TEXT NOT NULL DEFAULT '#d97757',
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS ssh_keys (
                id TEXT PRIMARY KEY,
                label TEXT NOT NULL,
                algorithm TEXT NOT NULL,
                public_key TEXT NOT NULL,
                private_key_enc TEXT NOT NULL,
                passphrase_enc TEXT NOT NULL DEFAULT '',
                fingerprint TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS hosts (
                id TEXT PRIMARY KEY,
                label TEXT NOT NULL,
                address TEXT NOT NULL,
                port INTEGER NOT NULL DEFAULT 22,
                username TEXT NOT NULL DEFAULT 'root',
                auth_method TEXT NOT NULL DEFAULT 'password',
                password_enc TEXT NOT NULL DEFAULT '',
                ssh_key_id TEXT,
                identity_file_path TEXT,
                jump_host_id TEXT,
                proxy_command TEXT,
                group_id TEXT,
                tags_json TEXT NOT NULL DEFAULT '[]',
                startup_command TEXT,
                auto_reconnect INTEGER NOT NULL DEFAULT 1,
                keepalive_interval_secs INTEGER,
                multiplexer TEXT,
                multiplexer_session TEXT,
                status_bar_enabled INTEGER NOT NULL DEFAULT 1,
                status_poll_secs INTEGER,
                forward_agent INTEGER NOT NULL DEFAULT 0,
                agent_access TEXT NOT NULL DEFAULT 'none',
                created_at TEXT NOT NULL,
                last_connected_at TEXT
            );

            CREATE TABLE IF NOT EXISTS port_forwards (
                id TEXT PRIMARY KEY,
                label TEXT NOT NULL,
                host_id TEXT NOT NULL,
                forward_type TEXT NOT NULL DEFAULT 'local',
                bind_address TEXT NOT NULL DEFAULT '127.0.0.1',
                bind_port INTEGER NOT NULL,
                target_address TEXT NOT NULL DEFAULT '127.0.0.1',
                target_port INTEGER NOT NULL DEFAULT 80,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS snippets (
                id TEXT PRIMARY KEY,
                label TEXT NOT NULL,
                command TEXT NOT NULL,
                category TEXT NOT NULL DEFAULT 'General',
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS projects (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                path TEXT NOT NULL,
                shell TEXT NOT NULL DEFAULT 'system',
                created_at TEXT NOT NULL,
                last_opened_at TEXT
            );

            CREATE TABLE IF NOT EXISTS known_hosts (
                host TEXT NOT NULL,
                port INTEGER NOT NULL,
                algorithm TEXT NOT NULL,
                fingerprint TEXT NOT NULL,
                first_seen_at TEXT NOT NULL,
                PRIMARY KEY (host, port, algorithm)
            );

            CREATE TABLE IF NOT EXISTS sync_config (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                backend_type TEXT NOT NULL,
                config_json TEXT NOT NULL,
                secret_enc TEXT NOT NULL DEFAULT '',
                remember_passphrase INTEGER NOT NULL DEFAULT 0,
                last_synced_at TEXT,
                last_etag TEXT
            );

            CREATE TABLE IF NOT EXISTS sync_state (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                base_snapshot_enc TEXT NOT NULL DEFAULT '',
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS agent_audit_log (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                session_label TEXT NOT NULL,
                tool TEXT NOT NULL,
                host_id TEXT,
                host_label TEXT,
                command_or_path_enc TEXT NOT NULL DEFAULT '',
                policy_decision TEXT NOT NULL,
                approval_outcome TEXT,
                risk_flags_json TEXT NOT NULL DEFAULT '[]',
                output_sha256 TEXT,
                redacted_count INTEGER NOT NULL DEFAULT 0,
                exit_code INTEGER,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS custom_agents (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                binary_path TEXT NOT NULL,
                adapter TEXT NOT NULL DEFAULT 'cli',
                context_file TEXT NOT NULL DEFAULT 'AGENTS.md',
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS app_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS agent_chat_threads (
                id TEXT PRIMARY KEY,
                harness_id TEXT NOT NULL,
                title TEXT NOT NULL,
                resume_session_id TEXT,
                model TEXT,
                input_tokens INTEGER NOT NULL DEFAULT 0,
                output_tokens INTEGER NOT NULL DEFAULT 0,
                context_window INTEGER NOT NULL DEFAULT 0,
                messages_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            ",
        )?;

        // Idempotent forward migrations for existing vault databases (v0.3.0/v0.3.1 -> current)
        ensure_column(&conn, "hosts", "identity_file_path", "TEXT")?;
        ensure_column(&conn, "hosts", "proxy_command", "TEXT")?;
        ensure_column(
            &conn,
            "hosts",
            "auto_reconnect",
            "INTEGER NOT NULL DEFAULT 1",
        )?;
        ensure_column(&conn, "hosts", "keepalive_interval_secs", "INTEGER")?;
        ensure_column(&conn, "hosts", "multiplexer", "TEXT")?;
        ensure_column(&conn, "hosts", "multiplexer_session", "TEXT")?;
        ensure_column(
            &conn,
            "hosts",
            "status_bar_enabled",
            "INTEGER NOT NULL DEFAULT 1",
        )?;
        ensure_column(&conn, "hosts", "status_poll_secs", "INTEGER")?;
        ensure_column(
            &conn,
            "hosts",
            "forward_agent",
            "INTEGER NOT NULL DEFAULT 0",
        )?;
        ensure_column(
            &conn,
            "hosts",
            "agent_access",
            "TEXT NOT NULL DEFAULT 'none'",
        )?;

        let snippet_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM snippets", [], |r| r.get(0))?;
        if snippet_count == 0 {
            let now = Utc::now().to_rfc3339();
            let defaults = [
                (
                    "System Resource Overview",
                    "uname -a && uptime && df -h && free -m",
                    "Diagnostics",
                ),
                (
                    "Active Listening Ports",
                    "ss -tulpn || netstat -tulpn",
                    "Networking",
                ),
                (
                    "Docker Containers Status",
                    "docker ps --format 'table {{.Names}}\\t{{.Status}}\\t{{.Ports}}'",
                    "Docker",
                ),
                (
                    "Tail Systemd Journal",
                    "journalctl -xe -n 50 --no-pager",
                    "Logs",
                ),
            ];
            for (label, cmd, cat) in defaults {
                conn.execute(
                    "INSERT INTO snippets (id, label, command, category, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![Uuid::new_v4().to_string(), label, cmd, cat, &now],
                )?;
            }
        }

        Ok(())
    }

    // --- KNOWN HOSTS (SSH HOST KEY VERIFICATION / TOFU) ---
    pub fn check_known_host(
        &self,
        host: &str,
        port: u16,
        algorithm: &str,
        fingerprint: &str,
    ) -> AppResult<HostKeyLookup> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let host_norm = host.trim().to_lowercase();
        let existing: Option<String> = conn
            .query_row(
                "SELECT fingerprint FROM known_hosts WHERE host = ?1 AND port = ?2 AND algorithm = ?3",
                params![&host_norm, port, algorithm],
                |r| r.get(0),
            )
            .optional()?;
        match existing {
            None => Ok(HostKeyLookup::Unknown),
            Some(fp) if fp == fingerprint => Ok(HostKeyLookup::Matched),
            Some(fp) => Ok(HostKeyLookup::Mismatch {
                existing_fingerprint: fp,
            }),
        }
    }

    pub fn save_known_host(
        &self,
        host: &str,
        port: u16,
        algorithm: &str,
        fingerprint: &str,
    ) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let host_norm = host.trim().to_lowercase();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO known_hosts (host, port, algorithm, fingerprint, first_seen_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(host, port, algorithm) DO UPDATE SET
                fingerprint = excluded.fingerprint,
                first_seen_at = excluded.first_seen_at",
            params![&host_norm, port, algorithm, fingerprint, &now],
        )?;
        Ok(())
    }

    pub fn list_known_hosts(&self) -> AppResult<Vec<KnownHostRecord>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let mut stmt = conn.prepare(
            "SELECT host, port, algorithm, fingerprint, first_seen_at
             FROM known_hosts ORDER BY host ASC, port ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(KnownHostRecord {
                host: r.get(0)?,
                port: r.get(1)?,
                algorithm: r.get(2)?,
                fingerprint: r.get(3)?,
                first_seen_at: r.get(4)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn delete_known_host(&self, host: &str, port: u16, algorithm: &str) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "DELETE FROM known_hosts WHERE host = ?1 AND port = ?2 AND algorithm = ?3",
            params![host.trim().to_lowercase(), port, algorithm],
        )?;
        Ok(())
    }

    // --- GROUPS ---
    pub fn list_groups(&self) -> AppResult<Vec<HostGroup>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let mut stmt =
            conn.prepare("SELECT id, name, icon, color, created_at FROM groups ORDER BY name ASC")?;
        let rows = stmt.query_map([], |row| {
            Ok(HostGroup {
                id: row.get(0)?,
                name: row.get(1)?,
                icon: row.get(2)?,
                color: row.get(3)?,
                created_at: row.get(4)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn save_group(
        &self,
        id: Option<String>,
        name: String,
        icon: String,
        color: String,
    ) -> AppResult<HostGroup> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let gid = id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO groups (id, name, icon, color, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, icon = excluded.icon, color = excluded.color",
            params![&gid, &name, &icon, &color, &now],
        )?;
        Ok(HostGroup {
            id: gid,
            name,
            icon,
            color,
            created_at: now,
        })
    }

    pub fn find_group_by_name(&self, name: &str) -> AppResult<Option<HostGroup>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let found = conn
            .query_row(
                "SELECT id, name, icon, color, created_at FROM groups WHERE lower(name) = lower(?1) LIMIT 1",
                params![name.trim()],
                |row| {
                    Ok(HostGroup {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        icon: row.get(2)?,
                        color: row.get(3)?,
                        created_at: row.get(4)?,
                    })
                },
            )
            .optional()?;
        Ok(found)
    }

    pub fn delete_group(&self, id: &str) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "UPDATE hosts SET group_id = NULL WHERE group_id = ?1",
            params![id],
        )?;
        conn.execute("DELETE FROM groups WHERE id = ?1", params![id])?;
        Ok(())
    }

    // --- HOSTS ---
    /// Lists hosts without decrypting passwords (safe for UI display).
    pub fn list_host_summaries(&self) -> AppResult<Vec<HostSummary>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let mut stmt = conn.prepare(
            "SELECT id, label, address, port, username, auth_method, password_enc,
                    ssh_key_id, identity_file_path, jump_host_id, proxy_command, group_id,
                    tags_json, startup_command, auto_reconnect, keepalive_interval_secs,
                    multiplexer, multiplexer_session, status_bar_enabled, status_poll_secs,
                    forward_agent, agent_access, created_at, last_connected_at
             FROM hosts ORDER BY label COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let password_enc: String = row.get(6)?;
            let tags_json: String = row.get(12)?;
            let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
            let auto_reconnect: i64 = row.get::<_, Option<i64>>(14)?.unwrap_or(1);
            let status_bar_enabled: i64 = row.get::<_, Option<i64>>(18)?.unwrap_or(1);
            let forward_agent: i64 = row.get::<_, Option<i64>>(20)?.unwrap_or(0);
            let agent_access: String = row
                .get::<_, Option<String>>(21)?
                .unwrap_or_else(|| "none".into());
            Ok(HostSummary {
                id: row.get(0)?,
                label: row.get(1)?,
                address: row.get(2)?,
                port: row.get(3)?,
                username: row.get(4)?,
                auth_method: row.get(5)?,
                has_password: !password_enc.is_empty(),
                ssh_key_id: row.get(7)?,
                identity_file_path: row.get(8)?,
                jump_host_id: row.get(9)?,
                proxy_command: row.get(10)?,
                group_id: row.get(11)?,
                tags,
                startup_command: row.get(13)?,
                auto_reconnect: auto_reconnect != 0,
                keepalive_interval_secs: row.get(15)?,
                multiplexer: row.get(16)?,
                multiplexer_session: row.get(17)?,
                status_bar_enabled: status_bar_enabled != 0,
                status_poll_secs: row.get(19)?,
                forward_agent: forward_agent != 0,
                agent_access,
                created_at: row.get(22)?,
                last_connected_at: row.get(23)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn list_hosts(&self) -> AppResult<Vec<HostConfig>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let mut stmt = conn.prepare(
            "SELECT id, label, address, port, username, auth_method, password_enc,
                    ssh_key_id, identity_file_path, jump_host_id, proxy_command, group_id,
                    tags_json, startup_command, auto_reconnect, keepalive_interval_secs,
                    multiplexer, multiplexer_session, status_bar_enabled, status_poll_secs,
                    forward_agent, agent_access, created_at, last_connected_at
             FROM hosts ORDER BY label COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let password_enc: String = row.get(6)?;
            let tags_json: String = row.get(12)?;
            let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
            let auto_reconnect: i64 = row.get::<_, Option<i64>>(14)?.unwrap_or(1);
            let status_bar_enabled: i64 = row.get::<_, Option<i64>>(18)?.unwrap_or(1);
            let forward_agent: i64 = row.get::<_, Option<i64>>(20)?.unwrap_or(0);
            let agent_access: String = row
                .get::<_, Option<String>>(21)?
                .unwrap_or_else(|| "none".into());
            Ok((
                HostConfig {
                    id: row.get(0)?,
                    label: row.get(1)?,
                    address: row.get(2)?,
                    port: row.get(3)?,
                    username: row.get(4)?,
                    auth_method: row.get(5)?,
                    password: None,
                    ssh_key_id: row.get(7)?,
                    identity_file_path: row.get(8)?,
                    jump_host_id: row.get(9)?,
                    proxy_command: row.get(10)?,
                    group_id: row.get(11)?,
                    tags,
                    startup_command: row.get(13)?,
                    auto_reconnect: auto_reconnect != 0,
                    keepalive_interval_secs: row.get(15)?,
                    multiplexer: row.get(16)?,
                    multiplexer_session: row.get(17)?,
                    status_bar_enabled: status_bar_enabled != 0,
                    status_poll_secs: row.get(19)?,
                    forward_agent: forward_agent != 0,
                    agent_access,
                    created_at: row.get(22)?,
                    last_connected_at: row.get(23)?,
                },
                password_enc,
            ))
        })?;

        let mut out = Vec::new();
        for r in rows {
            let (mut host, password_enc) = r?;
            host.password = if password_enc.is_empty() {
                None
            } else {
                self.crypto.decrypt(&password_enc).ok()
            };
            out.push(host);
        }
        Ok(out)
    }

    /// Direct indexed single-row lookup (no full-table scan).
    pub fn get_host(&self, id: &str) -> AppResult<HostConfig> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let row = conn
            .query_row(
                "SELECT id, label, address, port, username, auth_method, password_enc,
                        ssh_key_id, identity_file_path, jump_host_id, proxy_command, group_id,
                        tags_json, startup_command, auto_reconnect, keepalive_interval_secs,
                        multiplexer, multiplexer_session, status_bar_enabled, status_poll_secs,
                        forward_agent, agent_access, created_at, last_connected_at
                 FROM hosts WHERE id = ?1",
                params![id],
                |row| {
                    let password_enc: String = row.get(6)?;
                    let tags_json: String = row.get(12)?;
                    let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
                    let auto_reconnect: i64 = row.get::<_, Option<i64>>(14)?.unwrap_or(1);
                    let status_bar_enabled: i64 = row.get::<_, Option<i64>>(18)?.unwrap_or(1);
                    let forward_agent: i64 = row.get::<_, Option<i64>>(20)?.unwrap_or(0);
                    let agent_access: String = row
                        .get::<_, Option<String>>(21)?
                        .unwrap_or_else(|| "none".into());
                    Ok((
                        HostConfig {
                            id: row.get(0)?,
                            label: row.get(1)?,
                            address: row.get(2)?,
                            port: row.get(3)?,
                            username: row.get(4)?,
                            auth_method: row.get(5)?,
                            password: None,
                            ssh_key_id: row.get(7)?,
                            identity_file_path: row.get(8)?,
                            jump_host_id: row.get(9)?,
                            proxy_command: row.get(10)?,
                            group_id: row.get(11)?,
                            tags,
                            startup_command: row.get(13)?,
                            auto_reconnect: auto_reconnect != 0,
                            keepalive_interval_secs: row.get(15)?,
                            multiplexer: row.get(16)?,
                            multiplexer_session: row.get(17)?,
                            status_bar_enabled: status_bar_enabled != 0,
                            status_poll_secs: row.get(19)?,
                            forward_agent: forward_agent != 0,
                            agent_access,
                            created_at: row.get(22)?,
                            last_connected_at: row.get(23)?,
                        },
                        password_enc,
                    ))
                },
            )
            .optional()?;

        let Some((mut host, password_enc)) = row else {
            return Err(AppError::NotFound(format!("Host {id} not found")));
        };

        host.password = if password_enc.is_empty() {
            None
        } else {
            self.crypto.decrypt(&password_enc).ok()
        };
        Ok(host)
    }

    pub fn save_host(&self, input: HostInput) -> AppResult<HostConfig> {
        if input.address.trim().is_empty() {
            return Err(AppError::InvalidInput(
                "Host address cannot be empty".into(),
            ));
        }
        let id = input.id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let now = Utc::now().to_rfc3339();
        let password_enc = match &input.password {
            Some(pw) if !pw.is_empty() => self.crypto.encrypt(pw)?,
            _ => String::new(),
        };
        let tags_json = serde_json::to_string(&input.tags).unwrap_or_else(|_| "[]".into());
        let auto_reconnect_int: i64 = if input.auto_reconnect { 1 } else { 0 };
        let keepalive = input.keepalive_interval_secs.map(|v| v.clamp(5, 300));
        let multiplexer = input
            .multiplexer
            .as_deref()
            .map(str::trim)
            .filter(|s| matches!(*s, "tmux" | "zellij"))
            .map(str::to_string);
        let multiplexer_session = input
            .multiplexer_session
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let status_bar_int: i64 = if input.status_bar_enabled { 1 } else { 0 };
        let status_poll_secs = input.status_poll_secs.map(|v| v.clamp(2, 60));
        let forward_agent_int: i64 = if input.forward_agent { 1 } else { 0 };
        let agent_access_level = crate::agent::AgentAccessLevel::parse(&input.agent_access)
            .effective_for_tags(&input.tags);
        let agent_access_str = agent_access_level.as_str();

        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "INSERT INTO hosts (
                id, label, address, port, username, auth_method, password_enc,
                ssh_key_id, identity_file_path, jump_host_id, proxy_command, group_id,
                tags_json, startup_command, auto_reconnect, keepalive_interval_secs,
                multiplexer, multiplexer_session, status_bar_enabled, status_poll_secs,
                forward_agent, agent_access, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)
            ON CONFLICT(id) DO UPDATE SET
                label = excluded.label,
                address = excluded.address,
                port = excluded.port,
                username = excluded.username,
                auth_method = excluded.auth_method,
                password_enc = CASE WHEN excluded.password_enc = '' THEN hosts.password_enc ELSE excluded.password_enc END,
                ssh_key_id = excluded.ssh_key_id,
                identity_file_path = excluded.identity_file_path,
                jump_host_id = excluded.jump_host_id,
                proxy_command = excluded.proxy_command,
                group_id = excluded.group_id,
                tags_json = excluded.tags_json,
                startup_command = excluded.startup_command,
                auto_reconnect = excluded.auto_reconnect,
                keepalive_interval_secs = excluded.keepalive_interval_secs,
                multiplexer = excluded.multiplexer,
                multiplexer_session = excluded.multiplexer_session,
                status_bar_enabled = excluded.status_bar_enabled,
                status_poll_secs = excluded.status_poll_secs,
                forward_agent = excluded.forward_agent,
                agent_access = excluded.agent_access",
            params![
                &id,
                input.label.trim(),
                input.address.trim(),
                input.port,
                input.username.trim(),
                &input.auth_method,
                &password_enc,
                &input.ssh_key_id,
                &input.identity_file_path,
                &input.jump_host_id,
                &input.proxy_command,
                &input.group_id,
                &tags_json,
                &input.startup_command,
                auto_reconnect_int,
                keepalive,
                &multiplexer,
                &multiplexer_session,
                status_bar_int,
                status_poll_secs,
                forward_agent_int,
                agent_access_str,
                &now
            ],
        )?;
        drop(conn);
        self.get_host(&id)
    }

    pub fn set_host_agent_access(
        &self,
        host_id: &str,
        level: crate::agent::AgentAccessLevel,
    ) -> AppResult<crate::agent::AgentAccessLevel> {
        let host = self.get_host(host_id)?;
        let effective = level.effective_for_tags(&host.tags);
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "UPDATE hosts SET agent_access = ?1 WHERE id = ?2",
            params![effective.as_str(), host_id],
        )?;
        Ok(effective)
    }

    pub fn set_hosts_agent_access_by_tag(
        &self,
        tag: &str,
        level: crate::agent::AgentAccessLevel,
    ) -> AppResult<usize> {
        let needle = tag.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Ok(0);
        }
        let hosts = self.list_host_summaries()?;
        let mut updated = 0usize;
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        for h in hosts {
            if h.tags
                .iter()
                .any(|t| t.trim().eq_ignore_ascii_case(&needle))
            {
                let effective = level.effective_for_tags(&h.tags);
                conn.execute(
                    "UPDATE hosts SET agent_access = ?1 WHERE id = ?2",
                    params![effective.as_str(), &h.id],
                )?;
                updated += 1;
            }
        }
        Ok(updated)
    }

    // --- AGENT AUDIT LOG (ENCRYPTED IN VAULT SQLITE) ---
    pub fn append_agent_audit(&self, entry: AgentAuditInput) -> AppResult<AgentAuditRecord> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let cmd_enc = self.crypto.encrypt(&entry.command_or_path)?;
        let risk_json = serde_json::to_string(&entry.risk_flags).unwrap_or_else(|_| "[]".into());
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "INSERT INTO agent_audit_log (
                id, session_id, session_label, tool, host_id, host_label,
                command_or_path_enc, policy_decision, approval_outcome, risk_flags_json,
                output_sha256, redacted_count, exit_code, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                &id,
                &entry.session_id,
                &entry.session_label,
                &entry.tool,
                &entry.host_id,
                &entry.host_label,
                &cmd_enc,
                &entry.policy_decision,
                &entry.approval_outcome,
                &risk_json,
                &entry.output_sha256,
                entry.redacted_count as i64,
                entry.exit_code,
                &now
            ],
        )?;
        Ok(AgentAuditRecord {
            id,
            session_id: entry.session_id,
            session_label: entry.session_label,
            tool: entry.tool,
            host_id: entry.host_id,
            host_label: entry.host_label,
            command_or_path: entry.command_or_path,
            policy_decision: entry.policy_decision,
            approval_outcome: entry.approval_outcome,
            risk_flags: entry.risk_flags,
            output_sha256: entry.output_sha256,
            redacted_count: entry.redacted_count,
            exit_code: entry.exit_code,
            created_at: now,
        })
    }

    pub fn list_agent_audit(
        &self,
        limit: usize,
        session_id: Option<&str>,
    ) -> AppResult<Vec<AgentAuditRecord>> {
        let lim = limit.clamp(1, 500) as i64;
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;

        let mut rows_raw: Vec<(AgentAuditRecord, String)> = Vec::new();
        if let Some(sid) = session_id {
            let mut stmt = conn.prepare(
                "SELECT id, session_id, session_label, tool, host_id, host_label,
                        command_or_path_enc, policy_decision, approval_outcome, risk_flags_json,
                        output_sha256, redacted_count, exit_code, created_at
                 FROM agent_audit_log WHERE session_id = ?1
                 ORDER BY created_at DESC LIMIT ?2",
            )?;
            let iter = stmt.query_map(params![sid, lim], map_audit_row)?;
            for r in iter {
                rows_raw.push(r?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, session_id, session_label, tool, host_id, host_label,
                        command_or_path_enc, policy_decision, approval_outcome, risk_flags_json,
                        output_sha256, redacted_count, exit_code, created_at
                 FROM agent_audit_log
                 ORDER BY created_at DESC LIMIT ?1",
            )?;
            let iter = stmt.query_map(params![lim], map_audit_row)?;
            for r in iter {
                rows_raw.push(r?);
            }
        }

        let mut out = Vec::with_capacity(rows_raw.len());
        for (mut rec, cmd_enc) in rows_raw {
            rec.command_or_path = if cmd_enc.is_empty() {
                String::new()
            } else {
                self.crypto.decrypt(&cmd_enc).unwrap_or_default()
            };
            out.push(rec);
        }
        Ok(out)
    }

    pub fn clear_agent_audit(&self) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute("DELETE FROM agent_audit_log", [])?;
        Ok(())
    }

    // --- CUSTOM CLI AGENTS ---
    pub fn list_custom_agents(&self) -> AppResult<Vec<CustomAgentRecord>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let mut stmt = conn.prepare(
            "SELECT id, name, binary_path, adapter, context_file, created_at
             FROM custom_agents ORDER BY name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(CustomAgentRecord {
                id: r.get(0)?,
                name: r.get(1)?,
                binary_path: r.get(2)?,
                adapter: r.get(3)?,
                context_file: r.get(4)?,
                created_at: r.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn save_custom_agent(&self, input: CustomAgentInput) -> AppResult<CustomAgentRecord> {
        let name = input.name.trim();
        let binary_path = input.binary_path.trim();
        if name.is_empty() || binary_path.is_empty() {
            return Err(AppError::InvalidInput(
                "Custom agent name and binary path are required.".into(),
            ));
        }
        let adapter = if input.adapter.eq_ignore_ascii_case("mcp") {
            "mcp".to_string()
        } else {
            "cli".to_string()
        };
        let context_file = {
            let cf = input.context_file.trim();
            if cf.is_empty() {
                "AGENTS.md".to_string()
            } else {
                cf.to_string()
            }
        };
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "INSERT INTO custom_agents (id, name, binary_path, adapter, context_file, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![&id, name, binary_path, &adapter, &context_file, &now],
        )?;
        Ok(CustomAgentRecord {
            id,
            name: name.to_string(),
            binary_path: binary_path.to_string(),
            adapter,
            context_file,
            created_at: now,
        })
    }

    pub fn delete_custom_agent(&self, id: &str) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute("DELETE FROM custom_agents WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn get_app_setting(&self, key: &str) -> AppResult<Option<String>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let val = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![key],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        Ok(val)
    }

    pub fn set_app_setting(&self, key: &str, value: &str) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn list_agent_chat_threads(&self) -> AppResult<Vec<AgentChatThreadRecord>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let mut stmt = conn.prepare(
            "SELECT id, harness_id, title, resume_session_id, model,
                    input_tokens, output_tokens, context_window, messages_json, updated_at
             FROM agent_chat_threads
             ORDER BY updated_at ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(AgentChatThreadRecord {
                    id: r.get(0)?,
                    harness_id: r.get(1)?,
                    title: r.get(2)?,
                    resume_session_id: r.get(3)?,
                    model: r.get(4)?,
                    input_tokens: r.get::<_, i64>(5)?.max(0) as u64,
                    output_tokens: r.get::<_, i64>(6)?.max(0) as u64,
                    context_window: r.get::<_, i64>(7)?.max(0) as u64,
                    messages_json: r.get(8)?,
                    updated_at: r.get(9)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn save_agent_chat_thread(&self, rec: &AgentChatThreadRecord) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "INSERT INTO agent_chat_threads (
                id, harness_id, title, resume_session_id, model,
                input_tokens, output_tokens, context_window, messages_json, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                harness_id = excluded.harness_id,
                title = excluded.title,
                resume_session_id = excluded.resume_session_id,
                model = excluded.model,
                input_tokens = excluded.input_tokens,
                output_tokens = excluded.output_tokens,
                context_window = excluded.context_window,
                messages_json = excluded.messages_json,
                updated_at = excluded.updated_at",
            params![
                rec.id,
                rec.harness_id,
                rec.title,
                rec.resume_session_id,
                rec.model,
                rec.input_tokens as i64,
                rec.output_tokens as i64,
                rec.context_window as i64,
                rec.messages_json,
                rec.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn delete_agent_chat_thread(&self, id: &str) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute("DELETE FROM agent_chat_threads WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn set_host_jump(&self, host_id: &str, jump_host_id: Option<&str>) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "UPDATE hosts SET jump_host_id = ?1 WHERE id = ?2",
            params![jump_host_id, host_id],
        )?;
        Ok(())
    }

    pub fn touch_host_connected(&self, id: &str) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE hosts SET last_connected_at = ?1 WHERE id = ?2",
            params![now, id],
        )?;
        Ok(())
    }

    pub fn delete_host(&self, id: &str) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute("DELETE FROM port_forwards WHERE host_id = ?1", params![id])?;
        conn.execute(
            "UPDATE hosts SET jump_host_id = NULL WHERE jump_host_id = ?1",
            params![id],
        )?;
        conn.execute("DELETE FROM hosts WHERE id = ?1", params![id])?;
        Ok(())
    }

    // --- SSH KEYS (KEYCHAIN) ---
    pub fn find_ssh_key_by_fingerprint(
        &self,
        fingerprint: &str,
    ) -> AppResult<Option<SshKeyRecord>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let found = conn
            .query_row(
                "SELECT id, label, algorithm, public_key, passphrase_enc, fingerprint, created_at
                 FROM ssh_keys WHERE fingerprint = ?1 LIMIT 1",
                params![fingerprint],
                |row| {
                    let pass_enc: String = row.get(4)?;
                    Ok(SshKeyRecord {
                        id: row.get(0)?,
                        label: row.get(1)?,
                        algorithm: row.get(2)?,
                        public_key: row.get(3)?,
                        fingerprint: row.get(5)?,
                        has_passphrase: !pass_enc.is_empty(),
                        created_at: row.get(6)?,
                    })
                },
            )
            .optional()?;
        Ok(found)
    }

    pub fn list_ssh_keys(&self) -> AppResult<Vec<SshKeyRecord>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let mut stmt = conn.prepare(
            "SELECT id, label, algorithm, public_key, passphrase_enc, fingerprint, created_at
             FROM ssh_keys ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let pass_enc: String = row.get(4)?;
            Ok(SshKeyRecord {
                id: row.get(0)?,
                label: row.get(1)?,
                algorithm: row.get(2)?,
                public_key: row.get(3)?,
                has_passphrase: !pass_enc.is_empty(),
                fingerprint: row.get(5)?,
                created_at: row.get(6)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn create_generated_ssh_key(
        &self,
        label: String,
        algorithm: String,
        comment: String,
    ) -> AppResult<SshKeyRecord> {
        let generated = generate_ssh_keypair(&algorithm, &comment)?;
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let priv_enc = self.crypto.encrypt(&generated.private_key_pem)?;

        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "INSERT INTO ssh_keys (id, label, algorithm, public_key, private_key_enc, passphrase_enc, fingerprint, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, '', ?6, ?7)",
            params![
                &id,
                label.trim(),
                &generated.algorithm,
                &generated.public_key,
                &priv_enc,
                &generated.fingerprint,
                &now
            ],
        )?;

        Ok(SshKeyRecord {
            id,
            label,
            algorithm: generated.algorithm,
            public_key: generated.public_key,
            fingerprint: generated.fingerprint,
            has_passphrase: false,
            created_at: now,
        })
    }

    pub fn import_ssh_key(
        &self,
        label: String,
        private_key_pem: String,
        passphrase: Option<String>,
    ) -> AppResult<SshKeyRecord> {
        let (algorithm, public_key, fingerprint) =
            inspect_private_key(&private_key_pem, passphrase.as_deref())?;
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let priv_enc = self.crypto.encrypt(private_key_pem.trim())?;
        let pass_enc = match &passphrase {
            Some(p) if !p.is_empty() => self.crypto.encrypt(p)?,
            _ => String::new(),
        };

        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "INSERT INTO ssh_keys (id, label, algorithm, public_key, private_key_enc, passphrase_enc, fingerprint, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                &id,
                label.trim(),
                &algorithm,
                &public_key,
                &priv_enc,
                &pass_enc,
                &fingerprint,
                &now
            ],
        )?;

        Ok(SshKeyRecord {
            id,
            label,
            algorithm,
            public_key,
            fingerprint,
            has_passphrase: !pass_enc.is_empty(),
            created_at: now,
        })
    }

    pub fn get_decrypted_ssh_key(&self, id: &str) -> AppResult<DecryptedSshKey> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let row: Option<(String, String, String)> = conn
            .query_row(
                "SELECT label, private_key_enc, passphrase_enc FROM ssh_keys WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;

        let (label, priv_enc, pass_enc) =
            row.ok_or_else(|| AppError::NotFound(format!("SSH Key {id} not found")))?;
        let private_key_pem = self.crypto.decrypt(&priv_enc)?;
        let passphrase = if pass_enc.is_empty() {
            None
        } else {
            Some(self.crypto.decrypt(&pass_enc)?)
        };

        Ok(DecryptedSshKey {
            id: id.to_string(),
            label,
            private_key_pem,
            passphrase,
        })
    }

    pub fn delete_ssh_key(&self, id: &str) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "UPDATE hosts SET ssh_key_id = NULL WHERE ssh_key_id = ?1",
            params![id],
        )?;
        conn.execute("DELETE FROM ssh_keys WHERE id = ?1", params![id])?;
        Ok(())
    }

    // --- PORT FORWARDS ---
    pub fn list_port_forwards(&self) -> AppResult<Vec<PortForwardRule>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let mut stmt = conn.prepare(
            "SELECT id, label, host_id, forward_type, bind_address, bind_port, target_address, target_port, created_at
             FROM port_forwards ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(PortForwardRule {
                id: row.get(0)?,
                label: row.get(1)?,
                host_id: row.get(2)?,
                forward_type: row.get(3)?,
                bind_address: row.get(4)?,
                bind_port: row.get(5)?,
                target_address: row.get(6)?,
                target_port: row.get(7)?,
                created_at: row.get(8)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn save_port_forward(&self, input: PortForwardInput) -> AppResult<PortForwardRule> {
        let id = input.id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let now = Utc::now().to_rfc3339();
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "INSERT INTO port_forwards (id, label, host_id, forward_type, bind_address, bind_port, target_address, target_port, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
                label = excluded.label,
                host_id = excluded.host_id,
                forward_type = excluded.forward_type,
                bind_address = excluded.bind_address,
                bind_port = excluded.bind_port,
                target_address = excluded.target_address,
                target_port = excluded.target_port",
            params![
                &id,
                input.label.trim(),
                &input.host_id,
                &input.forward_type,
                input.bind_address.trim(),
                input.bind_port,
                input.target_address.trim(),
                input.target_port,
                &now
            ],
        )?;
        Ok(PortForwardRule {
            id,
            label: input.label,
            host_id: input.host_id,
            forward_type: input.forward_type,
            bind_address: input.bind_address,
            bind_port: input.bind_port,
            target_address: input.target_address,
            target_port: input.target_port,
            created_at: now,
        })
    }

    pub fn delete_port_forward(&self, id: &str) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute("DELETE FROM port_forwards WHERE id = ?1", params![id])?;
        Ok(())
    }

    // --- SNIPPETS ---
    pub fn list_snippets(&self) -> AppResult<Vec<SnippetRecord>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let mut stmt = conn.prepare(
            "SELECT id, label, command, category, created_at FROM snippets ORDER BY label ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(SnippetRecord {
                id: row.get(0)?,
                label: row.get(1)?,
                command: row.get(2)?,
                category: row.get(3)?,
                created_at: row.get(4)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn save_snippet(
        &self,
        id: Option<String>,
        label: String,
        command: String,
        category: String,
    ) -> AppResult<SnippetRecord> {
        let sid = id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let now = Utc::now().to_rfc3339();
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "INSERT INTO snippets (id, label, command, category, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                label = excluded.label,
                command = excluded.command,
                category = excluded.category",
            params![&sid, label.trim(), command.trim(), category.trim(), &now],
        )?;
        Ok(SnippetRecord {
            id: sid,
            label,
            command,
            category,
            created_at: now,
        })
    }

    pub fn delete_snippet(&self, id: &str) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute("DELETE FROM snippets WHERE id = ?1", params![id])?;
        Ok(())
    }

    // --- PROJECTS ---
    pub fn list_projects(&self) -> AppResult<Vec<ProjectRecord>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let mut stmt = conn.prepare(
            "SELECT id, name, path, shell, created_at, last_opened_at FROM projects ORDER BY name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(ProjectRecord {
                id: row.get(0)?,
                name: row.get(1)?,
                path: row.get(2)?,
                shell: row.get(3)?,
                created_at: row.get(4)?,
                last_opened_at: row.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Direct indexed single-row lookup (no full-table scan).
    pub fn get_project(&self, id: &str) -> AppResult<ProjectRecord> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.query_row(
            "SELECT id, name, path, shell, created_at, last_opened_at FROM projects WHERE id = ?1",
            params![id],
            |row| {
                Ok(ProjectRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    path: row.get(2)?,
                    shell: row.get(3)?,
                    created_at: row.get(4)?,
                    last_opened_at: row.get(5)?,
                })
            },
        )
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("Project {id} not found")))
    }

    pub fn save_project(&self, input: ProjectInput) -> AppResult<ProjectRecord> {
        let name = input.name.trim();
        let path = input.path.trim();
        if name.is_empty() {
            return Err(AppError::InvalidInput(
                "Project name cannot be empty".into(),
            ));
        }
        if path.is_empty() {
            return Err(AppError::InvalidInput(
                "Project folder cannot be empty".into(),
            ));
        }
        let shell = match input.shell.as_str() {
            "powershell" | "cmd" | "wsl" | "system" => input.shell.as_str(),
            other => {
                return Err(AppError::InvalidInput(format!(
                    "Unsupported shell: {other}"
                )));
            }
        };
        if shell != "wsl" && !std::path::Path::new(path).is_dir() {
            return Err(AppError::InvalidInput(format!("Folder not found: {path}")));
        }

        let id = input.id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let now = Utc::now().to_rfc3339();
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "INSERT INTO projects (id, name, path, shell, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                path = excluded.path,
                shell = excluded.shell",
            params![&id, name, path, shell, &now],
        )?;
        drop(conn);
        self.get_project(&id)
    }

    pub fn touch_project_opened(&self, id: &str) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "UPDATE projects SET last_opened_at = ?1 WHERE id = ?2",
            params![Utc::now().to_rfc3339(), id],
        )?;
        Ok(())
    }

    pub fn delete_project(&self, id: &str) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute("DELETE FROM projects WHERE id = ?1", params![id])?;
        Ok(())
    }

    // --- WHOLE-VAULT BACKUP ---
    pub fn export_data(&self) -> AppResult<VaultData> {
        let mut ssh_keys = Vec::new();
        for key in self.list_ssh_keys()? {
            let secret = self.get_decrypted_ssh_key(&key.id)?;
            ssh_keys.push(PortableKey {
                id: key.id,
                label: key.label,
                algorithm: key.algorithm,
                public_key: key.public_key,
                fingerprint: key.fingerprint,
                private_key_pem: secret.private_key_pem,
                passphrase: secret.passphrase,
                created_at: key.created_at,
            });
        }
        Ok(VaultData {
            groups: self.list_groups()?,
            hosts: self.list_hosts()?,
            ssh_keys,
            port_forwards: self.list_port_forwards()?,
            snippets: self.list_snippets()?,
            projects: self.list_projects()?,
        })
    }

    pub fn import_data(&self, data: &VaultData) -> AppResult<TransferSummary> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let tx = conn.transaction()?;
        let mut summary = TransferSummary::default();

        let id_exists = |table: &str, id: &str| -> AppResult<bool> {
            let found: Option<i64> = tx
                .query_row(
                    &format!("SELECT 1 FROM {table} WHERE id = ?1"),
                    params![id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(found.is_some())
        };

        for g in &data.groups {
            if id_exists("groups", &g.id)? {
                summary.skipped += 1;
                continue;
            }
            tx.execute(
                "INSERT INTO groups (id, name, icon, color, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![g.id, g.name, g.icon, g.color, g.created_at],
            )?;
            summary.groups += 1;
        }

        let mut key_ids: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
        for k in &data.ssh_keys {
            let same_key: Option<String> = tx
                .query_row(
                    "SELECT id FROM ssh_keys WHERE id = ?1 OR fingerprint = ?2 LIMIT 1",
                    params![k.id, k.fingerprint],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(local_id) = same_key {
                key_ids.insert(&k.id, local_id);
                summary.skipped += 1;
                continue;
            }
            tx.execute(
                "INSERT INTO ssh_keys (id, label, algorithm, public_key, private_key_enc, passphrase_enc, fingerprint, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    k.id,
                    k.label,
                    k.algorithm,
                    k.public_key,
                    self.crypto.encrypt(&k.private_key_pem)?,
                    self.crypto.encrypt(k.passphrase.as_deref().unwrap_or(""))?,
                    k.fingerprint,
                    k.created_at
                ],
            )?;
            summary.ssh_keys += 1;
        }

        for h in &data.hosts {
            if id_exists("hosts", &h.id)? {
                summary.skipped += 1;
                continue;
            }
            let ssh_key_id = h
                .ssh_key_id
                .as_deref()
                .map(|id| key_ids.get(id).map(String::as_str).unwrap_or(id));
            tx.execute(
                "INSERT INTO hosts (
                    id, label, address, port, username, auth_method, password_enc, ssh_key_id,
                    identity_file_path, jump_host_id, proxy_command, group_id, tags_json,
                    startup_command, auto_reconnect, keepalive_interval_secs, multiplexer,
                    multiplexer_session, status_bar_enabled, status_poll_secs, forward_agent,
                    agent_access, created_at, last_connected_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24)",
                params![
                    h.id,
                    h.label,
                    h.address,
                    h.port,
                    h.username,
                    h.auth_method,
                    self.crypto.encrypt(h.password.as_deref().unwrap_or(""))?,
                    ssh_key_id,
                    h.identity_file_path,
                    h.jump_host_id,
                    h.proxy_command,
                    h.group_id,
                    serde_json::to_string(&h.tags).unwrap_or_else(|_| "[]".into()),
                    h.startup_command,
                    if h.auto_reconnect { 1i64 } else { 0i64 },
                    h.keepalive_interval_secs,
                    h.multiplexer,
                    h.multiplexer_session,
                    if h.status_bar_enabled { 1i64 } else { 0i64 },
                    h.status_poll_secs,
                    if h.forward_agent { 1i64 } else { 0i64 },
                    crate::agent::AgentAccessLevel::parse(&h.agent_access)
                        .effective_for_tags(&h.tags)
                        .as_str(),
                    h.created_at,
                    h.last_connected_at
                ],
            )?;
            summary.hosts += 1;
        }

        for f in &data.port_forwards {
            if id_exists("port_forwards", &f.id)? {
                summary.skipped += 1;
                continue;
            }
            tx.execute(
                "INSERT INTO port_forwards (id, label, host_id, forward_type, bind_address, bind_port, target_address, target_port, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    f.id,
                    f.label,
                    f.host_id,
                    f.forward_type,
                    f.bind_address,
                    f.bind_port,
                    f.target_address,
                    f.target_port,
                    f.created_at
                ],
            )?;
            summary.port_forwards += 1;
        }

        for s in &data.snippets {
            let same: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM snippets WHERE id = ?1 OR (label = ?2 AND command = ?3)",
                    params![s.id, s.label, s.command],
                    |r| r.get(0),
                )
                .optional()?;
            if same.is_some() {
                summary.skipped += 1;
                continue;
            }
            tx.execute(
                "INSERT INTO snippets (id, label, command, category, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![s.id, s.label, s.command, s.category, s.created_at],
            )?;
            summary.snippets += 1;
        }

        for p in &data.projects {
            if id_exists("projects", &p.id)? {
                summary.skipped += 1;
                continue;
            }
            tx.execute(
                "INSERT INTO projects (id, name, path, shell, created_at, last_opened_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![p.id, p.name, p.path, p.shell, p.created_at, p.last_opened_at],
            )?;
            summary.projects += 1;
        }

        tx.commit()?;
        Ok(summary)
    }

    // --- E2E ENCRYPTED SYNC LOCAL STATE & ATOMIC APPLY ---

    pub fn get_sync_config_raw(&self) -> AppResult<Option<StoredSyncConfig>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let row = conn
            .query_row(
                "SELECT backend_type, config_json, secret_enc, remember_passphrase, last_synced_at, last_etag
                 FROM sync_config WHERE id = 1",
                [],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)? != 0,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, Option<String>>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((
            backend_type,
            config_json,
            secret_enc,
            remember_passphrase,
            last_synced_at,
            last_etag,
        )) = row
        else {
            return Ok(None);
        };
        let secret_json = if secret_enc.is_empty() {
            String::new()
        } else {
            self.crypto.decrypt(&secret_enc)?
        };
        Ok(Some(StoredSyncConfig {
            backend_type,
            config_json,
            secret_json,
            remember_passphrase,
            last_synced_at,
            last_etag,
        }))
    }

    pub fn save_sync_config_raw(&self, cfg: &StoredSyncConfig) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let secret_enc = if cfg.secret_json.is_empty() {
            String::new()
        } else {
            self.crypto.encrypt(&cfg.secret_json)?
        };
        conn.execute(
            "INSERT INTO sync_config (id, backend_type, config_json, secret_enc, remember_passphrase, last_synced_at, last_etag)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
               backend_type = excluded.backend_type,
               config_json = excluded.config_json,
               secret_enc = excluded.secret_enc,
               remember_passphrase = excluded.remember_passphrase,
               last_synced_at = COALESCE(excluded.last_synced_at, sync_config.last_synced_at),
               last_etag = COALESCE(excluded.last_etag, sync_config.last_etag)",
            params![
                cfg.backend_type,
                cfg.config_json,
                secret_enc,
                if cfg.remember_passphrase { 1i64 } else { 0i64 },
                cfg.last_synced_at,
                cfg.last_etag
            ],
        )?;
        Ok(())
    }

    pub fn update_sync_metadata(
        &self,
        last_synced_at: &str,
        last_etag: Option<&str>,
    ) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "UPDATE sync_config SET last_synced_at = ?1, last_etag = ?2 WHERE id = 1",
            params![last_synced_at, last_etag],
        )?;
        Ok(())
    }

    pub fn clear_sync_config(&self) -> AppResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute("DELETE FROM sync_config", [])?;
        conn.execute("DELETE FROM sync_state", [])?;
        Ok(())
    }

    pub fn get_sync_base_snapshot(&self) -> AppResult<Option<VaultData>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let enc: Option<String> = conn
            .query_row(
                "SELECT base_snapshot_enc FROM sync_state WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let Some(enc) = enc.filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let raw_json = self.crypto.decrypt(&enc)?;
        let data: VaultData = serde_json::from_str(&raw_json)
            .map_err(|e| AppError::Crypto(format!("Corrupt local sync baseline snapshot: {e}")))?;
        Ok(Some(data))
    }

    pub fn save_sync_base_snapshot(&self, data: &VaultData) -> AppResult<()> {
        let json = serde_json::to_string(data)
            .map_err(|e| AppError::Crypto(format!("Could not serialize sync baseline: {e}")))?;
        let enc = self.crypto.encrypt(&json)?;
        let now = Utc::now().to_rfc3339();
        let conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        conn.execute(
            "INSERT INTO sync_state (id, base_snapshot_enc, updated_at)
             VALUES (1, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET
               base_snapshot_enc = excluded.base_snapshot_enc,
               updated_at = excluded.updated_at",
            params![enc, now],
        )?;
        Ok(())
    }

    /// Atomically replace the 6 synced vault collections with merged `VaultData`.
    /// Preserves `known_hosts`, `sync_config`, and `sync_state`.
    pub fn apply_synced_vault_data(&self, data: &VaultData) -> AppResult<()> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| AppError::Crypto("Database mutex poisoned".into()))?;
        let tx = conn.transaction()?;

        tx.execute("DELETE FROM port_forwards", [])?;
        tx.execute("DELETE FROM hosts", [])?;
        tx.execute("DELETE FROM ssh_keys", [])?;
        tx.execute("DELETE FROM groups", [])?;
        tx.execute("DELETE FROM snippets", [])?;
        tx.execute("DELETE FROM projects", [])?;

        for g in &data.groups {
            tx.execute(
                "INSERT INTO groups (id, name, icon, color, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![g.id, g.name, g.icon, g.color, g.created_at],
            )?;
        }

        for k in &data.ssh_keys {
            tx.execute(
                "INSERT INTO ssh_keys (id, label, algorithm, public_key, private_key_enc, passphrase_enc, fingerprint, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    k.id,
                    k.label,
                    k.algorithm,
                    k.public_key,
                    self.crypto.encrypt(&k.private_key_pem)?,
                    self.crypto.encrypt(k.passphrase.as_deref().unwrap_or(""))?,
                    k.fingerprint,
                    k.created_at
                ],
            )?;
        }

        for h in &data.hosts {
            tx.execute(
                "INSERT INTO hosts (
                    id, label, address, port, username, auth_method, password_enc, ssh_key_id,
                    identity_file_path, jump_host_id, proxy_command, group_id, tags_json,
                    startup_command, auto_reconnect, keepalive_interval_secs, multiplexer,
                    multiplexer_session, status_bar_enabled, status_poll_secs, forward_agent,
                    agent_access, created_at, last_connected_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24)",
                params![
                    h.id,
                    h.label,
                    h.address,
                    h.port,
                    h.username,
                    h.auth_method,
                    self.crypto.encrypt(h.password.as_deref().unwrap_or(""))?,
                    h.ssh_key_id,
                    h.identity_file_path,
                    h.jump_host_id,
                    h.proxy_command,
                    h.group_id,
                    serde_json::to_string(&h.tags).unwrap_or_else(|_| "[]".into()),
                    h.startup_command,
                    if h.auto_reconnect { 1i64 } else { 0i64 },
                    h.keepalive_interval_secs,
                    h.multiplexer,
                    h.multiplexer_session,
                    if h.status_bar_enabled { 1i64 } else { 0i64 },
                    h.status_poll_secs,
                    if h.forward_agent { 1i64 } else { 0i64 },
                    crate::agent::AgentAccessLevel::parse(&h.agent_access)
                        .effective_for_tags(&h.tags)
                        .as_str(),
                    h.created_at,
                    h.last_connected_at
                ],
            )?;
        }

        for f in &data.port_forwards {
            tx.execute(
                "INSERT INTO port_forwards (id, label, host_id, forward_type, bind_address, bind_port, target_address, target_port, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    f.id,
                    f.label,
                    f.host_id,
                    f.forward_type,
                    f.bind_address,
                    f.bind_port,
                    f.target_address,
                    f.target_port,
                    f.created_at
                ],
            )?;
        }

        for s in &data.snippets {
            tx.execute(
                "INSERT INTO snippets (id, label, command, category, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![s.id, s.label, s.command, s.category, s.created_at],
            )?;
        }

        for p in &data.projects {
            tx.execute(
                "INSERT INTO projects (id, name, path, shell, created_at, last_opened_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![p.id, p.name, p.path, p.shell, p.created_at, p.last_opened_at],
            )?;
        }

        tx.commit()?;
        Ok(())
    }
}

fn map_audit_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<(AgentAuditRecord, String)> {
    let cmd_enc: String = row.get(6)?;
    let risk_json: String = row.get(9)?;
    let risk_flags: Vec<String> = serde_json::from_str(&risk_json).unwrap_or_default();
    let redacted_count: i64 = row.get::<_, Option<i64>>(11)?.unwrap_or(0);
    Ok((
        AgentAuditRecord {
            id: row.get(0)?,
            session_id: row.get(1)?,
            session_label: row.get(2)?,
            tool: row.get(3)?,
            host_id: row.get(4)?,
            host_label: row.get(5)?,
            command_or_path: String::new(),
            policy_decision: row.get(7)?,
            approval_outcome: row.get(8)?,
            risk_flags,
            output_sha256: row.get(10)?,
            redacted_count: redacted_count.max(0) as usize,
            exit_code: row.get(12)?,
            created_at: row.get(13)?,
        },
        cmd_enc,
    ))
}

fn ensure_column(conn: &Connection, table: &str, column: &str, sql_type: &str) -> AppResult<()> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let existing: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    if !existing.iter().any(|c| c.eq_ignore_ascii_case(column)) {
        conn.execute(
            &format!("ALTER TABLE {table} ADD COLUMN {column} {sql_type}"),
            [],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db() -> (VaultDb, PathBuf) {
        let dir = std::env::temp_dir().join(format!("termivex-test-{}", Uuid::new_v4()));
        let db = VaultDb::open_for_tests(dir.join("vault.sqlite3")).expect("open db");
        (db, dir)
    }

    #[test]
    fn test_known_hosts_tofu_and_mismatch_detection() {
        let (db, dir) = temp_db();
        assert_eq!(
            db.check_known_host("example.com", 22, "ssh-ed25519", "SHA256:aaa")
                .unwrap(),
            HostKeyLookup::Unknown
        );
        db.save_known_host("EXAMPLE.COM", 22, "ssh-ed25519", "SHA256:aaa")
            .unwrap();
        assert_eq!(
            db.check_known_host("example.com", 22, "ssh-ed25519", "SHA256:aaa")
                .unwrap(),
            HostKeyLookup::Matched
        );
        assert_eq!(
            db.check_known_host("example.com", 22, "ssh-ed25519", "SHA256:bbb")
                .unwrap(),
            HostKeyLookup::Mismatch {
                existing_fingerprint: "SHA256:aaa".into()
            }
        );
        assert_eq!(db.list_known_hosts().unwrap().len(), 1);
        db.delete_known_host("example.com", 22, "ssh-ed25519")
            .unwrap();
        assert!(db.list_known_hosts().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn test_project_save_list_update_delete() {
        let (db, dir) = temp_db();
        let folder = dir.to_string_lossy().to_string();

        let saved = db
            .save_project(ProjectInput {
                id: None,
                name: "  termivex-dev ".into(),
                path: folder.clone(),
                shell: "powershell".into(),
            })
            .expect("save");
        assert_eq!(saved.name, "termivex-dev");
        assert_eq!(db.list_projects().unwrap().len(), 1);

        let renamed = db
            .save_project(ProjectInput {
                id: Some(saved.id.clone()),
                name: "renamed".into(),
                path: folder,
                shell: "cmd".into(),
            })
            .expect("update");
        assert_eq!(renamed.name, "renamed");
        assert_eq!(renamed.shell, "cmd");
        assert_eq!(renamed.created_at, saved.created_at);

        db.touch_project_opened(&saved.id).unwrap();
        assert!(db.get_project(&saved.id).unwrap().last_opened_at.is_some());

        db.delete_project(&saved.id).unwrap();
        assert!(db.list_projects().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn test_host_summary_hides_password_and_get_host_returns_it() {
        let (db, dir) = temp_db();
        let saved = db
            .save_host(HostInput {
                id: None,
                label: "prod".into(),
                address: "10.0.0.10".into(),
                port: 22,
                username: "ops".into(),
                auth_method: "password".into(),
                password: Some("s3cret".into()),
                ssh_key_id: None,
                identity_file_path: None,
                jump_host_id: None,
                proxy_command: None,
                group_id: None,
                tags: vec!["prod".into()],
                startup_command: None,
                auto_reconnect: true,
                keepalive_interval_secs: None,
                multiplexer: None,
                multiplexer_session: None,
                status_bar_enabled: true,
                status_poll_secs: None,
                forward_agent: false,
                agent_access: "none".into(),
            })
            .unwrap();
        let summaries = db.list_host_summaries().unwrap();
        assert_eq!(summaries.len(), 1);
        assert!(summaries[0].has_password);
        assert_eq!(
            db.get_host(&saved.id).unwrap().password.as_deref(),
            Some("s3cret")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn test_legacy_v031_schema_migrates_cleanly() {
        let dir = std::env::temp_dir().join(format!("termivex-mig-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("vault.sqlite3");

        // Create a v0.3.1 hosts table WITHOUT identity_file_path or proxy_command
        {
            let raw = Connection::open(&db_path).unwrap();
            raw.execute_batch(
                "CREATE TABLE hosts (
                    id TEXT PRIMARY KEY,
                    label TEXT NOT NULL,
                    address TEXT NOT NULL,
                    port INTEGER NOT NULL DEFAULT 22,
                    username TEXT NOT NULL DEFAULT 'root',
                    auth_method TEXT NOT NULL DEFAULT 'password',
                    password_enc TEXT NOT NULL DEFAULT '',
                    ssh_key_id TEXT,
                    jump_host_id TEXT,
                    group_id TEXT,
                    tags_json TEXT NOT NULL DEFAULT '[]',
                    startup_command TEXT,
                    created_at TEXT NOT NULL,
                    last_connected_at TEXT
                );
                INSERT INTO hosts (id, label, address, port, username, auth_method, created_at)
                VALUES ('legacy-1', 'Legacy Box', '192.168.1.50', 2222, 'admin', 'key', '2026-01-01T00:00:00Z');",
            )
            .unwrap();
        }

        let db = VaultDb::open_for_tests(db_path).expect("migrate legacy db");
        let host = db.get_host("legacy-1").expect("read legacy host");
        assert_eq!(host.label, "Legacy Box");
        assert_eq!(host.port, 2222);
        assert_eq!(host.identity_file_path, None);
        assert_eq!(host.proxy_command, None);
        assert!(host.auto_reconnect);
        assert_eq!(host.keepalive_interval_secs, None);
        assert_eq!(host.multiplexer, None);

        // New fields work after migration
        let updated = db
            .save_host(HostInput {
                id: Some("legacy-1".into()),
                label: "Legacy Box".into(),
                address: "192.168.1.50".into(),
                port: 2222,
                username: "admin".into(),
                auth_method: "key".into(),
                password: None,
                ssh_key_id: None,
                identity_file_path: Some("~/.ssh/id_ed25519".into()),
                jump_host_id: None,
                proxy_command: Some("cloudflared access ssh --hostname %h".into()),
                group_id: None,
                tags: vec![],
                startup_command: None,
                auto_reconnect: true,
                keepalive_interval_secs: Some(20),
                multiplexer: Some("tmux".into()),
                multiplexer_session: Some("work".into()),
                status_bar_enabled: false,
                status_poll_secs: Some(5),
                forward_agent: false,
                agent_access: "read-only".into(),
            })
            .unwrap();
        assert_eq!(
            updated.identity_file_path.as_deref(),
            Some("~/.ssh/id_ed25519")
        );
        assert_eq!(
            updated.proxy_command.as_deref(),
            Some("cloudflared access ssh --hostname %h")
        );
        assert_eq!(updated.keepalive_interval_secs, Some(20));
        assert_eq!(updated.multiplexer.as_deref(), Some("tmux"));
        assert_eq!(updated.multiplexer_session.as_deref(), Some("work"));

        // Local sync_config & sync_state tables also migrate cleanly on legacy DBs
        assert!(db.get_sync_config_raw().unwrap().is_none());
        assert!(db.get_sync_base_snapshot().unwrap().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn test_legacy_vault_data_json_loads_without_new_host_fields() {
        let legacy_json = r#"{
            "groups": [],
            "hosts": [{
                "id": "h1",
                "label": "Old Backup Host",
                "address": "10.0.0.5",
                "port": 22,
                "username": "ubuntu",
                "auth_method": "password",
                "password": null,
                "ssh_key_id": null,
                "jump_host_id": null,
                "group_id": null,
                "tags": ["legacy"],
                "startup_command": null,
                "created_at": "2026-01-01T00:00:00Z",
                "last_connected_at": null
            }],
            "ssh_keys": [],
            "port_forwards": [],
            "snippets": [],
            "projects": []
        }"#;
        let data: VaultData = serde_json::from_str(legacy_json).expect("deserialize legacy JSON");
        assert_eq!(data.hosts.len(), 1);
        assert_eq!(data.hosts[0].identity_file_path, None);
        assert_eq!(data.hosts[0].proxy_command, None);
        assert!(data.hosts[0].auto_reconnect);
        assert_eq!(data.hosts[0].multiplexer, None);

        let (db, dir) = temp_db();
        let summary = db.import_data(&data).expect("import legacy VaultData");
        assert_eq!(summary.hosts, 1);
        assert_eq!(db.get_host("h1").unwrap().label, "Old Backup Host");
        let _ = std::fs::remove_dir_all(dir);
    }
}
