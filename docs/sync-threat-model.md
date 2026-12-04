# Termivex End-to-End Encrypted Sync — Threat Model

This document describes the cryptographic design, trust boundaries, metadata exposure, and residual risks of Termivex's **End-to-End Encrypted (E2EE) Sync** to user-owned storage (S3-compatible object storage, WebDAV, and Git repositories).

---

## 1. Design Principles

1. **Zero-knowledge storage:** The storage provider (AWS S3, Cloudflare R2, MinIO, Nextcloud/WebDAV, GitHub/GitLab/Gitea, or a self-hosted server) is treated as **untrusted**. Termivex never uploads plaintext vault data, host names, credentials, or individual record structures.
2. **Client-side encryption only:** All key derivation, encryption, decryption, and 3-way merging happen strictly on the user's device inside `termivex-core`.
3. **Key separation:** The **Sync Passphrase** is completely independent of the local OS keyring vault key (`vault.sqlite3` encryption key). Compromising the local vault key does not reveal the sync passphrase, and compromising a remote ciphertext blob does not expose the local keyring key.
4. **Reuse of audited primitives & `.tvex` format:** Sync reuses the exact same `termivex-vault` v1 envelope used by manual `.tvex` backups (`Argon2id` + `ChaCha20-Poly1305`), so remote backups remain inspectable, verifiable, and restorable offline.
5. **No telemetry:** Termivex communicates **only** with the storage endpoint explicitly configured by the user.

---

## 2. Cryptographic Construction

Every sync upload serializes the local `VaultData` (groups, hosts, SSH keys, port forwards, snippets, projects) to JSON in memory and seals it with `termivex_core::vault_transfer::seal`:

| Parameter | Value | Purpose |
| --- | --- | --- |
| Key Derivation Function | **Argon2id** (`v0x13`) | Memory-hard resistance against GPU/ASIC offline brute-force |
| Argon2id Cost | `64 MiB` memory, `3` iterations, `1` lane | Strong interactive derivation time on desktop hardware |
| KDF Salt | Fresh CSPRNG `128-bit` (16 bytes) per upload | Prevents rainbow tables and cross-upload key reuse |
| Authenticated Cipher | **ChaCha20-Poly1305** (AEAD, 256-bit key) | Confidentiality + integrity + authenticity |
| AEAD Nonce | Fresh CSPRNG `96-bit` (12 bytes) per upload | Prevents nonce reuse under any circumstance |
| Envelope Format | JSON (`format: "termivex-vault"`, `version: 1`) | Compatible with offline `.tvex` restore |

### Passphrase Storage
- **Default:** Held **in memory for the current app session only**; never written to disk, never logged, never uploaded.
- **Optional opt-in:** Users may enable *"Remember sync passphrase in OS Keyring"* (off by default). When enabled, it is stored in the native OS credential store (Linux Secret Service, Windows Credential Manager, macOS Keychain) under a dedicated `sync-passphrase-*` entry separate from the vault database key.
- **Backend credentials** (S3 Secret Access Key, WebDAV Password) are stored locally inside `vault.sqlite3` (`sync_config.secret_enc`) encrypted with the local `VaultCrypto` key (ChaCha20-Poly1305). They are never written to plaintext config files and never included inside the uploaded `.tvex` vault payload.

---

## 3. What the Storage Provider CAN and CANNOT See

### What the storage provider CANNOT see
Because the entire vault is encrypted into a single opaque `.tvex` ciphertext blob before leaving the device:

- **No host metadata:** Host labels, IP addresses, domain names, ports, usernames, `ProxyJump` chains, `ProxyCommand` commands, tags (e.g., `production`), groups, or startup commands.
- **No secrets:** SSH passwords, SSH private keys (PEM), key passphrases, or snippet commands.
- **No structural inventory:** Number of hosts, number of SSH keys, which record changed between two syncs, or whether a change was an addition, edit, or deletion.
- **No backend credentials:** S3/WebDAV/Git secrets are local-only and are never uploaded.

### What the storage provider CAN see (Metadata)
Even with end-to-end encryption, a storage provider or passive network observer can still observe operational metadata:

- **Blob existence & filename:** The configured object key / path (default `termivex-sync.tvex`).
- **Approximate ciphertext size:** Reveals a rough upper bound on total vault size (e.g., whether the vault is 4 KB vs 400 KB) and coarse size deltas across uploads.
- **Access timing & frequency:** When each `GET` / `PUT` / `git push` occurs and from which client IP address.
- **Transport authentication metadata:** S3 Access Key ID / AWS SigV4 request headers, WebDAV HTTP Basic Auth username, or Git SSH/HTTPS identity.
- **Git commit metadata (Git backend only):** Commit timestamps, commit author name/email from the user's local `git` config, and generic commit message (`"Sync encrypted Termivex vault"`). **No record names or diff contents are ever included in commit messages.**

---

## 4. Threat Scenarios & Mitigations

| Threat | Mitigation |
| --- | --- |
| **Compromised S3 bucket / WebDAV server / public Git repo** | Attacker obtains only Argon2id + ChaCha20-Poly1305 ciphertext. Without the sync passphrase, decryption is computationally infeasible (assuming a strong passphrase). |
| **Ciphertext tampering or bit-flipping on the storage server** | ChaCha20-Poly1305 Poly1305 MAC verification rejects any modified ciphertext, nonce, or salt mismatch before decryption succeeds. Termivex aborts sync and preserves the local vault untouched. |
| **Network eavesdropping / MITM** | S3 and WebDAV use `rustls` TLS (`HTTPS`). WebDAV warns explicitly if a non-HTTPS URL is configured. Git uses SSH host-key verification or HTTPS TLS. Even if TLS were broken, payload remains E2EE. |
| **Concurrent edits from two machines (data loss)** | Termivex performs a local 3-way merge against the last-synced baseline snapshot (`sync_state`). Any record modified on both sides triggers an explicit conflict dialog (`Keep Local` / `Keep Remote` / `Keep Both`) — never silent overwrite. |
| **Accidental wrong passphrase** | Decryption fails cleanly with an error before mutating local state or uploading anything. |
| **Weak sync passphrase (Residual Risk)** | Argon2id (`64 MiB`) slows offline cracking dramatically, but a short dictionary word is still vulnerable if an attacker steals the ciphertext. **Recommendation:** use a high-entropy passphrase (4+ random words / 16+ characters). |
| **Malicious provider rollback or deletion (Residual Risk)** | A malicious storage provider can delete the remote blob or serve an older valid ciphertext snapshot (rollback attack). **Mitigation:** enable bucket versioning on S3/R2, keep Git history on Git backends, and keep periodic local `.tvex` backups. |
| **Compromised local machine (Residual Risk)** | If malware has full access to the user's running OS session, it can read decrypted vault data in memory or keylog the passphrase. E2EE sync protects data in transit and at rest on the storage provider, not against a compromised host OS. |
