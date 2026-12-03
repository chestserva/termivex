# Feature Plan: Import from Other SSH Clients

- **Roadmap item:** Phase 1, Feature 1 — Import from other SSH clients
- **Planned branch:** `feat/ssh-client-import` (not created yet — awaiting approval)
- **Status:** Draft plan — awaiting review and schema approval before implementation

---

## 1. Goal

Allow users migrating from OpenSSH (`~/.ssh/config`), PuTTY, MobaXterm, or WindTerm to import their hosts, groups/folders, jump-host chains, and SSH keys into the Termivex Vault through a guided, previewable, idempotent import wizard with dry-run support and a clear summary report.

---

## 2. Verified Source Formats

Per Ground Rule #9, every format below was verified against official documentation and real-world samples. No formats are guessed.

| Source | Input format(s) | Verified details | Credentials / Keys |
| :--- | :--- | :--- | :--- |
| **OpenSSH Config** | `~/.ssh/config` (default) or user-selected file | Supports `Include` (glob & relative to `~/.ssh` or current file, cycle-guarded), `Host` blocks with multiple patterns, `!negation`, wildcards (`*`, `?`) applied with OpenSSH first-match-wins precedence, `#` comments, quoted values, `Key=Value` & `Key Value`, `HostName`, `User`, `Port`, `IdentityFile` (`~` expanded), `ProxyJump` (single & comma-separated chains), `ProxyCommand`. | OpenSSH PEM keys via `IdentityFile`. No passwords in format. |
| **PuTTY** | Windows `.reg` export (`HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\<name>`) **and** Linux/macOS `~/.putty/sessions/` folder | Session names are URL percent-encoded (e.g. `My%20Server`). `.reg` files may be **UTF-16 LE with BOM** or UTF-8; `PortNumber` is `dword:xxxxxxxx` (hex) in `.reg` and base-10 in `~/.putty/sessions/`. Strings in `.reg` unescape `\\` and `\"`. Skips `Default%20Settings` and non-SSH protocols (`Protocol != "ssh"`). | `PublicKeyFile`: OpenSSH PEM supported; `.ppk` files are detected and flagged with an actionable warning (`convert via puttygen -O private-openssh`). No plaintext passwords stored by PuTTY. |
| **MobaXterm** | `.mxtsessions` (or `MobaXterm.ini` `[Bookmarks*]` sections) | INI sections `[Bookmarks]`, `[Bookmarks_1]`, … with `SubRep=<folder\subfolder>` (mapped to Termivex `HostGroup`) and `ImgNum` (ignored). Session lines follow `Label= #<icon>#<proto>%<host>%<port>%<user>%…`. Protocol `0` = SSH; non-SSH protocols (RDP, VNC, Telnet, Serial, etc.) are skipped with a clear reason. Handles CRLF and UTF-8/CP1252 lossy decoding. `<default>` username falls back to current OS user / `root`. | MobaXterm does not export plaintext passwords in `.mxtsessions`. |
| **WindTerm** | `user.sessions` (JSON array) | Flat-keyed JSON objects: `session.protocol == "SSH"` (skip Telnet/Serial/Shell/Local), `session.label`, `session.target` (parses both `host` and `user@host`), `session.port` (default `22`), `session.group` (mapped to `HostGroup`). | WindTerm encrypts passwords/keys separately outside `user.sessions`. |
| **Termius** | **Skipped (documented)** | Verified: Termius has **no built-in UI export** to local SSH config, JSON, or CSV (local store is encrypted Electron IndexedDB). The official legacy `termius-cli` provides `termius export-ssh-config`, which outputs standard OpenSSH config directly importable via our **OpenSSH Config** source. We will note this tip in the wizard UI and README rather than building an undocumented DB scraper. | N/A |

---

## 3. Architecture & Approach

### 3.1 Core Engine (`crates/termivex-core/src/importer/`)

Create a dedicated, UI-agnostic `importer` module:

```text
crates/termivex-core/src/importer/
├── mod.rs          # Unified types, duplicate detection, two-pass ProxyJump resolver, dry-run & VaultDb commit
├── ssh_config.rs   # Full OpenSSH config parser (Include, wildcards, quoting, comments, ProxyJump, ProxyCommand)
├── putty.rs        # PuTTY .reg (UTF-8 & UTF-16 LE) + ~/.putty/sessions/ directory parser
├── mobaxterm.rs    # MobaXterm .mxtsessions / MobaXterm.ini [Bookmarks*] parser
└── windterm.rs     # WindTerm user.sessions JSON parser
```

**Core data flow:**

1. **Parse → `ImportPreview`:**
   - Each parser yields `Vec<ImportCandidate>` plus `Vec<ImportSkippedItem>` (e.g. non-SSH protocol, `Default Settings`, wildcard-only template) and non-fatal `warnings`.
   - `ImportCandidate` carries: `source_id`, `label`, `address`, `port`, `username`, `group_name`, `tags`, `identity_file_path`, `proxy_jump` (alias or `user@host:port`), `proxy_command`, `password: Option<String>` (never logged or displayed), `key_warning: Option<String>`.
2. **Duplicate Detection:**
   - Normalize `(address.trim().to_ascii_lowercase(), port, username.trim())`.
   - Compare against existing `VaultDb::list_host_summaries()` **and** earlier selected candidates in the same batch.
   - Duplicates are tagged `DuplicateStatus::ExistingInVault { existing_label }` or `DuplicateStatus::DuplicateInBatch` and **unchecked by default** in the preview UI so importing the same source twice creates **zero duplicates**.
3. **Key Handling (`KeyImportMode`):**
   - `ImportIntoKeychain` (default): reads OpenSSH PEM file from `identity_file_path`, inspects fingerprint via `crypto::inspect_private_key`, reuses existing Keychain entry if SHA-256 fingerprint already exists (prevents duplicate keys), otherwise calls `VaultDb::import_ssh_key`, and links `host.ssh_key_id`. Passphrase-protected PEMs or `.ppk` files are flagged clearly without failing the host import.
   - `LinkByPath` *(requires approved schema addition below)*: stores `identity_file_path` on the host without copying the private key into the Vault DB; `ssh_manager::authenticate_single_hop` loads the key from disk on connect.
   - `SkipKeys`: imports host metadata only (`auth_method = "password"` or empty key).
4. **Two-Pass Execution (`execute_import`) & Dry-Run:**
   - Accepts `ImportOptions { dry_run: bool, key_mode: KeyImportMode, create_groups: bool, selected_indices: Vec<usize> }`.
   - When `dry_run == true`, performs all validation, duplicate checks, group/key resolution, and ProxyJump matching **without writing anything to `VaultDb`**, returning the exact `ImportReport` preview.
   - When `dry_run == false`:
     - Pass 1: create/resolve `HostGroup`s (reusing existing groups by case-insensitive name), import/dedupe keys, insert selected hosts (encrypting any password strictly via `VaultDb`'s ChaCha20-Poly1305 vault key).
     - Pass 2: resolve `proxy_jump` aliases to their newly created or existing Vault `jump_host_id` and update those hosts.
   - Returns `ImportReport { dry_run, imported, skipped, failed, keys_imported, groups_created, items: Vec<ImportItemOutcome> }`.
5. **Reuse in `pty_manager`:**
   - Delegate `pty_manager::parse_user_ssh_config()` to `importer::ssh_config` so the live `~/.ssh/config` section in the Hosts view also benefits from `Include`, wildcard inheritance, and `ProxyJump` parsing.

### 3.2 Desktop UI Wizard (`crates/termivex-app`)

Add a 3-step modal (`ActiveModal::ImportHosts(ImportHostsModal)`) accessible from a **"Import Clients"** button in the Hosts view header (keeping the sidebar's encrypted `.tvex` Vault `Import` button distinct and intact):

1. **Step 1 — Pick Source:**
   - Source cards: **OpenSSH Config**, **PuTTY**, **MobaXterm**, **WindTerm** (plus a subtle note for Termius users: *"Export via `termius export-ssh-config` and import with OpenSSH Config"*).
   - Auto-detects default local paths where available (`~/.ssh/config`, `~/.putty/sessions/`) and offers a native async file/folder picker (`cx.prompt_for_paths`).
2. **Step 2 — Preview & Options:**
   - Scrollable table/list of discovered hosts with checkboxes, `New` / `Duplicate` / `Jump` / `Key` / `Warning` badges, quick actions (`Select All New`, `Deselect All`).
   - Controls for **Key Handling** (`Import into Keychain` / `Link by Path` / `Skip`), **Create Groups from Folders** toggle, **Dry Run** button, and primary **Import N Hosts** button.
3. **Step 3 — Summary Report:**
   - Counts banner (`Imported`, `Skipped`, `Failed`, `Keys`, `Groups`), Dry-Run indicator if applicable (with a direct "Run Actual Import" button), and scrollable per-host outcome list with exact reasons.

---

## 4. Files to Create / Modify

### New files
- `crates/termivex-core/src/importer/mod.rs`
- `crates/termivex-core/src/importer/ssh_config.rs`
- `crates/termivex-core/src/importer/putty.rs`
- `crates/termivex-core/src/importer/mobaxterm.rs`
- `crates/termivex-core/src/importer/windterm.rs`
- `crates/termivex-app/src/views/import_wizard.rs` (keeps `modals.rs` clean and maintainable)

### Modified files
- `crates/termivex-core/src/lib.rs` (expose `pub mod importer;`)
- `crates/termivex-core/src/pty_manager.rs` (delegate `parse_user_ssh_config` to `importer::ssh_config`)
- `crates/termivex-core/src/db.rs` *(if schema migration approved: nullable `identity_file_path` + `proxy_command` on `hosts`, plus `find_ssh_key_by_fingerprint` / `find_group_by_name` helpers)*
- `crates/termivex-core/src/ssh_manager.rs` *(if schema migration approved: support `identity_file_path` and `proxy_command` on Vault `HostConfig`)*
- `crates/termivex-app/src/app_models.rs` (`ImportHostsModal`, `ActiveModal::ImportHosts`)
- `crates/termivex-app/src/views/mod.rs`, `hosts.rs`, `modals.rs` (wire Import Clients button & modal)
- `README.md` & `CHANGELOG.md` (document SSH client import feature & supported formats)

---

## 5. Dependencies

**Zero new crates required** for the baseline implementation:
- `serde` / `serde_json` (already in workspace) — WindTerm `user.sessions` JSON parsing.
- `russh` (already in workspace) — OpenSSH key inspection & fingerprint deduplication.
- Glob matching for `Include` and URL percent-decoding for PuTTY session names are small (~25 LOC each), pure Rust, and covered directly by unit tests.

*(Optional)* If live Windows Registry scanning for PuTTY (`HKCU\Software\SimonTatham\PuTTY\Sessions`) is desired in addition to `.reg` file import, we could add `winreg = "0.55"` under `[target.'cfg(windows)'.dependencies]` (MIT license, actively maintained). See Open Question #2 below.

---

## 6. On-Disk Format & Schema Impact (Requires Approval)

Per Ground Rule #5, **no on-disk format changes will be made without your explicit approval**.

Currently, the `hosts` table in `vault.db` has `ssh_key_id TEXT` (referencing an encrypted key in `ssh_keys`), but **no `identity_file_path` column** and **no `proxy_command` column**.

To support:
1. **"Link by path"** key mode (roadmap requirement: *"Keys referenced by path are imported into the Keychain or linked, with the user's choice"*), and
2. Importing `~/.ssh/config` hosts that rely on `ProxyCommand` (such as Cloudflare Tunnel `cloudflared access ssh`),

I propose adding two **nullable, backwards-compatible columns** to `hosts`:
- `identity_file_path TEXT` (default `NULL`)
- `proxy_command TEXT` (default `NULL`)

Migration & compatibility plan:
- Idempotent startup migration checking `PRAGMA table_info(hosts)` and running `ALTER TABLE hosts ADD COLUMN ...` only if absent.
- `#[serde(default)]` on `HostConfig`, `HostSummary`, and `HostInput` so all existing `.tvex` and legacy `.tvault` backups deserialize identically without changes.
- Automated regression test opening a v0.3.1-schema SQLite database and a v0.3.1 `.tvex` backup and verifying seamless migration and loading.

---

## 7. Cross-Platform Coverage

- **Linux, Windows, macOS:** All 4 parsers (OpenSSH config, PuTTY `.reg` + `~/.putty/sessions/`, MobaXterm `.mxtsessions`, WindTerm `user.sessions`) work identically on all three OSes — including importing a Windows `.reg` (UTF-16 LE) or `.mxtsessions` file on Linux/macOS.
- Path expansion handles both `HOME` (Unix) and `USERPROFILE` (Windows) as well as `/` and `\` separators.

---

## 8. Test Plan

- **OpenSSH config fixtures:** `Include` (relative, glob, missing file, circular include guard), wildcards (`Host *`, `Host *.prod`, `!excluded`), inline/full-line comments, quoted `IdentityFile` paths with spaces, `Key=Value` vs `Key Value`, multi-alias `Host a b`, `ProxyJump` chains, `ProxyCommand`.
- **PuTTY fixtures:** UTF-16 LE BOM `.reg` export, UTF-8 `.reg` export, hex `PortNumber=dword:000008ae` (`2222`), URL-encoded session names (`Prod%20Web%20%231`), `~/.putty/sessions/` folder, skipping `Default%20Settings` and `Protocol=telnet`, `.ppk` warning.
- **MobaXterm fixtures:** `[Bookmarks]` + `[Bookmarks_1]` with nested `SubRep=Prod\EU`, SSH `#109#0%...`, skipping RDP/VNC/Serial, `<default>` username fallback, CRLF line endings.
- **WindTerm fixtures:** `user.sessions` array with `user@host` vs bare `host`, `session.group`, custom `session.port`, skipping `Telnet`/`Local`/`Shell`.
- **Engine integration tests (`VaultDb::open_for_tests`):**
  - Dry-run leaves DB 100% untouched.
  - Importing the same source twice produces 0 duplicates on the second run.
  - Key fingerprint deduplication (3 hosts referencing the same PEM key → 1 key in Keychain).
  - Two-pass `ProxyJump` linking (`web` → `bastion` imported in reverse order still links `jump_host_id`).
  - Legacy v0.3.1 DB & `.tvex` backup backward-compatibility test (if schema migration is approved).
- Full gate: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.

---

## 9. Open Questions (Please Confirm Before Coding)

1. **Schema migration approval:** OK to add nullable `identity_file_path` and `proxy_command` columns to `hosts` (with idempotent migration + `#[serde(default)]` + legacy DB/`.tvex` regression test) so *"Link by path"* and `~/.ssh/config` `ProxyCommand` hosts work natively in Vault?
2. **PuTTY on Windows — live Registry vs `.reg` file:** Should we support **file-based import** (`.reg` export + `~/.putty/sessions/` folder, zero new crates) first, or also add `winreg` (`cfg(windows)`, MIT) to auto-detect live Windows Registry PuTTY sessions directly?
3. **Passphrase-protected PEM keys during import:** When an `IdentityFile` on disk is encrypted with a passphrase, should the wizard (a) skip importing that key with a warning and link/flag it for manual Keychain import, or (b) add an inline passphrase prompt inside the wizard preview?
