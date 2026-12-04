//! End-to-end: the real `tvx` binary invoked as `ssh`/`scp` through guard symlinks, talking to
//! a live broker RPC server. A fake "real" ssh/scp stands in for OpenSSH so the test stays
//! offline: it answers `-G` like OpenSSH (with one config alias) and otherwise reports that it
//! ran.
#![cfg(unix)]

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use termivex_core::agent::rpc::{ENV_AGENT_TOKEN, ENV_BROKER_ADDR};
use termivex_core::agent::ssh_guard::ENV_GUARD_DIR;
use termivex_core::agent::{AgentBroker, InteractiveAgentApprover, RealSshAgentExecutor};
use termivex_core::db::{HostInput, VaultDb};
use termivex_core::events::{EventBus, NoopAuthPrompter, StrictRejectVerifier};

fn host(db: &VaultDb, label: &str, address: &str, access: &str) {
    db.save_host(HostInput {
        id: None,
        label: label.into(),
        address: address.into(),
        port: 22,
        username: "root".into(),
        auth_method: "key".into(),
        password: None,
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
        agent_access: access.into(),
    })
    .unwrap();
}

fn write_script(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run(program: &str, args: &[&str], guard: &Path, fake: &Path, env: &[(&str, &str)]) -> Run {
    let mut cmd = Command::new(guard.join(program));
    cmd.args(args)
        .env_clear()
        .env("PATH", format!("{}:{}", guard.display(), fake.display()))
        .env(ENV_GUARD_DIR, guard);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

#[test]
fn guard_blocks_vault_hosts_and_passes_everything_else_through() {
    let dir = std::env::temp_dir().join(format!("tvx-guard-{}", uuid::Uuid::new_v4()));
    let guard = dir.join("guard-bin");
    let fake = dir.join("real-bin");
    std::fs::create_dir_all(&guard).unwrap();
    std::fs::create_dir_all(&fake).unwrap();

    let tvx = PathBuf::from(env!("CARGO_BIN_EXE_tvx"));
    for p in ["ssh", "scp"] {
        symlink(&tvx, guard.join(p)).unwrap();
    }
    // Fake OpenSSH: `-G` prints effective config (alias `webalias` -> Vault IP), else "ran".
    write_script(
        &fake.join("ssh"),
        r#"#!/bin/sh
if [ "$1" = "-G" ]; then
  shift
  for a in "$@"; do case "$a" in -*) ;; *) dest="$a"; break;; esac; done
  h="${dest#*@}"
  [ "$h" = "webalias" ] && h="203.0.113.50"
  echo "hostname $h"
  echo "proxyjump none"
  exit 0
fi
echo "REAL-SSH-RAN $*"
"#,
    );
    write_script(&fake.join("scp"), "#!/bin/sh\necho \"REAL-SCP-RAN $*\"\n");

    let rt = tokio::runtime::Runtime::new().unwrap();
    let db = Arc::new(VaultDb::open_for_tests(dir.join("vault.sqlite3")).unwrap());
    host(&db, "vault-web", "203.0.113.50", "read-only");
    host(&db, "hidden-db", "198.51.100.7", "none");
    let events = EventBus::new();
    let broker = Arc::new(AgentBroker::new(
        db.clone(),
        Arc::new(RealSshAgentExecutor::new(
            db.clone(),
            Arc::new(StrictRejectVerifier),
            Arc::new(NoopAuthPrompter),
        )),
        Arc::new(InteractiveAgentApprover::new(events)),
    ));
    let (_sid, token) = broker.create_session("guard e2e");
    let sock = termivex_core::agent::rpc::start_broker_rpc_server(
        rt.handle(),
        broker,
        Some(dir.join("broker.sock")),
    )
    .unwrap();
    let sock_s = sock.to_string_lossy().to_string();
    let env = [
        (ENV_AGENT_TOKEN, token.as_str()),
        (ENV_BROKER_ADDR, sock_s.as_str()),
    ];

    // Vault host by address -> blocked with guidance, real ssh never runs.
    let r = run(
        "ssh",
        &["-p", "22", "root@203.0.113.50", "uptime"],
        &guard,
        &fake,
        &env,
    );
    assert_eq!(r.code, 255, "{}", r.stderr);
    assert!(
        r.stderr.contains("vault-web") && r.stderr.contains("tvx run"),
        "{}",
        r.stderr
    );
    assert!(!r.stdout.contains("REAL-SSH-RAN"));

    // ~/.ssh/config alias resolved through `ssh -G` -> blocked.
    let r = run("ssh", &["webalias"], &guard, &fake, &env);
    assert_eq!(r.code, 255, "{}", r.stderr);

    // Host hidden from agents (None) -> blocked without revealing its label.
    let r = run("ssh", &["198.51.100.7"], &guard, &fake, &env);
    assert_eq!(r.code, 255, "{}", r.stderr);
    assert!(!r.stderr.contains("hidden-db"), "{}", r.stderr);

    // scp to a Vault host -> blocked; local-only colon paths are not remotes.
    let r = run(
        "scp",
        &["./a:b", "root@203.0.113.50:/tmp/"],
        &guard,
        &fake,
        &env,
    );
    assert_eq!(r.code, 255, "{}", r.stderr);

    // Non-Vault destinations pass straight through with the original args.
    let r = run("ssh", &["-T", "git@github.com"], &guard, &fake, &env);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert_eq!(r.stdout.trim(), "REAL-SSH-RAN -T git@github.com");
    let r = run("ssh", &["-V"], &guard, &fake, &env);
    assert_eq!(r.stdout.trim(), "REAL-SSH-RAN -V");

    // No agent token inside a guarded environment fails closed.
    let r = run(
        "ssh",
        &["git@github.com"],
        &guard,
        &fake,
        &[(ENV_BROKER_ADDR, sock_s.as_str())],
    );
    assert_eq!(r.code, 255, "{}", r.stderr);

    // Blocked attempts land in the audit log.
    let audit = db.list_agent_audit(50, None).unwrap();
    assert!(
        audit
            .iter()
            .filter(|a| a.policy_decision == "deny_direct_ssh")
            .count()
            >= 4
    );

    let _ = std::fs::remove_dir_all(&dir);
}
