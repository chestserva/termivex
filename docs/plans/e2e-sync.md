# Feature Plan: End-to-End Encrypted Sync to User-Owned Storage

- **Roadmap item:** Phase 2, Feature 4 — End-to-end encrypted sync to user-owned storage
- **Working branch:** `feat/ssh-client-import` (or new `feat/e2e-sync` after merging Phase 1 — awaiting user confirmation)
- **Status:** Draft plan — awaiting approval before implementation

---

## 1. Goal

Let users synchronize their entire Termivex Vault (groups, hosts, SSH keys, port forwards, snippets, and projects) across Linux, Windows, and macOS using **storage they own and control** — **S3-compatible** (AWS S3, Cloudflare R2, MinIO), **WebDAV** (Nextcloud, Synology, etc.), or a **Git repository** — with strict client-side zero-knowledge encryption, a sync passphrase separate from the OS keyring, and lossless per-record conflict resolution.

---

## 2. Architecture & Approach

### 2.1 Zero-Knowledge Wire Format (Reuses `.tvex`)
- All encryption and decryption happen strictly client-side via `termivex_core::vault_transfer::seal` and `open`:
  - **KDF:** Argon2id (`64 MiB` memory, `3` iterations, `1` lane, fresh random `128-bit` salt per upload).
  - **AEAD:** ChaCha20-Poly1305 (fresh random `96-bit` nonce per upload).
  - **Envelope:** Identical `"termivex-vault"` v1 JSON `.tvex` format (`termivex-sync.tvex` by default).
- **Never upload anything unencrypted:** backends accept only the sealed `.tvex` ciphertext string (`SealedSyncBlob`), never `VaultData` or plaintext bytes.
- **Portability bonus:** Because the remote file is a standard `.tvex` file, users can even download it manually from their S3 bucket, WebDAV folder, or Git repo and restore it offline via Termivex's existing `Restore Vault` flow.
- **Sync Passphrase separation:**
  - The sync passphrase is completely independent of the local OS keyring 256-bit vault key.
  - Kept in memory for the current app session by default (never logged, never written to plaintext files, never uploaded).

### 2.2 Per-Record 3-Way Merge & Conflict Engine (`crates/termivex-core/src/sync/merge.rs`)
- To avoid any breaking changes to `VaultData` or existing `.tvex` / `.tvault` files, sync tracks a local encrypted **base snapshot** (the decrypted `VaultData` from the last successful sync, stored encrypted at rest via `VaultCrypto`).
- On each sync, the engine compares **Base**, **Local**, and **Remote** per record across all 6 collections (`groups`, `ssh_keys`, `hosts`, `port_forwards`, `snippets`, `projects`) matched by `id`:
  - Ignores local-only transient fields (`last_connected_at`, `last_opened_at`) and normalizes `project.shell` across OSes via `portable_shell`.
  - **No conflict:**
    - `Local == Remote` → keep as-is.
    - `Local == Base && Remote != Base` → apply remote addition/update/deletion.
    - `Remote == Base && Local != Base` → keep local addition/update/deletion.
  - **Conflict (`Local != Base && Remote != Base && Local != Remote`):**
    - Never silently overwrites or drops data!
    - Produces a `SyncConflict` entry with entity type, record ID, human-readable label, local vs remote field diffs, and both full record versions.
    - User resolves each conflict explicitly as:
      - **Keep Local**
      - **Keep Remote**
      - **Keep Both** (keeps local under its original `id`, inserts remote under a new UUID with `" (Remote)"` suffix — guaranteed zero data loss).
- Once resolved, the merged `VaultData` is written atomically inside a single SQLite transaction (`VaultDb::replace_synced_data`), re-sealed with a fresh salt/nonce, uploaded to the configured backend, and saved as the new encrypted `Base` snapshot.

### 2.3 Storage Backends (`crates/termivex-core/src/sync/`)

All backends implement a single async trait `SyncBackend`:
```rust
#[async_trait]
pub trait SyncBackend: Send + Sync {
    async fn test_connection(&self) -> AppResult<()>;
    async fn download(&self) -> AppResult<Option<RemoteBlob>>; // None = fresh remote (404)
    async fn upload(&self, ciphertext: &str, expected_etag: Option<&str>) -> AppResult<Option<String>>;
}
```

1. **S3-Compatible (`sync/s3.rs`)** — AWS S3, Cloudflare R2, MinIO, Backblaze B2 S3:
   - Config: `endpoint_url`, `region`, `bucket`, `object_key` (default `termivex-sync.tvex`), `access_key_id`, `secret_access_key` (encrypted at rest in local vault), `path_style` toggle.
   - Pure-Rust **AWS Signature Version 4** signer (RFC 2104 HMAC-SHA256 implemented directly over workspace `sha2::Sha256`) + workspace `reqwest` (`rustls`).
   - Uses `HEAD` / `GET` / `PUT` with ETag tracking (`If-Match` when supported) to prevent blind clobbering.
2. **WebDAV (`sync/webdav.rs`)** — Nextcloud, Synology, Fastmail, Apache/Caddy:
   - Config: `url` (full HTTPS folder or file URL), `remote_path` (default `termivex-sync.tvex`), `username`, `password` (encrypted at rest in local vault).
   - Uses workspace `reqwest` (`GET`, `PUT`, `HEAD`/`PROPFIND` for connection check) with HTTP Basic Auth. Warns if URL is non-HTTPS.
3. **Git Repository (`sync/git.rs`)** — GitHub, GitLab, Gitea, Forgejo, self-hosted SSH/HTTPS:
   - Config: `repo_url`, `branch` (default `main`), `file_path` (default `termivex-sync.tvex`).
   - Maintains a dedicated private working clone under `<appDataDir>/sync-git/` using the user's installed `git` binary with `GIT_TERMINAL_PROMPT=0` (prevents hanging on interactive prompts; inherits SSH keys / credential helpers).
   - Only ever writes the sealed `.tvex` ciphertext file into the working tree, commits with a generic message (`"Sync encrypted Termivex vault"`), and pushes. Never writes plaintext anywhere in the repo or commit message.

### 2.4 Local Database Schema Addition (Requires Approval per Ground Rule #5)
- **Existing tables (`groups`, `hosts`, `ssh_keys`, `port_forwards`, `snippets`, `projects`, `known_hosts`) and `.tvex`/`.tvault` formats are UNCHANGED.**
- Add two local-only tables via `CREATE TABLE IF NOT EXISTS` in `VaultDb::init_schema`:
  1. `sync_config` (single row `id = 1`): backend type, non-secret endpoint/bucket/branch fields, `secret_enc` (encrypted JSON of backend credentials via `VaultCrypto`), `last_synced_at`, `last_etag`.
  2. `sync_state` (single row `id = 1`): `base_snapshot_enc` (encrypted JSON of last-synced `VaultData` via `VaultCrypto`) for lossless 3-way merging.
- Backward compatibility: existing v0.3.0 / v0.3.1 vaults migrate automatically with zero impact; add regression test verifying legacy vaults open and migrate cleanly.

### 2.5 Desktop UI (`crates/termivex-app`)
- **Sidebar footer (`VAULT` section):** Add a clean **`Cloud Sync`** row alongside `Backup Vault` and `Restore Vault` with a subtle status indicator (Not configured / Synced / Conflicts pending).
- **`SyncModal`** (matching Termivex's standardized modal design):
  - Full-width segmented control for backend selection: `S3 / R2` | `WebDAV` | `Git Repo`.
  - Clean 38px inputs for backend configuration + masked Sync Passphrase field (with confirm field on initial setup).
  - Actions: **Test Connection**, **Save Config**, **Sync Now** (with live status/result summary).
  - **Conflict Resolution step:** When conflicts are detected, displays each conflicting record with local vs remote summary and a clean 3-way selector (`Keep Local` | `Keep Remote` | `Keep Both`), plus **Apply & Finish Sync** button.

### 2.6 Security Documentation
- Write **`docs/sync-threat-model.md`** clearly documenting:
  - What the storage provider **can** see vs **cannot** see.
  - Cryptographic design (Argon2id + ChaCha20-Poly1305, fresh random salt & nonce per upload, AEAD tamper rejection).
  - Passphrase separation from OS keyring.
  - Threat scenarios & mitigations (compromised storage provider, MITM, tampering, rollback/deletion, weak passphrase, compromised endpoint).

---

## 3. Files to Create / Modify

### New files
- `docs/sync-threat-model.md` — E2E sync security & threat model documentation.
- `crates/termivex-core/src/sync/mod.rs` — `SyncBackend` trait, `SyncConfig`, `SyncOutcome`, `SyncEngine` orchestration.
- `crates/termivex-core/src/sync/merge.rs` — Pure 3-way per-record merge & conflict resolution engine + unit tests.
- `crates/termivex-core/src/sync/s3.rs` — Pure-Rust AWS SigV4 signer + S3-compatible backend + SigV4 test-vector unit tests.
- `crates/termivex-core/src/sync/webdav.rs` — WebDAV HTTP backend + local mock-server integration test.
- `crates/termivex-core/src/sync/git.rs` — Git repo backend + local bare-repo integration test.
- `crates/termivex-app/src/views/sync_modal.rs` — GPUI Cloud Sync configuration, trigger, and per-record conflict resolution modal.

### Modified files
- `crates/termivex-core/Cargo.toml` — enable `reqwest.workspace = true` (already in workspace `Cargo.toml`!).
- `crates/termivex-core/src/lib.rs` — expose `pub mod sync;`.
- `crates/termivex-core/src/db.rs` — add local-only `sync_config` & `sync_state` tables, `get/save_sync_config`, `get/save_sync_base_snapshot`, and atomic `apply_synced_vault_data`.
- `crates/termivex-app/src/app_models.rs` — `SyncModalState`, `ActiveModal::CloudSync`.
- `crates/termivex-app/src/views/mod.rs`, `modals.rs`, `main.rs` — wire sidebar `Cloud Sync` entry and `SyncModal`.
- `README.md` & `CHANGELOG.md` — document E2E encrypted sync & threat model link.

---

## 4. Dependencies & Platform Coverage

- **New external crates:** **Zero!** Reuses `reqwest` (already in workspace), `sha2`, `argon2`, `chacha20poly1305`, `chrono`, `serde_json`, `base64`.
- **Cross-platform:**
  - **Linux, Windows, macOS:** Full identical support for S3-compatible, WebDAV, and Git repo sync (using `tokio::process::Command` with `CREATE_NO_WINDOW` on Windows for `git`).

---

## 5. Test Plan

- **Unit & integration tests (`termivex-core::sync`):**
  - **3-way merge tests (`merge.rs`):** remote-only add/edit/delete, local-only add/edit/delete, concurrent edit conflict detection, resolution via `KeepLocal`, `KeepRemote`, and `KeepBoth` (verifying zero data loss and unique IDs), and cross-OS shell normalization.
  - **AWS SigV4 test (`s3.rs`):** canonical request + HMAC-SHA256 signing verified against official AWS SigV4 reference test vector, plus local mock HTTP server upload/download roundtrip verifying uploaded body is encrypted `.tvex` ciphertext containing zero plaintext secrets.
  - **WebDAV test (`webdav.rs`):** local mock HTTP server `GET`/`PUT`/Basic-Auth roundtrip verifying encrypted upload & 404 initial-sync handling.
  - **Git backend test (`git.rs`):** two local vaults syncing against a temporary local bare Git repo (`git init --bare`), verifying the committed file in the Git repo is encrypted ciphertext (zero plaintext secrets) and two machines sync & detect/resolve conflicts cleanly.
  - **Legacy vault DB test (`db.rs`):** verifies existing v0.3.1 vault opens and migrates with `sync_config` / `sync_state` intact.
- **Workspace gate:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build --bin termivex`.

---

## 6. Open Questions (Please Confirm Before Coding)

1. **Branch workflow:** Mau langsung lanjut kerjakan Phase 2 di branch `feat/ssh-client-import` ini (lalu nanti merge semua sekaligus ke `main`), atau mau merge Phase 1 ke `main` dulu baru buat branch baru untuk Phase 2?
2. **Local DB schema addition:** Oke kita tambahkan dua tabel lokal baru (`sync_config` dan `sync_state`, semua credential & snapshot terenkripsi `VaultCrypto`) di `vault.db` tanpa mengubah tabel/format `.tvex` yang sudah ada?
3. **Sync Passphrase:** Untuk keamanan maksimal, apakah mau **in-memory per sesi app saja** (diminta saat pertama klik Sync setelah buka app, tidak pernah disimpan ke disk), atau boleh ada opsi checkbox *"Remember passphrase in OS Keyring"* (default: OFF)?
