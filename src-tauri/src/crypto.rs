use crate::error::{AppError, AppResult};
use argon2::Argon2;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use chacha20poly1305::{
    aead::{Aead, KeyInit},
    ChaCha20Poly1305, Key, Nonce,
};
use russh::keys::{
    decode_secret_key,
    key::safe_rng,
    ssh_key::{self, Algorithm, LineEnding, PrivateKey},
    PublicKeyBase64,
};
use serde::{Deserialize, Serialize};
use std::sync::RwLock;

const VAULT_PREFIX: &str = "v1:";
const DEFAULT_SALT: &[u8] = b"terminux-local-vault-salt-2026!!";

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
    pub fn new(passphrase: &str) -> AppResult<Self> {
        let key_bytes = Self::derive_key(passphrase, DEFAULT_SALT)?;
        Ok(Self {
            key_bytes: RwLock::new(key_bytes),
        })
    }

    fn derive_key(passphrase: &str, salt: &[u8]) -> AppResult<[u8; 32]> {
        let mut output = [0u8; 32];
        Argon2::default()
            .hash_password_into(passphrase.as_bytes(), salt, &mut output)
            .map_err(|e| AppError::Crypto(format!("Argon2 key derivation failed: {e}")))?;
        Ok(output)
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
            )))
        }
    };

    let mut priv_key = PrivateKey::random(&mut safe_rng(), alg)
        .map_err(|e| AppError::Crypto(format!("Failed to generate SSH private key: {e}")))?;

    if !comment.trim().is_empty() {
        priv_key.set_comment(comment.trim());
    }

    let pub_key = priv_key.public_key();
    let fingerprint = pub_key
        .fingerprint(ssh_key::HashAlg::Sha256)
        .to_string();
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
    let fingerprint = pub_key
        .fingerprint(ssh_key::HashAlg::Sha256)
        .to_string();
    let pub_openssh = format!("{} {}", alg, pub_key.public_key_base64());

    Ok((alg, pub_openssh, fingerprint))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_vault_encrypt_decrypt_roundtrip() {
        let vault = VaultCrypto::new("test-master-passphrase").expect("init vault");
        let secret = "super-secret-ssh-password-2026!";
        let encrypted = vault.encrypt(secret).expect("encrypt");
        assert!(encrypted.starts_with("v1:"));
        let decrypted = vault.decrypt(&encrypted).expect("decrypt");
        assert_eq!(decrypted, secret);
    }

    #[test]
    fn test_ed25519_keypair_generation_and_inspection() {
        let pair = generate_ssh_keypair("ed25519", "test@terminux").expect("generate ed25519");
        assert!(pair.public_key.starts_with("ssh-ed25519 "));
        assert!(pair.fingerprint.starts_with("SHA256:"));
        let (alg, _pub_key, fp) =
            inspect_private_key(&pair.private_key_pem, None).expect("inspect key");
        assert_eq!(alg, "ssh-ed25519");
        assert_eq!(fp, pair.fingerprint);
    }
}

