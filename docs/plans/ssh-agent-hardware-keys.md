# Feature Plan: SSH Agent + Hardware Keys (FIDO2)

- **Roadmap item:** Phase 2, Feature 7 — SSH agent + hardware keys
- **Working branch:** `feat/ssh-client-import`
- **Status:** Draft plan — awaiting approval before implementation

---

## 1. Goal

Let users authenticate SSH connections using keys held in their local **SSH Agent** — including `ssh-agent`, **1Password**, **Bitwarden**, **macOS Keychain agent**, Windows **OpenSSH Agent named pipe**, and **PuTTY Pageant** — support **per-host SSH Agent Forwarding** (strictly **OFF by default**, with an explicit security warning), inspect live agent identities (including **FIDO2 hardware keys** like `sk-ssh-ed25519@openssh.com`), and clearly document `russh`'s FIDO2 support boundary.

---

## 2. Verified `russh 0.64.1` Capabilities & FIDO2 Gap Assessment

Before designing, we inspected `russh 0.64.1` directly (`src/keys/agent/client.rs`, `src/auth.rs`, `src/client/mod.rs`, `src/channels/mod.rs`):

| Capability | `russh 0.64.1` Support | How Termivex Uses It |
| --- | --- | --- |
| Unix `SSH_AUTH_SOCK` (`ssh-agent`, 1Password, Bitwarden, `gpg-agent`) | **Built-in** (`AgentClient::connect_env` / `connect_uds`) | Connect via `SSH_AUTH_SOCK` (plus well-known 1Password / Bitwarden socket detection if `SSH_AUTH_SOCK` is unset) |
| Windows OpenSSH Agent Named Pipe (`\\.\pipe\openssh-ssh-agent`, 1Password, Bitwarden) | **Built-in** (`AgentClient::connect_named_pipe`) | Try `\\.\pipe\openssh-ssh-agent` first on Windows |
| Windows PuTTY Pageant | **Built-in** (`AgentClient::connect_pageant`) | Automatic fallback on Windows when OpenSSH pipe is unavailable |
| Agent Public-Key Auth | **Built-in** (`Handle::authenticate_publickey_with` + `AgentClient::dynamic()`) | Iterate agent identities (including OpenSSH certificates and RSA SHA-256/512) |
| SSH Agent Forwarding (`ssh -A`) | **Built-in** (`Channel::agent_forward(true)` + `Handler::server_channel_open_agent_forward`) | Bridge incoming forwarded agent channels bidirectionally to a fresh local agent stream — ONLY when `forward_agent == true` for that host |
| **FIDO2 Hardware Keys via SSH Agent** (`sk-ssh-ed25519@openssh.com`, `sk-ecdsa-sha2-nistp256@openssh.com`) | **Built-in** (`client.rs` encodes the 5-byte SK `flags + counter` signature trailer!) | Fully supported when the hardware key is loaded into `ssh-agent` / OpenSSH Agent / 1Password / Bitwarden (`ssh-add -K` or `ssh-add ~/.ssh/id_ed25519_sk`) |
| **Direct USB/CTAP2 FIDO2 signing without an agent** (raw `sk-*` key file on disk) | **Not supported in `russh 0.64.1`** (requires USB HID / CTAP2 via `libfido2` or pure-Rust CTAP2) | Detect `sk-*` private key files cleanly, surface a clear guidance message directing users to load them into their SSH Agent, and **do not hack around it**. Proposed future path: optional `ctap-hid-fido2` / `russh` custom `auth::Signer` once a clean cross-platform HID crate is evaluated. |

---

## 3. Architecture & Approach

### 3.1 Cross-Platform Agent Module (`crates/termivex-core/src/ssh_agent.rs`)
- **Unified Agent Discovery (`connect_system_agent()`):**
  - **Unix (Linux / macOS):**
    1. `SSH_AUTH_SOCK` environment variable (`AgentClient::connect_uds`).
    2. If `SSH_AUTH_SOCK` is unset, check well-known password-manager sockets on disk (1Password `~/.1password/agent.sock` / macOS Group Container socket, Bitwarden `~/.bitwarden-ssh-agent.sock`) so GUI-launched Termivex still finds 1Password/Bitwarden even when launched from a desktop launcher without shell env!
  - **Windows:**
    1. OpenSSH Agent named pipe `\\.\pipe\openssh-ssh-agent` (also used by 1Password & Bitwarden on Windows).
    2. Fallback to PuTTY **Pageant** (`AgentClient::connect_pageant()`).
- **Agent Inspection (`probe_agent_status()`):**
  - Returns `AgentStatus`:
    - `available: bool`
    - `source_label: String` (e.g., `"SSH_AUTH_SOCK"`, `"1Password Agent"`, `"OpenSSH Agent (Named Pipe)"`, `"PuTTY Pageant"`, or `"No SSH agent detected"`)
    - `identities: Vec<AgentKeyInfo>` (`algorithm`, `fingerprint`, `comment`, `is_hardware_key: bool` — flagged true for `sk-ssh-ed25519@openssh.com` / `sk-ecdsa-sha2-nistp256@openssh.com`!)
- **Agent Authentication (`authenticate_with_agent(&mut handle, username)`):**
  - Connects to the system agent, fetches `request_identities()`, and attempts `authenticate_publickey_with` for each identity (respecting `best_supported_rsa_hash` for RSA keys and passing `None` for Ed25519 / ECDSA / `sk-*` hardware keys!).
  - Returns `Ok(true)` on first accepted identity, or clear diagnostic error if no agent keys were accepted.
- **Bidirectional Agent Forwarding Bridge (`bridge_agent_forward_channel(channel)`):**
  - Strictly gated by `ClientHandler.allow_agent_forwarding: bool` (which is **false by default**!).
  - When `allow_agent_forwarding == false`, `server_channel_open_agent_forward` explicitly **rejects** (`reply.reject(...)`) any unexpected server request (defense in depth!).
  - When `allow_agent_forwarding == true`, opens a fresh local agent stream (`connect_system_agent_stream()`) and runs `tokio::io::copy_bidirectional` between `channel.into_stream()` and the local agent stream, closing cleanly when either side ends.
  - Requests `channel.agent_forward(true)` on the PTY session channel only when the host explicitly has `forward_agent == true`.

### 3.2 Host Auth Method & Backward-Compatible DB Schema (Requires Approval per Ground Rule #5)
- Add one backward-compatible boolean column to `hosts` via idempotent `ensure_column` migration:
  - `forward_agent INTEGER NOT NULL DEFAULT 0` (**strictly OFF by default!**)
- Extend `auth_method` string to support `"agent"` alongside `"password"` and `"key"`:
  - `"agent"` → authenticates exclusively via the local SSH Agent (and falls back to keyboard-interactive if server asks for 2FA).
  - `"key"` → if no vault key or identity file is matched (or for `~/.ssh/config` hosts), also automatically tries SSH Agent seamlessly (matching OpenSSH behavior!).
  - If a user attempts to connect with a local `sk-*` key file directly and no agent holds it, return a clear error explaining that FIDO2 hardware keys require loading into the SSH Agent (`ssh-add`).
- Add legacy DB & JSON regression tests verifying `forward_agent` defaults to `false` on all existing vaults and `.tvex`/`.tvault` backups.

### 3.3 UI Integration (`crates/termivex-app`)
1. **HostForm (`views/modals.rs`):**
   - Auth Method segmented control: **`Password`** | **`SSH Key`** | **`SSH Agent`**.
   - When **`SSH Agent`** is selected, displays live agent status (detected agent source + count of loaded keys, highlighting any FIDO2 `Hardware Key` badges) — no private key upload needed.
   - Inside the host settings card, add a **`SSH Agent Forwarding`** segmented toggle (**`Off`** default | **`On`**) with an explicit amber security warning banner whenever **`On`** is selected:
     > *"Warning: Agent forwarding allows any root user on the remote host to use your local SSH agent while connected. Enable only on trusted hosts."*
2. **Keychain View (`views/keychain.rs`):**
   - Add a sleek **`System SSH Agent`** section showing live connection status (`SSH_AUTH_SOCK` / 1Password / Bitwarden / OpenSSH Pipe / Pageant), a **Refresh** button, and the read-only list of loaded agent identities (algorithm, SHA-256 fingerprint, comment, and a crisp **`FIDO2 / HW`** badge for `sk-*` security keys!).

---

## 4. Files to Create / Modify

### New files
- `crates/termivex-core/src/ssh_agent.rs` — Cross-platform agent discovery (Unix UDS/1Password/Bitwarden, Windows Named Pipe & Pageant), `AgentStatus`, `AgentKeyInfo`, `authenticate_with_agent`, `bridge_agent_forward_channel`, `is_fido2_key_algorithm`, and unit tests (including Unix mock agent socket roundtrip test!).

### Modified files
- `crates/termivex-core/src/lib.rs` — expose `pub mod ssh_agent;`.
- `crates/termivex-core/src/db.rs` — backward-compatible `forward_agent` column (default `0` / `false`) + legacy migration regression test.
- `crates/termivex-core/src/ssh_manager.rs` — wire `"agent"` auth method, SSH config agent fallback, `ClientHandler::server_channel_open_agent_forward` (rejecting when `forward_agent == false`), `channel.agent_forward(true)` when enabled, and clean `sk-*` local-file guidance.
- `crates/termivex-core/src/importer/mod.rs`, `sync/merge.rs`, `sync/git.rs`, `vault_transfer.rs` — add `forward_agent: false` default to `HostInput` / `HostConfig` equality.
- `crates/termivex-app/src/app_models.rs`, `views/hosts.rs`, `views/modals.rs`, `views/keychain.rs`, `main.rs` — Auth Method `"agent"` option, Agent Forwarding toggle + warning in HostForm, and System SSH Agent live identity list in Keychain view.
- `README.md` & `CHANGELOG.md` — document SSH Agent, Agent Forwarding, and FIDO2 hardware key support (including the direct-USB gap note).

---

## 5. Dependencies & Platform Coverage

- **New external crates:** **Zero!** (`russh 0.64.1` already ships Unix UDS, Windows Named Pipe, Windows Pageant, `AgentClient`, `agent_forward`, and SK signature encoding.)
- **Cross-platform:**
  - **Linux & macOS:** `SSH_AUTH_SOCK` + 1Password/Bitwarden socket auto-discovery + Agent Forwarding + FIDO2 via agent.
  - **Windows:** OpenSSH Agent Named Pipe (`\\.\pipe\openssh-ssh-agent`, compatible with 1Password & Bitwarden) + PuTTY Pageant fallback + Agent Forwarding + FIDO2 via agent.

---

## 6. Open Questions (Please Confirm Before Coding)

1. **Backward-compatible `hosts` column:** Oke tambah 1 kolom `forward_agent INTEGER NOT NULL DEFAULT 0` (selalu OFF untuk host lama & backup `.tvex`/`.tvault`) lewat migrasi idempoten?
2. **FIDO2 / YubiKey scope:** Sesuai hasil verifikasi `russh 0.64.1`, kita dukung penuh FIDO2 (`sk-ssh-ed25519@openssh.com` / `sk-ecdsa-sha2-nistp256@openssh.com`) lewat SSH Agent + tampilkan pesan jelas kalau user coba muat file key `sk-*` langsung tanpa agent (tanpa hack native `libfido2`). Oke bro?
