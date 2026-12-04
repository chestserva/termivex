//! Move a whole vault between machines as one encrypted `.tvex` file.
//! Also imports legacy `.tvault` (`terminux-vault`) exports seamlessly.

use crate::db::{TransferSummary, VaultData, VaultDb};
use crate::error::{AppError, AppResult};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use chacha20poly1305::{
    ChaCha20Poly1305, Key, Nonce,
    aead::{Aead, KeyInit},
};
use serde::{Deserialize, Serialize};
use std::path::Path;

const FORMAT: &str = "termivex-vault";
const LEGACY_FORMAT: &str = "terminux-vault";
const VERSION: u32 = 1;
const KDF_MEMORY_KIB: u32 = 64 * 1024;
const KDF_ITERATIONS: u32 = 3;
const KDF_PARALLELISM: u32 = 1;

#[derive(Serialize, Deserialize)]
struct SealedVault {
    format: String,
    version: u32,
    kdf_memory_kib: u32,
    kdf_iterations: u32,
    kdf_parallelism: u32,
    salt: String,
    nonce: String,
    ciphertext: String,
}

fn derive_key(passphrase: &str, salt: &[u8], m: u32, t: u32, p: u32) -> AppResult<[u8; 32]> {
    let params = Params::new(m, t, p, Some(32))
        .map_err(|e| AppError::Crypto(format!("Invalid backup key parameters: {e}")))?;
    let mut key = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .map_err(|e| AppError::Crypto(format!("Could not derive the backup key: {e}")))?;
    Ok(key)
}

/// Encrypt `plaintext` into the JSON text of a vault backup file.
pub fn seal(plaintext: &[u8], passphrase: &str) -> AppResult<String> {
    if passphrase.is_empty() {
        return Err(AppError::InvalidInput(
            "A passphrase is required to protect the vault backup".into(),
        ));
    }
    let salt: [u8; 16] = rand::random();
    let nonce: [u8; 12] = rand::random();
    let key = derive_key(
        passphrase,
        &salt,
        KDF_MEMORY_KIB,
        KDF_ITERATIONS,
        KDF_PARALLELISM,
    )?;
    let ciphertext = ChaCha20Poly1305::new(Key::from_slice(&key))
        .encrypt(Nonce::from_slice(&nonce), plaintext)
        .map_err(|e| AppError::Crypto(format!("Could not encrypt the backup: {e}")))?;
    serde_json::to_string_pretty(&SealedVault {
        format: FORMAT.into(),
        version: VERSION,
        kdf_memory_kib: KDF_MEMORY_KIB,
        kdf_iterations: KDF_ITERATIONS,
        kdf_parallelism: KDF_PARALLELISM,
        salt: BASE64.encode(salt),
        nonce: BASE64.encode(nonce),
        ciphertext: BASE64.encode(ciphertext),
    })
    .map_err(|e| AppError::Crypto(format!("Could not write the backup: {e}")))
}

/// Decrypt a vault backup file's text (supports both `termivex-vault` and legacy `terminux-vault`).
pub fn open(sealed: &str, passphrase: &str) -> AppResult<Vec<u8>> {
    let not_a_backup = || AppError::InvalidInput("This isn't a Termivex vault backup file".into());
    let file: SealedVault = serde_json::from_str(sealed).map_err(|_| not_a_backup())?;
    if file.format != FORMAT && file.format != LEGACY_FORMAT {
        return Err(not_a_backup());
    }
    if file.version > VERSION {
        return Err(AppError::InvalidInput(
            "This backup was made by a newer Termivex. Update Termivex, then import it.".into(),
        ));
    }
    if file.kdf_memory_kib > 1024 * 1024 || file.kdf_iterations > 64 || file.kdf_parallelism > 16 {
        return Err(not_a_backup());
    }
    let salt = BASE64.decode(&file.salt).map_err(|_| not_a_backup())?;
    let nonce = BASE64.decode(&file.nonce).map_err(|_| not_a_backup())?;
    let ciphertext = BASE64
        .decode(&file.ciphertext)
        .map_err(|_| not_a_backup())?;
    if nonce.len() != 12 {
        return Err(not_a_backup());
    }
    let key = derive_key(
        passphrase,
        &salt,
        file.kdf_memory_kib,
        file.kdf_iterations,
        file.kdf_parallelism,
    )?;
    ChaCha20Poly1305::new(Key::from_slice(&key))
        .decrypt(Nonce::from_slice(&nonce), ciphertext.as_slice())
        .map_err(|_| {
            AppError::InvalidInput("Wrong passphrase, or the backup file is damaged".into())
        })
}

pub fn portable_shell(shell: &str) -> &str {
    if cfg!(windows) {
        if shell == "system" {
            "powershell"
        } else {
            shell
        }
    } else {
        "system"
    }
}

/// Write the whole vault to `path`, readable by the current user only.
pub fn export_vault_file(
    db: &VaultDb,
    path: &Path,
    passphrase: &str,
) -> AppResult<TransferSummary> {
    let data = db.export_data()?;
    let plaintext = serde_json::to_vec(&data)
        .map_err(|e| AppError::Crypto(format!("Could not prepare the backup: {e}")))?;
    let sealed = seal(&plaintext, passphrase)?;
    std::fs::write(path, sealed)?;
    if let Err(e) = crate::key_export::restrict_to_current_user(path, false) {
        let _ = std::fs::remove_file(path);
        return Err(e);
    }
    Ok(TransferSummary {
        groups: data.groups.len(),
        hosts: data.hosts.len(),
        ssh_keys: data.ssh_keys.len(),
        port_forwards: data.port_forwards.len(),
        snippets: data.snippets.len(),
        projects: data.projects.len(),
        skipped: 0,
    })
}

/// Add a backup's contents to this vault; existing items are never changed.
pub fn import_vault_file(
    db: &VaultDb,
    path: &Path,
    passphrase: &str,
) -> AppResult<TransferSummary> {
    let sealed = std::fs::read_to_string(path)?;
    let plaintext = open(&sealed, passphrase)?;
    let mut data: VaultData = serde_json::from_slice(&plaintext)
        .map_err(|_| AppError::InvalidInput("The backup's contents couldn't be read".into()))?;
    for project in &mut data.projects {
        project.shell = portable_shell(&project.shell).to_string();
    }
    db.import_data(&data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{HostInput, PortForwardInput, ProjectInput, VaultDb};
    use uuid::Uuid;

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("termivex-transfer-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn open_db(dir: &std::path::Path, name: &str) -> VaultDb {
        VaultDb::open_for_tests(dir.join(name)).unwrap()
    }

    #[test]
    fn bundle_is_encrypted_and_needs_the_passphrase() {
        let sealed = seal(b"secret-password-123", "correct horse").unwrap();
        assert!(!sealed.contains("secret-password-123"));
        assert_eq!(
            open(&sealed, "correct horse").unwrap(),
            b"secret-password-123"
        );

        let wrong = open(&sealed, "wrong").unwrap_err().to_string();
        assert!(wrong.contains("passphrase"), "{wrong}");
        assert!(seal(b"x", "").is_err());
        assert!(open("{\"not\":\"a vault\"}", "x").is_err());
    }

    #[test]
    fn tampered_bundle_is_rejected() {
        let sealed = seal(b"data", "pw").unwrap();
        let mut file: serde_json::Value = serde_json::from_str(&sealed).unwrap();
        file["salt"] = serde_json::Value::String("AAAAAAAAAAAAAAAAAAAAAA==".into());
        assert!(open(&file.to_string(), "pw").is_err());
    }

    fn fill_source(db: &VaultDb, project_dir: &str) -> (String, String) {
        let group = db
            .save_group(None, "Prod".into(), "server".into(), "#d97757".into())
            .unwrap();
        let key = db
            .create_generated_ssh_key("ops".into(), "ed25519".into(), "ops@termivex".into())
            .unwrap();
        let jump = db
            .save_host(HostInput {
                id: None,
                label: "jump".into(),
                address: "10.0.0.1".into(),
                port: 22,
                username: "root".into(),
                auth_method: "password".into(),
                password: Some("jump-pw".into()),
                ssh_key_id: None,
                identity_file_path: None,
                jump_host_id: None,
                proxy_command: None,
                group_id: None,
                tags: vec![],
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
        let host = db
            .save_host(HostInput {
                id: None,
                label: "app".into(),
                address: "10.0.0.2".into(),
                port: 2222,
                username: "dev".into(),
                auth_method: "key".into(),
                password: None,
                ssh_key_id: Some(key.id.clone()),
                identity_file_path: None,
                jump_host_id: Some(jump.id.clone()),
                proxy_command: None,
                group_id: Some(group.id.clone()),
                tags: vec!["web".into()],
                startup_command: Some("htop".into()),
                auto_reconnect: true,
                keepalive_interval_secs: Some(15),
                multiplexer: Some("tmux".into()),
                multiplexer_session: Some("dev".into()),
                status_bar_enabled: true,
                status_poll_secs: None,
                forward_agent: false,
                agent_access: "none".into(),
            })
            .unwrap();
        db.save_port_forward(PortForwardInput {
            id: None,
            label: "db".into(),
            host_id: host.id.clone(),
            forward_type: "local".into(),
            bind_address: "127.0.0.1".into(),
            bind_port: 5433,
            target_address: "127.0.0.1".into(),
            target_port: 5432,
        })
        .unwrap();
        db.save_snippet(None, "Logs".into(), "tail -f app.log".into(), "Ops".into())
            .unwrap();
        db.save_project(ProjectInput {
            id: None,
            name: "termivex".into(),
            path: project_dir.to_string(),
            shell: "cmd".into(),
        })
        .unwrap();
        (host.id, key.id)
    }

    #[test]
    fn everything_moves_to_a_fresh_vault_and_reimport_changes_nothing() {
        let dir = temp_dir();
        let source = open_db(&dir, "source.sqlite3");
        let (host_id, key_id) = fill_source(&source, &dir.to_string_lossy());
        let file = dir.join("backup.tvex");

        let exported = export_vault_file(&source, &file, "pw-123").unwrap();
        assert_eq!(exported.hosts, 2);
        assert_eq!(exported.ssh_keys, 1);
        let raw = std::fs::read_to_string(&file).unwrap();
        assert!(!raw.contains("jump-pw"));
        assert!(!raw.contains("OPENSSH"));

        let target = open_db(&dir, "target.sqlite3");
        let default_snippets = target.list_snippets().unwrap().len();
        let first = import_vault_file(&target, &file, "pw-123").unwrap();
        assert_eq!(first.hosts, 2);
        assert_eq!(first.ssh_keys, 1);
        assert_eq!(first.groups, 1);
        assert_eq!(first.port_forwards, 1);
        assert_eq!(first.projects, 1);
        assert_eq!(first.skipped, default_snippets);

        let hosts = target.list_hosts().unwrap();
        let jump = hosts.iter().find(|h| h.label == "jump").unwrap();
        assert_eq!(jump.password.as_deref(), Some("jump-pw"));
        let app = target.get_host(&host_id).unwrap();
        assert_eq!(app.port, 2222);
        assert_eq!(app.ssh_key_id.as_deref(), Some(key_id.as_str()));
        assert_eq!(app.jump_host_id.as_deref(), Some(jump.id.as_str()));
        let key = target.get_decrypted_ssh_key(&key_id).unwrap();
        assert!(russh::keys::decode_secret_key(&key.private_key_pem, None).is_ok());

        let again = import_vault_file(&target, &file, "pw-123").unwrap();
        assert_eq!(
            again.hosts + again.ssh_keys + again.groups + again.projects,
            0
        );
        assert_eq!(target.list_hosts().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}
