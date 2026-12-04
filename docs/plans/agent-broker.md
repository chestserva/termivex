# Plan: Phase A — AI Agent Broker Foundation (`feat/agent-broker`)

> Implements Phase A of `termivex-ai-agent-spec.md`. Provides the full zero-trust broker, policy engine, risk guard, secret redaction, encrypted audit log, native GPUI approval dialog, global kill switch, local user-only RPC server, and lightweight `tvx` CLI binary — fully verifiable without any external LLM or API key.

## Security Invariants

1. **Credentials never leave `termivex-core`**: Agents receive only a short-lived random 256-bit `TERMIVEX_AGENT_TOKEN` scoped to one session. SSH keys, passwords, keyring secrets, and vault files are never returned to the agent.
2. **Default-deny per host**: Every Vault host defaults to `agent_access = "none"` (completely invisible to agents — `list_hosts` omits it and direct calls fail as not found).
3. **Production cap**: Hosts carrying a `production` or `prod` tag are capped at `ask` maximum; `auto` is rejected both in UI and in the core policy engine.
4. **No shell-chaining bypass in `read-only`**: The read-only allowlist rejects shell metacharacters (`;`, `&&`, `||`, `|`, `` ` ``, `$(`, `>`, `<`, newlines) before command inspection; any chained or non-allowlisted command is denied outright on `read-only` hosts (raise the host to `ask` to get an approval path).
5. **Risk guard is UX defense-in-depth, not the sole boundary**: Destructive patterns (`rm -rf`, `mkfs`, `dd`, `shred`, `shutdown`/`reboot`, firewall edits, `chmod/chown -R`, `sshd_config`/`authorized_keys`, package removal, `DROP`/`TRUNCATE`/`DELETE` without `WHERE`, `docker system prune`/`kubectl delete`/`terraform destroy`, `curl | sh`, `sudo su`/`eval`/`base64 -d | sh`, writes under `/etc`) always force explicit native approval at every level.
6. **Native approval dialog with fail-closed timeout**: Approval requests block on a `oneshot::channel` with a 120-second timeout that automatically denies if unanswered.
7. **Output redaction & path denylist**: Private keys, cloud/git/chat/JWT tokens, and `password=`/`secret=`/`token=`/`.env` values are replaced with `[REDACTED by Termivex]` before returning to the agent. `read_file` enforces an extensible path denylist (`~/.ssh/*`, `/etc/shadow`, `*.pem`, `*.key`, `.env*`, Termivex vault/backup files).
8. **Instant Kill Switch**: Global shortcut (`Ctrl+Shift+K` / `Cmd+Shift+K`) and top-bar button revoke all session tokens, deny pending approvals, and cancel in-flight remote commands immediately.

## Modules & Files

### 1. Core Engine (`crates/termivex-core/src/agent/`)
- `policy.rs`: `AgentAccessLevel`, production cap, strict read-only allowlist, risk guard pattern detector, sensitive path denylist, `evaluate_command_policy`.
- `redaction.rs`: `redact_secrets`, `truncate_output`, `sha256_hex`, fixture tests covering PEM keys, AWS/GitHub/Slack/JWT/API tokens, and `.env` secrets.
- `protocol.rs`: Wire request/response types for all 9 broker tools (`list_hosts`, `check_access`, `host_status`, `run`, `run_many`, `read_file`, `propose_edit`, `docker`, `audit_tail`), plus `AgentApprovalPrompt` & `AgentApprovalDecision`.
- `broker.rs`: `AgentBroker`, `AgentSession`, `AgentExecutor` trait + `RealSshAgentExecutor` (reusing `SshManager`, `SftpManager`, `server_status`, `docker`), unified diff builder + `<file>.termivex-bak.<timestamp>` backup on `propose_edit`, cancellation generation counter for Kill Switch, and encrypted Vault audit recording.
- `rpc.rs`: Local user-only RPC server (`0600` Unix domain socket on Linux/macOS; owner-only authenticated loopback/pipe on Windows) + async client for `tvx`.

### 2. Vault DB (`crates/termivex-core/src/db.rs`)
- Idempotent forward migration adding `agent_access TEXT NOT NULL DEFAULT 'none'` to `hosts` (backward-compatible with existing vaults and `.tvex`/`.tvault` transfers).
- New `agent_audit_log` table with encrypted command/path payloads (`VaultCrypto`), queryable and exportable as JSON.
- Bulk access update helper `set_hosts_agent_access_by_tag` and per-host `set_host_agent_access`.

### 3. CLI Adapter (`crates/termivex-cli`, binary `tvx`)
- Lightweight pure-Rust binary (zero GPUI dependency) invoking all 9 broker tools over the local RPC socket using `TERMIVEX_AGENT_TOKEN` (and optional `TERMIVEX_BROKER_ADDR`).

### 4. Desktop UI (`crates/termivex-app`)
- Native **Agent Approval Dialog** modal (`Allow Once`, `Allow Exact for Session`, `Deny`, `Deny + Stop Agent`) displaying host(s), tags, `PROD` badge, exact command or unified diff, risk flags, and agent reason.
- **Global Kill Switch** (`Ctrl+Shift+K` / `Cmd+Shift+K` + title-bar danger button when sessions are active).
- **Agent Broker** sidebar view (`NavSection::Agents`): per-host & bulk-by-tag access level matrix, active session manager + **Open Test Agent Shell** (injects `TERMIVEX_AGENT_TOKEN` and `tvx` directory into `PATH`), and searchable Audit Log viewer with JSON export.
- Per-host `Agent Access` selector in `HostForm`.

## Verification Plan
- Unit tests: policy matrix (all 5 levels + production cap + shell-chaining rejection), risk guard patterns, path denylist, secret redaction fixtures, unified diff builder, DB migration & encrypted audit log.
- Integration test (scripted fake agent): spins up `AgentBroker` + local RPC server + `MockAgentExecutor` + automated approval responder; executes a scripted multi-step fake agent scenario (`list_hosts`, `check_access`, `host_status`, `read_file` allowed + denied path, `run` read-only + approval + exact-session reuse + risk guard, `run_many`, `propose_edit` diff + backup, `docker`, `audit_tail`, and Kill Switch token revocation).
- Workspace gates: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build --workspace`.
