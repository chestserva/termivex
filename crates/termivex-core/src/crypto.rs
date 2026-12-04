use crate::error::{AppError, AppResult};
use crate::key_export::restrict_to_current_user;
use argon2::{Algorithm as ArgonAlg, Argon2, Params, Version};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use chacha20poly1305::{
    ChaCha20Poly1305, Key, Nonce,
    aead::{Aead, KeyInit},
};
use russh::keys::{
    PublicKeyBase64, decode_secret_key,
    key::safe_rng,
    ssh_key::{self, Algorithm, LineEnding, PrivateKey},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::RwLock;

const VAULT_PREFIX: &str = "v1:";
const KEYRING_SERVICE: &str = "com.termivex.desktop";

pub struct VaultCrypto {
    key_bytes: RwLock<[u8; 32]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneratedKeyPair {
    pub algorithm: String,
    pub public_key: String,
    pub private_key_pem: String,
    pub fingerprint: String,
}

impl VaultCrypto {
    /// Initialize vault crypto from a 256-bit random key (loaded from OS keyring or restricted keyfile).
    pub fn from_raw_key(key_bytes: [u8; 32]) -> Self {
        Self {
            key_bytes: RwLock::new(key_bytes),
        }
    }

    /// Derive a 256-bit key using Argon2id with a caller-provided salt (at least 16 bytes).
    pub fn from_passphrase(passphrase: &str, salt: &[u8]) -> AppResult<Self> {
        if salt.len() < 16 {
            return Err(AppError::Crypto(
                "Key derivation salt must be at least 16 bytes".into(),
            ));
        }
        let params = Params::new(64 * 1024, 3, 1, Some(32))
            .map_err(|e| AppError::Crypto(format!("Invalid Argon2 parameters: {e}")))?;
        let mut output = [0u8; 32];
        Argon2::new(ArgonAlg::Argon2id, Version::V0x13, params)
            .hash_password_into(passphrase.as_bytes(), salt, &mut output)
            .map_err(|e| AppError::Crypto(format!("Argon2 key derivation failed: {e}")))?;
        Ok(Self::from_raw_key(output))
    }

    pub fn encrypt(&self, plaintext: &str) -> AppResult<String> {
        if plaintext.is_empty() {
            return Ok(String::new());
        }
        let key_guard = self
            .key_bytes
            .read()
            .map_err(|_| AppError::Crypto("Vault key lock poisoned".into()))?;
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&*key_guard));

        let nonce_bytes: [u8; 12] = rand::random();
        let nonce = Nonce::from_slice(&nonce_bytes);

        let ciphertext = cipher
            .encrypt(nonce, plaintext.as_bytes())
            .map_err(|e| AppError::Crypto(format!("Encryption failed: {e}")))?;

        let mut combined = Vec::with_capacity(12 + ciphertext.len());
        combined.extend_from_slice(&nonce_bytes);
        combined.extend_from_slice(&ciphertext);

        Ok(format!("{VAULT_PREFIX}{}", BASE64.encode(combined)))
    }

    pub fn decrypt(&self, encoded: &str) -> AppResult<String> {
        if encoded.is_empty() {
            return Ok(String::new());
        }
        let b64 = encoded.strip_prefix(VAULT_PREFIX).unwrap_or(encoded);
        let combined = BASE64
            .decode(b64)
            .map_err(|e| AppError::Crypto(format!("Invalid base64 in vault secret: {e}")))?;

        if combined.len() < 12 {
            return Err(AppError::Crypto("Ciphertext too short".into()));
        }

        let (nonce_bytes, ciphertext) = combined.split_at(12);
        let key_guard = self
            .key_bytes
            .read()
            .map_err(|_| AppError::Crypto("Vault key lock poisoned".into()))?;
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&*key_guard));
        let nonce = Nonce::from_slice(nonce_bytes);

        let plaintext = cipher
            .decrypt(nonce, ciphertext)
            .map_err(|e| AppError::Crypto(format!("Decryption failed: {e}")))?;

        String::from_utf8(plaintext)
            .map_err(|e| AppError::Crypto(format!("Invalid UTF-8 in decrypted secret: {e}")))
    }
}

fn keyring_account_for(db_path: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(db_path.to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    format!("vault-key-{}", BASE64.encode(&digest[..12]))
}

fn sync_passphrase_account_for(db_path: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"sync-passphrase:");
    hasher.update(db_path.to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    format!("sync-pass-{}", BASE64.encode(&digest[..12]))
}

/// Optional opt-in: store the user's sync passphrase in the native OS keyring under
/// a dedicated account completely separate from the local vault DB encryption key.
pub fn save_sync_passphrase_to_keyring(db_path: &Path, passphrase: &str) -> AppResult<()> {
    let account = sync_passphrase_account_for(db_path);
    let entry = keyring::Entry::new(KEYRING_SERVICE, &account)
        .map_err(|e| AppError::Crypto(format!("OS keyring unavailable: {e}")))?;
    entry
        .set_password(passphrase)
        .map_err(|e| AppError::Crypto(format!("Could not save sync passphrase to keyring: {e}")))?;
    Ok(())
}

/// Read an optionally remembered sync passphrase from the native OS keyring.
pub fn load_sync_passphrase_from_keyring(db_path: &Path) -> Option<String> {
    let account = sync_passphrase_account_for(db_path);
    let entry = keyring::Entry::new(KEYRING_SERVICE, &account).ok()?;
    entry.get_password().ok().filter(|s| !s.is_empty())
}

/// Remove any remembered sync passphrase from the native OS keyring.
pub fn clear_sync_passphrase_from_keyring(db_path: &Path) {
    let account = sync_passphrase_account_for(db_path);
    if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, &account) {
        let _ = entry.delete_credential();
    }
}

fn keyfile_path_for(db_path: &Path) -> PathBuf {
    let mut os = db_path.as_os_str().to_owned();
    os.push(".key");
    PathBuf::from(os)
}

fn decode_32_byte_key(encoded: &str) -> AppResult<[u8; 32]> {
    let bytes = BASE64
        .decode(encoded.trim())
        .map_err(|e| AppError::Crypto(format!("Invalid stored vault key encoding: {e}")))?;
    let key: [u8; 32] = bytes
        .try_into()
        .map_err(|_| AppError::Crypto("Stored vault key must be exactly 32 bytes".into()))?;
    Ok(key)
}

/// Loads or creates a unique per-vault 256-bit encryption key.
///
/// When `use_os_keyring` is true, prefers the native OS credential store (Windows Credential
/// Manager, macOS Keychain, Linux Secret Service). If no OS keyring daemon is running
/// (e.g. minimal window managers or CI), falls back to a sibling `<db>.key` file locked
/// down to current-user permissions (`0600` on Unix / user-only ACL on Windows).
pub fn load_or_create_vault_key(db_path: &Path, use_os_keyring: bool) -> AppResult<[u8; 32]> {
    let keyfile = keyfile_path_for(db_path);

    if use_os_keyring {
        let account = keyring_account_for(db_path);
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, &account) {
            if let Ok(secret) = entry.get_password()
                && let Ok(key) = decode_32_byte_key(&secret)
            {
                return Ok(key);
            }
            // If a fallback keyfile already exists (created while keyring was offline), reuse it.
            if keyfile.exists()
                && let Ok(raw) = std::fs::read_to_string(&keyfile)
                && let Ok(key) = decode_32_byte_key(&raw)
            {
                let _ = entry.set_password(&BASE64.encode(key));
                return Ok(key);
            }
            let new_key: [u8; 32] = rand::random();
            if entry.set_password(&BASE64.encode(new_key)).is_ok() {
                return Ok(new_key);
            }
        }
    }

    if keyfile.exists() {
        let raw = std::fs::read_to_string(&keyfile)?;
        return decode_32_byte_key(&raw);
    }

    let new_key: [u8; 32] = rand::random();
    if let Some(parent) = keyfile.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&keyfile, format!("{}\n", BASE64.encode(new_key)))?;
    if let Err(e) = restrict_to_current_user(&keyfile, false) {
        let _ = std::fs::remove_file(&keyfile);
        return Err(e);
    }
    Ok(new_key)
}

pub fn generate_ssh_keypair(algorithm: &str, comment: &str) -> AppResult<GeneratedKeyPair> {
    let alg = match algorithm.to_lowercase().as_str() {
        "ed25519" | "ssh-ed25519" => Algorithm::Ed25519,
        "ecdsa" | "ecdsa-p256" => Algorithm::Ecdsa {
            curve: ssh_key::EcdsaCurve::NistP256,
        },
        "rsa" | "ssh-rsa" => Algorithm::Rsa {
            hash: Some(ssh_key::HashAlg::Sha512),
        },
        other => {
            return Err(AppError::InvalidInput(format!(
                "Unsupported SSH key algorithm: {other}"
            )));
        }
    };

    let mut priv_key = PrivateKey::random(&mut safe_rng(), alg)
        .map_err(|e| AppError::Crypto(format!("Failed to generate SSH private key: {e}")))?;

    if !comment.trim().is_empty() {
        priv_key.set_comment(comment.trim());
    }

    let pub_key = priv_key.public_key();
    let fingerprint = pub_key.fingerprint(ssh_key::HashAlg::Sha256).to_string();
    let public_key_openssh = pub_key
        .to_openssh()
        .map_err(|e| AppError::Crypto(format!("Failed to serialize public key: {e}")))?;
    let private_key_pem = priv_key
        .to_openssh(LineEnding::LF)
        .map_err(|e| AppError::Crypto(format!("Failed to serialize private key: {e}")))?
        .to_string();

    Ok(GeneratedKeyPair {
        algorithm: algorithm.to_lowercase(),
        public_key: public_key_openssh,
        private_key_pem,
        fingerprint,
    })
}

pub fn inspect_private_key(
    private_key_pem: &str,
    passphrase: Option<&str>,
) -> AppResult<(String, String, String)> {
    let pass = passphrase.filter(|s| !s.is_empty());
    let key = decode_secret_key(private_key_pem.trim(), pass)
        .map_err(|e| AppError::Crypto(format!("Invalid SSH private key or passphrase: {e}")))?;

    let pub_key = key.public_key();
    let alg = key.algorithm().to_string();
    let fingerprint = pub_key.fingerprint(ssh_key::HashAlg::Sha256).to_string();
    let pub_openssh = format!("{} {}", alg, pub_key.public_key_base64());

    Ok((alg, pub_openssh, fingerprint))
}

/// A vault key as standard OpenSSH files, usable by `ssh -i`, VS Code, etc.
#[derive(Debug, Clone)]
pub struct ExportedKey {
    pub private_key: String,
    pub public_key: String,
}

/// Export a vault key in OpenSSH format.
pub fn export_private_key(
    stored_pem: &str,
    stored_passphrase: Option<&str>,
    new_passphrase: Option<&str>,
) -> AppResult<ExportedKey> {
    let stored_pass = stored_passphrase.filter(|s| !s.is_empty());
    let new_pass = new_passphrase.filter(|s| !s.is_empty());
    let key = decode_secret_key(stored_pem.trim(), stored_pass)
        .map_err(|e| AppError::Crypto(format!("Could not read the stored key: {e}")))?;

    let to_write = match (new_pass, stored_pass) {
        (Some(pass), _) => key
            .encrypt(&mut safe_rng(), pass)
            .map_err(|e| AppError::Crypto(format!("Could not encrypt the exported key: {e}")))?,
        (None, Some(original)) => key
            .encrypt(&mut safe_rng(), original)
            .map_err(|e| AppError::Crypto(format!("Could not encrypt the exported key: {e}")))?,
        (None, None) => key.clone(),
    };
    let private_key = to_write
        .to_openssh(LineEnding::LF)
        .map_err(|e| AppError::Crypto(format!("Could not serialize the key: {e}")))?
        .to_string();
    let public_key = key
        .public_key()
        .to_openssh()
        .map_err(|e| AppError::Crypto(format!("Could not serialize the public key: {e}")))?;

    Ok(ExportedKey {
        private_key,
        public_key,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fingerprint_of(pem: &str, pass: Option<&str>) -> String {
        decode_secret_key(pem, pass)
            .expect("decode exported key")
            .public_key()
            .fingerprint(ssh_key::HashAlg::Sha256)
            .to_string()
    }

    #[test]
    fn export_with_a_new_passphrase_needs_it_to_open() {
        let pair = generate_ssh_keypair("ed25519", "dev@termivex").unwrap();
        let out = export_private_key(&pair.private_key_pem, None, Some("s3cret")).unwrap();
        assert!(decode_secret_key(&out.private_key, None).is_err());
        assert_eq!(
            fingerprint_of(&out.private_key, Some("s3cret")),
            pair.fingerprint
        );
        assert_eq!(
            out.public_key.split_whitespace().nth(1),
            pair.public_key.split_whitespace().nth(1)
        );
    }

    #[test]
    fn export_without_a_passphrase_is_usable_directly() {
        let pair = generate_ssh_keypair("ed25519", "dev@termivex").unwrap();
        let out = export_private_key(&pair.private_key_pem, None, None).unwrap();
        assert!(
            out.private_key
                .starts_with("-----BEGIN OPENSSH PRIVATE KEY-----")
        );
        assert_eq!(fingerprint_of(&out.private_key, None), pair.fingerprint);
    }

    #[test]
    fn export_keeps_an_imported_keys_original_passphrase() {
        let pair = generate_ssh_keypair("ed25519", "imported").unwrap();
        let protected = export_private_key(&pair.private_key_pem, None, Some("orig"))
            .unwrap()
            .private_key;
        let out = export_private_key(&protected, Some("orig"), None).unwrap();
        assert!(decode_secret_key(&out.private_key, None).is_err());
        assert_eq!(
            fingerprint_of(&out.private_key, Some("orig")),
            pair.fingerprint
        );
        let renewed = export_private_key(&protected, Some("orig"), Some("new")).unwrap();
        assert_eq!(
            fingerprint_of(&renewed.private_key, Some("new")),
            pair.fingerprint
        );
        assert!(decode_secret_key(&renewed.private_key, Some("orig")).is_err());
    }

    #[test]
    fn test_vault_encrypt_decrypt_roundtrip_with_random_key() {
        let key: [u8; 32] = rand::random();
        let vault = VaultCrypto::from_raw_key(key);
        let secret = "super-secret-ssh-password-2026!";
        let encrypted = vault.encrypt(secret).expect("encrypt");
        assert!(encrypted.starts_with("v1:"));
        let decrypted = vault.decrypt(&encrypted).expect("decrypt");
        assert_eq!(decrypted, secret);
    }

    #[test]
    fn test_per_vault_keyfile_is_unique_and_reused() {
        let dir = std::env::temp_dir().join(format!("termivex-key-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db1 = dir.join("a.sqlite3");
        let db2 = dir.join("b.sqlite3");
        let k1a = load_or_create_vault_key(&db1, false).unwrap();
        let k1b = load_or_create_vault_key(&db1, false).unwrap();
        let k2 = load_or_create_vault_key(&db2, false).unwrap();
        assert_eq!(k1a, k1b, "same vault path reuses its generated key");
        assert_ne!(k1a, k2, "different vaults get distinct random keys");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn test_ed25519_keypair_generation_and_inspection() {
        let pair = generate_ssh_keypair("ed25519", "test@termivex").expect("generate ed25519");
        assert!(pair.public_key.starts_with("ssh-ed25519 "));
        assert!(pair.fingerprint.starts_with("SHA256:"));
        let (alg, _pub_key, fp) =
            inspect_private_key(&pair.private_key_pem, None).expect("inspect key");
        assert_eq!(alg, "ssh-ed25519");
        assert_eq!(fp, pair.fingerprint);
    }
}
