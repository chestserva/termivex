//! Bounded, timeout-enforced, orphan-free command catalog probing & caching.
//!
//! Lifecycle guarantees:
//! - At most `MAX_CONCURRENT_PROBES` (2) probes run concurrently per process.
//! - Hard `10s` timeout per probe (configurable for tests).
//! - Unix child processes run in their own process group (`process_group(0)`) so `kill_process_tree`
//!   terminates the entire subtree and leaves zero orphan descendants.
//! - Cache key: `(harness_id, binary_path, version, cwd, root_mtimes_fingerprint)`.

use crate::agent::commands::skills::{
    compute_roots_fingerprint, resolve_skill_roots, scan_claude_commands_fallback, scan_skill_roots,
};
use crate::agent::commands::sources::{CommandCatalogSource, source_for_profile};
use crate::agent::commands::{CommandCatalog, SlashCommand, merge_catalog};
use crate::agent::manifest::CommandProfile;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const MAX_CONCURRENT_PROBES: usize = 2;
pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Simple synchronous bounded semaphore so blocking probe threads never exceed 2 concurrent runs.
struct ProbeSemaphore {
    state: Mutex<usize>,
    cv: Condvar,
}

impl ProbeSemaphore {
    const fn new(max: usize) -> Self {
        Self {
            state: Mutex::new(max),
            cv: Condvar::new(),
        }
    }

    fn acquire(&self) -> ProbePermit<'_> {
        let mut avail = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while *avail == 0 {
            avail = self.cv.wait(avail).unwrap_or_else(|e| e.into_inner());
        }
        *avail -= 1;
        ProbePermit { sem: self }
    }
}

struct ProbePermit<'a> {
    sem: &'a ProbeSemaphore,
}

impl Drop for ProbePermit<'_> {
    fn drop(&mut self) {
        let mut avail = self.sem.state.lock().unwrap_or_else(|e| e.into_inner());
        *avail += 1;
        self.sem.cv.notify_one();
    }
}

static PROBE_SEMAPHORE: OnceLock<ProbeSemaphore> = OnceLock::new();

fn global_probe_semaphore() -> &'static ProbeSemaphore {
    PROBE_SEMAPHORE.get_or_init(|| ProbeSemaphore::new(MAX_CONCURRENT_PROBES))
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CatalogCacheKey {
    pub harness_id: String,
    pub binary_path: PathBuf,
    pub version: String,
    pub cwd: PathBuf,
    pub root_fingerprint: String,
}

#[derive(Debug, Clone)]
pub struct ProbeRequest {
    pub harness_id: String,
    pub binary_path: Option<PathBuf>,
    pub version: String,
    pub cwd: Option<PathBuf>,
    pub profile: CommandProfile,
    pub all_profiles: HashMap<String, CommandProfile>,
    pub timeout: Duration,
}

/// Kill a spawned child and its entire process group so no orphan descendants survive.
pub fn kill_process_tree(child: &mut Child) {
    #[cfg(unix)]
    {
        let pid = child.id() as libc::pid_t;
        if pid > 0 {
            unsafe {
                // Signal the entire process group (-pid)
                libc::kill(-pid, libc::SIGTERM);
            }
            std::thread::sleep(Duration::from_millis(40));
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Spawn a probe process in its own process group, feed `stdin_lines`, read stdout until
/// `source.observe_line` returns `Some(cmds)` or `timeout` elapses, then cleanly terminate.
pub fn run_bounded_probe(
    binary_path: &PathBuf,
    args: &[String],
    cwd: Option<&PathBuf>,
    stdin_lines: &[String],
    close_stdin_immediately: bool,
    timeout: Duration,
    source: &mut dyn CommandCatalogSource,
) -> Vec<SlashCommand> {
    let _permit = global_probe_semaphore().acquire();

    let mut cmd = Command::new(binary_path);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(dir) = cwd
        && dir.is_dir()
    {
        cmd.current_dir(dir);
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let Ok(mut child) = cmd.spawn() else {
        return Vec::new();
    };

    let mut stdin_opt = child.stdin.take();
    if let Some(ref mut stdin) = stdin_opt {
        for line in stdin_lines {
            let _ = writeln!(stdin, "{line}");
        }
        let _ = stdin.flush();
    }
    if close_stdin_immediately {
        drop(stdin_opt.take());
    }

    let stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            kill_process_tree(&mut child);
            return Vec::new();
        }
    };

    // Read stdout lines on a worker thread so we can enforce a hard wall-clock timeout
    // even if a misbehaving CLI blocks forever without writing a newline.
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    let deadline = Instant::now() + timeout;
    let mut discovered: Vec<SlashCommand> = Vec::new();
    let mut got_catalog = false;

    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let remaining = (deadline - now).min(Duration::from_millis(120));
        match rx.recv_timeout(remaining) {
            Ok(line) => {
                if let Some(cmds) = source.observe_line(&line) {
                    discovered = cmds;
                    got_catalog = true;
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if child.try_wait().ok().flatten().is_some() {
                    // Drain any final buffered lines then stop
                    while let Ok(line) = rx.try_recv() {
                        if let Some(cmds) = source.observe_line(&line) {
                            discovered = cmds;
                            got_catalog = true;
                        }
                    }
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    drop(stdin_opt);
    kill_process_tree(&mut child);

    if got_catalog { discovered } else { Vec::new() }
}

/// Perform full at-rest discovery (live CLI probe + disk skill scan + merge) for a harness.
pub fn discover_command_catalog(req: &ProbeRequest) -> CommandCatalog {
    let home_dir = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf());
    let project_dir = req.cwd.as_deref();
    let skill_roots = resolve_skill_roots(
        &req.harness_id,
        &req.profile,
        &req.all_profiles,
        home_dir.as_deref(),
        project_dir,
    );
    let fingerprint = compute_roots_fingerprint(&skill_roots);

    let mut agent_cmds: Vec<SlashCommand> = Vec::new();
    let should_probe = matches!(req.profile.at_rest.as_str(), "probe" | "session-warmup")
        && req.profile.source != "none";

    if should_probe && let Some(bin) = &req.binary_path {
        let mut source = source_for_profile(&req.harness_id, &req.profile.source);
        let cwd_str = req
            .cwd
            .as_deref()
            .and_then(|p| p.to_str())
            .unwrap_or(".")
            .to_string();

        agent_cmds = match req.profile.source.as_str() {
            "claude-initialize" => {
                let args: Vec<String> = vec![
                    "-p".into(),
                    "--input-format".into(),
                    "stream-json".into(),
                    "--output-format".into(),
                    "stream-json".into(),
                    "--verbose".into(),
                ];
                let req_line = serde_json::json!({
                    "type": "control_request",
                    "request_id": "tvx-command-discovery",
                    "request": { "subtype": "initialize" }
                })
                .to_string();
                run_bounded_probe(
                    bin,
                    &args,
                    req.cwd.as_ref(),
                    &[req_line],
                    true,
                    req.timeout,
                    source.as_mut(),
                )
            }
            "acp" => {
                let args = if req.profile.acp_args.is_empty() {
                    vec!["acp".to_string()]
                } else {
                    req.profile.acp_args.clone()
                };
                let init_line = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": {
                        "protocolVersion": 1,
                        "clientCapabilities": {},
                        "clientInfo": { "name": "termivex", "version": env!("CARGO_PKG_VERSION") }
                    }
                })
                .to_string();
                let new_sess_line = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "session/new",
                    "params": { "cwd": cwd_str, "mcpServers": [] }
                })
                .to_string();
                // Keep stdin open until `available_commands_update` arrives (OpenCode 2.4+ exits early if stdin closes)
                run_bounded_probe(
                    bin,
                    &args,
                    req.cwd.as_ref(),
                    &[init_line, new_sess_line],
                    false,
                    req.timeout,
                    source.as_mut(),
                )
            }
            "pi-rpc" => {
                let args = vec!["--mode".to_string(), "rpc".to_string()];
                let req_line = serde_json::json!({
                    "id": "tvx-1",
                    "type": "get_commands"
                })
                .to_string();
                run_bounded_probe(
                    bin,
                    &args,
                    req.cwd.as_ref(),
                    &[req_line],
                    true,
                    req.timeout,
                    source.as_mut(),
                )
            }
            "codex-app-server" => {
                let args = vec!["app-server".to_string()];
                let init_line = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": { "clientInfo": { "name": "termivex", "version": env!("CARGO_PKG_VERSION") } }
                })
                .to_string();
                let inited_line = serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": "initialized"
                })
                .to_string();
                let skills_line = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "skills/list",
                    "params": {}
                })
                .to_string();
                run_bounded_probe(
                    bin,
                    &args,
                    req.cwd.as_ref(),
                    &[init_line, inited_line, skills_line],
                    false,
                    req.timeout,
                    source.as_mut(),
                )
            }
            _ => Vec::new(),
        };
    }

    // Claude fallback: scan `.claude/commands/**/*.md` if live probe returned nothing
    if req.harness_id == "claude-code" && agent_cmds.is_empty() {
        agent_cmds = scan_claude_commands_fallback(home_dir.as_deref(), project_dir);
    }

    let scanned_skills = if !req.profile.disables_scanned_skills
        && (req.profile.keep_scanned_skills || agent_cmds.is_empty())
    {
        scan_skill_roots(&skill_roots)
    } else {
        Vec::new()
    };

    merge_catalog(
        &req.harness_id,
        &req.profile,
        agent_cmds,
        scanned_skills,
        fingerprint,
    )
}

/// Thread-safe in-memory cache for discovered command catalogs keyed by
/// `(harness_id, binary_path, version, cwd, root_fingerprint)`.
#[derive(Debug, Default, Clone)]
pub struct CatalogCache {
    inner: Arc<Mutex<HashMap<CatalogCacheKey, CommandCatalog>>>,
}

impl CatalogCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: &CatalogCacheKey) -> Option<CommandCatalog> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .cloned()
    }

    pub fn insert(&self, key: CatalogCacheKey, catalog: CommandCatalog) {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > 64 {
            map.clear();
        }
        map.insert(key, catalog);
    }
}
