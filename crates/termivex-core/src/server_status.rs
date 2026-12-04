//! Pure Linux `/proc` + `df` telemetry command and parser for the Server Status Bar.
//!
//! Fetches CPU, RAM, root disk (`/`), load average, and uptime in a single POSIX
//! exec roundtrip without requiring any third-party packages on the remote server.

use serde::{Deserialize, Serialize};

pub const DEFAULT_STATUS_POLL_SECS: u32 = 3;
pub const MIN_STATUS_POLL_SECS: u32 = 2;
pub const MAX_STATUS_POLL_SECS: u32 = 60;

/// Single lightweight POSIX command that detects Linux, checks `/proc/stat`, and prints
/// section-delimited snapshots of `/proc/stat`, `/proc/meminfo`, `/proc/loadavg`,
/// `/proc/uptime`, and `df -Pk /`.
pub const LINUX_STATUS_PROBE_CMD: &str = r#"sh -c 'if [ "$(uname -s 2>/dev/null)" != "Linux" ] || [ ! -r /proc/stat ]; then echo "UNSUPPORTED_OS"; exit 0; fi; echo "===STAT==="; head -n 1 /proc/stat 2>/dev/null; echo "===MEM==="; grep -E "^(MemTotal|MemAvailable|MemFree|Buffers|Cached):" /proc/meminfo 2>/dev/null; echo "===LOAD==="; cat /proc/loadavg 2>/dev/null; echo "===UPTIME==="; cat /proc/uptime 2>/dev/null; echo "===DISK==="; df -Pk / 2>/dev/null | tail -n 1'"#;

pub fn clamp_poll_secs(secs: Option<u32>) -> u32 {
    secs.unwrap_or(DEFAULT_STATUS_POLL_SECS)
        .clamp(MIN_STATUS_POLL_SECS, MAX_STATUS_POLL_SECS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuSample {
    pub total: u64,
    pub idle_all: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerStatusSnapshot {
    /// CPU utilization percentage (`0.0..=100.0`), `None` on first sample before a delta exists.
    pub cpu_pct: Option<f32>,
    pub mem_used_bytes: u64,
    pub mem_total_bytes: u64,
    pub mem_pct: f32,
    pub disk_used_bytes: u64,
    pub disk_total_bytes: u64,
    pub disk_pct: f32,
    pub load_1m: f32,
    pub load_5m: f32,
    pub load_15m: f32,
    pub uptime_secs: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StatusProbeResult {
    UnsupportedOs,
    Metrics {
        snapshot: ServerStatusSnapshot,
        cpu_sample: Option<CpuSample>,
    },
    ParseError(String),
}

/// Parse the output of `LINUX_STATUS_PROBE_CMD`, computing CPU% against `prev_cpu`.
pub fn parse_linux_status_output(raw: &str, prev_cpu: Option<CpuSample>) -> StatusProbeResult {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return StatusProbeResult::ParseError("Empty status output".into());
    }
    if trimmed.lines().any(|l| l.trim() == "UNSUPPORTED_OS") {
        return StatusProbeResult::UnsupportedOs;
    }

    let mut section = "";
    let mut stat_line = String::new();
    let mut mem_lines: Vec<&str> = Vec::new();
    let mut load_line = String::new();
    let mut uptime_line = String::new();
    let mut disk_lines: Vec<&str> = Vec::new();

    for line in trimmed.lines() {
        let l = line.trim();
        match l {
            "===STAT===" => section = "STAT",
            "===MEM===" => section = "MEM",
            "===LOAD===" => section = "LOAD",
            "===UPTIME===" => section = "UPTIME",
            "===DISK===" => section = "DISK",
            _ if l.is_empty() => {}
            _ => match section {
                "STAT" if stat_line.is_empty() => stat_line = l.to_string(),
                "MEM" => mem_lines.push(l),
                "LOAD" if load_line.is_empty() => load_line = l.to_string(),
                "UPTIME" if uptime_line.is_empty() => uptime_line = l.to_string(),
                "DISK" => disk_lines.push(l),
                _ => {}
            },
        }
    }

    let cpu_sample = parse_cpu_stat(&stat_line);
    let cpu_pct = match (prev_cpu, cpu_sample) {
        (Some(prev), Some(curr)) => compute_cpu_pct(prev, curr),
        _ => None,
    };

    let Some((mem_used_bytes, mem_total_bytes, mem_pct)) = parse_meminfo(&mem_lines) else {
        return StatusProbeResult::ParseError("Could not parse /proc/meminfo".into());
    };

    let (disk_used_bytes, disk_total_bytes, disk_pct) =
        parse_df_pk(&disk_lines).unwrap_or((0, 0, 0.0));
    let (load_1m, load_5m, load_15m) = parse_loadavg(&load_line).unwrap_or((0.0, 0.0, 0.0));
    let uptime_secs = parse_uptime(&uptime_line).unwrap_or(0);

    StatusProbeResult::Metrics {
        snapshot: ServerStatusSnapshot {
            cpu_pct,
            mem_used_bytes,
            mem_total_bytes,
            mem_pct,
            disk_used_bytes,
            disk_total_bytes,
            disk_pct,
            load_1m,
            load_5m,
            load_15m,
            uptime_secs,
        },
        cpu_sample,
    }
}

fn parse_cpu_stat(line: &str) -> Option<CpuSample> {
    let mut parts = line.split_whitespace();
    if parts.next()? != "cpu" {
        return None;
    }
    let vals: Vec<u64> = parts.filter_map(|p| p.parse::<u64>().ok()).collect();
    if vals.len() < 4 {
        return None;
    }
    // user(0), nice(1), system(2), idle(3), iowait(4), irq(5), softirq(6), steal(7)
    let idle = vals[3];
    let iowait = vals.get(4).copied().unwrap_or(0);
    let idle_all = idle.saturating_add(iowait);
    let total: u64 = vals.iter().take(8).copied().fold(0u64, u64::saturating_add);
    Some(CpuSample { total, idle_all })
}

pub fn compute_cpu_pct(prev: CpuSample, curr: CpuSample) -> Option<f32> {
    let total_delta = curr.total.checked_sub(prev.total)?;
    if total_delta == 0 {
        return None;
    }
    let idle_delta = curr.idle_all.saturating_sub(prev.idle_all).min(total_delta);
    let busy = total_delta - idle_delta;
    let pct = (busy as f64 / total_delta as f64) * 100.0;
    Some((pct as f32).clamp(0.0, 100.0))
}

fn parse_meminfo(lines: &[&str]) -> Option<(u64, u64, f32)> {
    let mut mem_total_kb: Option<u64> = None;
    let mut mem_avail_kb: Option<u64> = None;
    let mut mem_free_kb: u64 = 0;
    let mut buffers_kb: u64 = 0;
    let mut cached_kb: u64 = 0;

    for line in lines {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let Some(val) = rest
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<u64>().ok())
        else {
            continue;
        };
        match key.trim() {
            "MemTotal" => mem_total_kb = Some(val),
            "MemAvailable" => mem_avail_kb = Some(val),
            "MemFree" => mem_free_kb = val,
            "Buffers" => buffers_kb = val,
            "Cached" => cached_kb = val,
            _ => {}
        }
    }

    let total_kb = mem_total_kb?;
    if total_kb == 0 {
        return None;
    }
    let avail_kb = mem_avail_kb
        .unwrap_or_else(|| {
            mem_free_kb
                .saturating_add(buffers_kb)
                .saturating_add(cached_kb)
        })
        .min(total_kb);
    let used_kb = total_kb.saturating_sub(avail_kb);
    let pct = ((used_kb as f64 / total_kb as f64) * 100.0).clamp(0.0, 100.0) as f32;
    Some((used_kb * 1024, total_kb * 1024, pct))
}

fn parse_df_pk(lines: &[&str]) -> Option<(u64, u64, f32)> {
    // POSIX `df -Pk /`: Filesystem 1024-blocks Used Available Capacity Mounted_on
    // Handle both single-line and wrapped two-line outputs (long LVM device names).
    let joined = lines.join(" ");
    let tokens: Vec<&str> = joined.split_whitespace().collect();
    if tokens.len() < 5 {
        return None;
    }
    // Walk from the end: last is mountpoint (`/`), before that is `NN%`, then avail, used, total
    let cap_idx = tokens.iter().rposition(|t| t.ends_with('%'))?;
    if cap_idx < 3 {
        return None;
    }
    let total_kb = tokens[cap_idx - 3].parse::<u64>().ok()?;
    let used_kb = tokens[cap_idx - 2].parse::<u64>().ok()?;
    if total_kb == 0 {
        return None;
    }
    let pct = ((used_kb as f64 / total_kb as f64) * 100.0).clamp(0.0, 100.0) as f32;
    Some((used_kb * 1024, total_kb * 1024, pct))
}

fn parse_loadavg(line: &str) -> Option<(f32, f32, f32)> {
    let mut parts = line.split_whitespace();
    let l1 = parts.next()?.parse::<f32>().ok()?;
    let l5 = parts.next()?.parse::<f32>().ok()?;
    let l15 = parts.next()?.parse::<f32>().ok()?;
    Some((l1, l5, l15))
}

fn parse_uptime(line: &str) -> Option<u64> {
    let first = line.split_whitespace().next()?;
    let secs = first.parse::<f64>().ok()?;
    Some(secs.max(0.0) as u64)
}

/// Format bytes concisely for compact status bar display (e.g., `2.4G`, `512M`).
pub fn format_bytes_compact(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    const TIB: f64 = GIB * 1024.0;

    let b = bytes as f64;
    if b >= TIB {
        format!("{:.1}T", b / TIB)
    } else if b >= GIB {
        format!("{:.1}G", b / GIB)
    } else if b >= MIB {
        format!("{:.0}M", b / MIB)
    } else if b >= KIB {
        format!("{:.0}K", b / KIB)
    } else {
        format!("{bytes}B")
    }
}

/// Format uptime seconds concisely (e.g., `14d 3h`, `5h 22m`, `12m`).
pub fn format_uptime_compact(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UBUNTU_FIXTURE_1: &str = "\
===STAT===
cpu  1000 50 500 8000 200 10 40 0 0 0
===MEM===
MemTotal:        8388608 kB
MemFree:         1048576 kB
MemAvailable:    5242880 kB
Buffers:          262144 kB
Cached:          2097152 kB
===LOAD===
0.42 0.38 0.31 2/412 18291
===UPTIME===
1220400.55 4800000.10
===DISK===
/dev/sda1       52428800 18874368 33554432      36% /
";

    const UBUNTU_FIXTURE_2: &str = "\
===STAT===
cpu  1200 50 600 8650 250 10 40 0 0 0
===MEM===
MemTotal:        8388608 kB
MemAvailable:    4194304 kB
===LOAD===
1.25 0.90 0.50 3/412 18310
===UPTIME===
1220403.55 4800010.10
===DISK===
/dev/mapper/vg0-root
                104857600 52428800 52428800      50% /
";

    #[test]
    fn parses_ubuntu_fixture_and_computes_accurate_cpu_delta() {
        let r1 = parse_linux_status_output(UBUNTU_FIXTURE_1, None);
        let StatusProbeResult::Metrics {
            snapshot: s1,
            cpu_sample: c1,
        } = r1
        else {
            panic!("Expected Metrics, got {r1:?}");
        };
        assert_eq!(s1.cpu_pct, None);
        assert!((s1.mem_pct - 37.5).abs() < 0.1);
        assert!((s1.disk_pct - 36.0).abs() < 0.1);
        assert!((s1.load_1m - 0.42).abs() < 0.001);
        assert_eq!(format_uptime_compact(s1.uptime_secs), "14d 3h");
        assert_eq!(format_bytes_compact(s1.mem_total_bytes), "8.0G");

        // Second sample: total delta = +1000, idle_all delta = +700 => busy = 300 => 30.0%
        let r2 = parse_linux_status_output(UBUNTU_FIXTURE_2, c1);
        let StatusProbeResult::Metrics { snapshot: s2, .. } = r2 else {
            panic!("Expected Metrics on sample 2");
        };
        let cpu = s2.cpu_pct.expect("CPU pct computed on 2nd sample");
        assert!((cpu - 30.0).abs() < 0.1, "got {cpu}");
        assert!((s2.mem_pct - 50.0).abs() < 0.1);
        // Wrapped LVM device name in df -Pk /
        assert!((s2.disk_pct - 50.0).abs() < 0.1);
    }

    #[test]
    fn falls_back_when_memavailable_missing_on_older_kernels() {
        let old_kernel = "\
===STAT===
cpu  100 0 50 850 0 0 0 0
===MEM===
MemTotal:        4000000 kB
MemFree:         1000000 kB
Buffers:          500000 kB
Cached:           500000 kB
===LOAD===
0.10 0.05 0.01 1/100 42
===UPTIME===
3660.00 7200.00
===DISK===
overlay          20000000 5000000 15000000 25% /
";
        let res = parse_linux_status_output(old_kernel, None);
        let StatusProbeResult::Metrics { snapshot, .. } = res else {
            panic!("Expected Metrics");
        };
        assert!((snapshot.mem_pct - 50.0).abs() < 0.1);
        assert!((snapshot.disk_pct - 25.0).abs() < 0.1);
        assert_eq!(format_uptime_compact(snapshot.uptime_secs), "1h 1m");
    }

    #[test]
    fn detects_non_linux_hosts_gracefully() {
        assert_eq!(
            parse_linux_status_output("UNSUPPORTED_OS\n", None),
            StatusProbeResult::UnsupportedOs
        );
    }
}
