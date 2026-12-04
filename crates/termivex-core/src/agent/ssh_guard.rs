//! Direct-SSH guard for agent sessions.
//!
//! Harnesses run local shell commands, so an agent in Full Access could `ssh user@vault-host`
//! straight past the broker (and its per-host access levels) whenever the user's own keys or
//! ssh-agent can log in. To close that path, every harness Termivex launches gets a private
//! directory first on `PATH` holding `ssh`, `scp` and `sftp` symlinks to the `tvx` binary.
//! `tvx` started under one of those names works out the real destination(s) and asks the
//! broker. Vault hosts are refused (agents must use `tvx run` / the MCP tools). Anything else
//! is handed to the real binary unchanged. `rsync`, `git` and other tools that start `ssh`
//! through `PATH` are covered as well.
//!
//! This is defense in depth, not a sandbox: an agent that calls `/usr/bin/ssh` by absolute
//! path, rewrites `PATH`, or opens sockets itself is not stopped by it.

use crate::db::HostSummary;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Program names `tvx` answers to as a guard shim.
pub const GUARDED_PROGRAMS: &[&str] = &["ssh", "scp", "sftp"];

/// Set in harness environments so the shim can skip its own directory when looking up the
/// real binary.
pub const ENV_GUARD_DIR: &str = "TVX_GUARD_DIR";

/// `ssh` options that consume the following argument (OpenSSH 9.x).
const SSH_OPTS_WITH_ARG: &str = "BbcDEeFIiJLlmOoPpQRSWw";
/// `scp` options that consume the following argument.
const SCP_OPTS_WITH_ARG: &str = "cDFiJloPSX";
/// `sftp` options that consume the following argument.
const SFTP_OPTS_WITH_ARG: &str = "BbcDFiJloPRSsX";

/// Strip `scheme://`, `user@`, `[ipv6]` brackets, `:port`/`:path` and a trailing `/path`
/// from an ssh-style destination, returning the bare host in lowercase.
pub fn bare_host(spec: &str) -> String {
    let mut s = spec.trim();
    for scheme in ["ssh://", "scp://", "sftp://"] {
        if let Some(rest) = s.strip_prefix(scheme) {
            s = rest;
            if let Some(i) = s.find('/') {
                s = &s[..i];
            }
        }
    }
    if let Some(i) = s.rfind('@') {
        s = &s[i + 1..];
    }
    if let Some(rest) = s.strip_prefix('[') {
        return rest.split(']').next().unwrap_or("").to_ascii_lowercase();
    }
    s.split(':').next().unwrap_or("").to_ascii_lowercase()
}

/// Split argv into `(option values for flags in `flags_of_interest`, positional args)`,
/// honouring options that take a value and `--`.
fn split_args<'a>(
    args: &'a [String],
    opts_with_arg: &str,
    flags_of_interest: &str,
) -> (Vec<&'a str>, Vec<&'a str>) {
    let mut values = Vec::new();
    let mut positional = Vec::new();
    let mut i = 0;
    let mut options_done = false;
    while i < args.len() {
        let a = args[i].as_str();
        if options_done || !a.starts_with('-') || a == "-" {
            positional.push(a);
            i += 1;
            continue;
        }
        if a == "--" {
            options_done = true;
            i += 1;
            continue;
        }
        // Clustered short flags: `-vp 22`, `-J jump`, `-Jjump`.
        let chars: Vec<char> = a[1..].chars().collect();
        let mut j = 0;
        while j < chars.len() {
            let c = chars[j];
            if opts_with_arg.contains(c) {
                let inline: String = chars[j + 1..].iter().collect();
                let value = if inline.is_empty() {
                    i += 1;
                    args.get(i).map(String::as_str).unwrap_or("")
                } else {
                    // Safe: `inline` is a suffix of `a`.
                    &a[a.len() - inline.len()..]
                };
                if flags_of_interest.contains(c) {
                    values.push(value);
                }
                break;
            }
            j += 1;
        }
        i += 1;
    }
    (values, positional)
}

fn jump_hosts(values: &[&str]) -> Vec<String> {
    values
        .iter()
        .flat_map(|v| v.split(','))
        .map(bare_host)
        .filter(|h| !h.is_empty() && h != "none")
        .collect()
}

/// Destinations an `ssh` invocation would connect to: the destination itself and `-J` jumps.
pub fn ssh_destinations(args: &[String]) -> Vec<String> {
    let (jumps, positional) = split_args(args, SSH_OPTS_WITH_ARG, "J");
    let mut out = jump_hosts(&jumps);
    if let Some(dest) = positional.first() {
        let h = bare_host(dest);
        if !h.is_empty() {
            out.push(h);
        }
    }
    out
}

/// Whether a positional `scp` argument names a remote file (`[user@]host:path`, `scp://…`).
fn is_remote_spec(arg: &str) -> bool {
    if arg.starts_with("scp://") || arg.starts_with("sftp://") {
        return true;
    }
    match arg.find(':') {
        // `./a:b` and `/x/y:z` are local; `[::1]:/x` is remote.
        Some(colon) => !arg[..colon].contains('/') && colon > 0,
        None => false,
    }
}

/// Remote hosts an `scp` invocation touches (sources and target) plus `-J` jumps.
pub fn scp_destinations(args: &[String]) -> Vec<String> {
    let (jumps, positional) = split_args(args, SCP_OPTS_WITH_ARG, "J");
    let mut out = jump_hosts(&jumps);
    out.extend(
        positional
            .iter()
            .filter(|a| is_remote_spec(a))
            .map(|a| bare_host(a))
            .filter(|h| !h.is_empty()),
    );
    out
}

/// The host an `sftp` invocation connects to plus `-J` jumps.
pub fn sftp_destinations(args: &[String]) -> Vec<String> {
    let (jumps, positional) = split_args(args, SFTP_OPTS_WITH_ARG, "J");
    let mut out = jump_hosts(&jumps);
    if let Some(dest) = positional.first() {
        let h = bare_host(dest);
        if !h.is_empty() {
            out.push(h);
        }
    }
    out
}

/// Destinations for any guarded program.
pub fn guarded_destinations(program: &str, args: &[String]) -> Vec<String> {
    match program {
        "ssh" => ssh_destinations(args),
        "scp" => scp_destinations(args),
        "sftp" => sftp_destinations(args),
        _ => Vec::new(),
    }
}

/// Parse `ssh -G` output into the effective `hostname` and `proxyjump` hosts, which already
/// reflect `~/.ssh/config` aliases, `Match` blocks and `-o` overrides.
pub fn parse_ssh_g_output(out: &str) -> Vec<String> {
    let mut hosts = Vec::new();
    for line in out.lines() {
        let mut parts = line.splitn(2, ' ');
        let key = parts.next().unwrap_or("").to_ascii_lowercase();
        let val = parts.next().unwrap_or("").trim();
        match key.as_str() {
            "hostname" if !val.is_empty() => hosts.push(bare_host(val)),
            "proxyjump" => hosts.extend(jump_hosts(&[val])),
            _ => {}
        }
    }
    hosts
}

async fn resolve_ips(name: String) -> Vec<IpAddr> {
    if let Ok(ip) = name.parse::<IpAddr>() {
        return vec![ip];
    }
    match tokio::time::timeout(
        Duration::from_millis(1500),
        tokio::net::lookup_host((name.as_str(), 22)),
    )
    .await
    {
        Ok(Ok(addrs)) => addrs.map(|sa| sa.ip()).collect(),
        _ => Vec::new(),
    }
}

/// Find the Vault host (if any) that one of `targets` points at, comparing names
/// case-insensitively and resolved IP addresses (so `ssh <ip>` matches a host stored by
/// DNS name and vice versa).
pub async fn find_vault_host<'a>(
    hosts: &'a [HostSummary],
    targets: &[String],
) -> Option<&'a HostSummary> {
    let targets: Vec<String> = targets
        .iter()
        .map(|t| bare_host(t))
        .filter(|t| !t.is_empty())
        .collect();
    if targets.is_empty() {
        return None;
    }
    for h in hosts {
        let addr = bare_host(&h.address);
        if targets.contains(&addr) {
            return Some(h);
        }
    }

    let target_ips: Vec<IpAddr> =
        futures::future::join_all(targets.iter().map(|t| resolve_ips(t.clone())))
            .await
            .into_iter()
            .flatten()
            .collect();
    if target_ips.is_empty() {
        return None;
    }
    let host_ips =
        futures::future::join_all(hosts.iter().map(|h| resolve_ips(bare_host(&h.address)))).await;
    hosts
        .iter()
        .zip(host_ips)
        .find(|(_, ips)| ips.iter().any(|ip| target_ips.contains(ip)))
        .map(|(h, _)| h)
}

/// Directory holding the guard symlinks: `$XDG_RUNTIME_DIR/termivex/guard-bin`, falling back
/// to `~/.cache/termivex/guard-bin`.
pub fn guard_bin_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("termivex").join("guard-bin"))
}

/// Create (or repair) the `ssh`/`scp`/`sftp` → `tvx` symlinks and return their directory.
/// Unix only; returns `None` where shims cannot be installed.
pub fn ensure_guard_shims(tvx_bin: &Path) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir = guard_bin_dir()?;
        std::fs::create_dir_all(&dir).ok()?;
        if let Some(parent) = dir.parent() {
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        for name in GUARDED_PROGRAMS {
            let link = dir.join(name);
            let current = std::fs::read_link(&link).ok();
            if current.as_deref() != Some(tvx_bin) {
                let _ = std::fs::remove_file(&link);
                std::os::unix::fs::symlink(tvx_bin, &link).ok()?;
            }
        }
        Some(dir)
    }
    #[cfg(not(unix))]
    {
        let _ = tvx_bin;
        None
    }
}

/// Locate the real `program` on `PATH`, skipping the guard directory and anything that
/// resolves to the running `tvx` binary.
pub fn find_real_program(program: &str) -> Option<PathBuf> {
    let me = std::env::current_exe()
        .ok()
        .and_then(|p| std::fs::canonicalize(p).ok());
    let guard_dir = std::env::var_os(ENV_GUARD_DIR)
        .map(PathBuf::from)
        .or_else(guard_bin_dir)
        .and_then(|p| std::fs::canonicalize(p).ok());
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        if let (Some(g), Ok(d)) = (&guard_dir, std::fs::canonicalize(&dir))
            && *g == d
        {
            continue;
        }
        let cand = dir.join(program);
        if !cand.is_file() {
            continue;
        }
        if let (Some(me), Ok(c)) = (&me, std::fs::canonicalize(&cand))
            && *me == c
        {
            continue;
        }
        return Some(cand);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn bare_host_handles_every_destination_form() {
        assert_eq!(bare_host("root@148.230.99.28"), "148.230.99.28");
        assert_eq!(
            bare_host("ssh://adam@Dwikencanaindah.Cloud:2222"),
            "dwikencanaindah.cloud"
        );
        assert_eq!(bare_host("teens@187.77.112.177:/var/www"), "187.77.112.177");
        assert_eq!(bare_host("[2001:db8::1]:22"), "2001:db8::1");
        assert_eq!(bare_host("me@[2001:db8::1]"), "2001:db8::1");
        assert_eq!(bare_host("prod"), "prod");
    }

    #[test]
    fn ssh_destinations_skip_option_values() {
        assert_eq!(
            ssh_destinations(&a(&[
                "-p",
                "2222",
                "-i",
                "~/.ssh/k",
                "root@10.0.0.5",
                "uptime"
            ])),
            ["10.0.0.5"]
        );
        assert_eq!(
            ssh_destinations(&a(&[
                "-o",
                "StrictHostKeyChecking=no",
                "-vJ",
                "bastion,ops@jump2:2200",
                "web"
            ])),
            ["bastion", "jump2", "web"]
        );
        assert_eq!(ssh_destinations(&a(&["-p2222", "host"])), ["host"]);
        assert_eq!(ssh_destinations(&a(&["-V"])), Vec::<String>::new());
        assert_eq!(
            ssh_destinations(&a(&["-T", "git@github.com"])),
            ["github.com"]
        );
    }

    #[test]
    fn scp_and_sftp_destinations() {
        assert_eq!(
            scp_destinations(&a(&[
                "-P",
                "22",
                "./a:b",
                "/tmp/x",
                "root@1.2.3.4:/etc/hosts",
                "."
            ])),
            ["1.2.3.4"]
        );
        assert_eq!(
            scp_destinations(&a(&["-r", "web:/srv", "scp://u@db:2200/x", "local"])),
            ["web", "db"]
        );
        assert_eq!(
            sftp_destinations(&a(&["-b", "batch.txt", "u@host:/dir"])),
            ["host"]
        );
    }

    #[test]
    fn ssh_g_output_yields_hostname_and_jumps() {
        let out =
            "user root\nhostname 148.230.99.28\nport 22\nproxyjump ops@bastion.example.com:2200\n";
        assert_eq!(
            parse_ssh_g_output(out),
            ["148.230.99.28", "bastion.example.com"]
        );
        assert_eq!(
            parse_ssh_g_output("hostname github.com\nproxyjump none\n"),
            ["github.com"]
        );
    }

    fn host(label: &str, address: &str) -> HostSummary {
        serde_json::from_value(serde_json::json!({
            "id": label, "label": label, "address": address, "port": 22, "username": "root",
            "auth_method": "key", "has_password": false, "ssh_key_id": null,
            "jump_host_id": null, "group_id": null, "tags": [], "startup_command": null,
            "agent_access": "read-only", "created_at": "2026-12-04", "last_connected_at": null
        }))
        .expect("HostSummary fixture")
    }

    #[tokio::test]
    async fn finds_vault_hosts_by_address_or_ip() {
        let hosts = vec![host("web", "148.230.99.28"), host("loop", "localhost")];
        assert_eq!(
            find_vault_host(&hosts, &a(&["root@148.230.99.28"]))
                .await
                .map(|h| h.label.as_str()),
            Some("web")
        );
        // Stored by name, targeted by IP.
        assert_eq!(
            find_vault_host(&hosts, &a(&["127.0.0.1"]))
                .await
                .map(|h| h.label.as_str()),
            Some("loop")
        );
        assert!(
            find_vault_host(&hosts, &a(&["203.0.113.9"]))
                .await
                .is_none()
        );
        assert!(find_vault_host(&hosts, &[]).await.is_none());
    }
}
