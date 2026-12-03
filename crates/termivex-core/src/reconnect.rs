//! Reconnect backoff scheduling, cross-platform wake-from-sleep detection,
//! and safe tmux/zellij remote session command construction.

use std::time::{Duration, SystemTime};

pub const DEFAULT_KEEPALIVE_SECS: u16 = 15;
pub const KEEPALIVE_MAX_MISSED: usize = 3;

/// Exponential backoff schedule (`1s -> 2s -> 4s -> 8s -> 16s -> 30s` cap).
#[derive(Debug, Clone)]
pub struct BackoffSchedule {
    attempt: u32,
    base_secs: u64,
    max_secs: u64,
}

impl Default for BackoffSchedule {
    fn default() -> Self {
        Self::new(1, 30)
    }
}

impl BackoffSchedule {
    pub fn new(base_secs: u64, max_secs: u64) -> Self {
        Self {
            attempt: 0,
            base_secs: base_secs.max(1),
            max_secs: max_secs.max(base_secs.max(1)),
        }
    }

    /// Advance to the next attempt and return `(attempt_number, delay_before_attempt)`.
    /// Attempt 1 runs immediately (`Duration::ZERO` or short grace delay if preferred — caller decides).
    pub fn next_delay(&mut self) -> (u32, Duration) {
        let shift = self.attempt.min(10);
        let secs = self
            .base_secs
            .saturating_mul(1u64 << shift)
            .min(self.max_secs);
        self.attempt = self.attempt.saturating_add(1);
        (self.attempt, Duration::from_secs(secs))
    }

    pub fn attempts(&self) -> u32 {
        self.attempt
    }

    pub fn reset(&mut self) {
        self.attempt = 0;
    }
}

/// Detects system suspend/resume (wake-from-sleep) across Linux, macOS, and Windows
/// by comparing wall-clock (`SystemTime`) progress against expected tick intervals.
#[derive(Debug, Clone)]
pub struct WakeDetector {
    last_wall: SystemTime,
    expected_tick: Duration,
    jump_threshold: Duration,
}

impl WakeDetector {
    pub fn new(expected_tick: Duration, jump_threshold: Duration) -> Self {
        Self {
            last_wall: SystemTime::now(),
            expected_tick,
            jump_threshold,
        }
    }

    pub fn default_monitor() -> Self {
        Self::new(Duration::from_secs(3), Duration::from_secs(12))
    }

    pub fn tick_interval(&self) -> Duration {
        self.expected_tick
    }

    /// Check whether wall-clock jumped significantly since the previous tick (indicating system sleep).
    pub fn check_at(&mut self, now: SystemTime) -> bool {
        let woke = match now.duration_since(self.last_wall) {
            Ok(elapsed) => elapsed >= self.expected_tick + self.jump_threshold,
            Err(_) => false,
        };
        self.last_wall = now;
        woke
    }

    pub fn check_now(&mut self) -> bool {
        self.check_at(SystemTime::now())
    }
}

/// Supported remote terminal multiplexers for seamless session persistence across reconnects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MultiplexerKind {
    Tmux,
    Zellij,
}

impl MultiplexerKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "tmux" => Some(Self::Tmux),
            "zellij" => Some(Self::Zellij),
            _ => None,
        }
    }

    pub fn binary_name(self) -> &'static str {
        match self {
            Self::Tmux => "tmux",
            Self::Zellij => "zellij",
        }
    }

    /// Remote command to verify whether the multiplexer binary is available on the login PATH.
    pub fn probe_command(self) -> String {
        format!("sh -lc 'command -v {} >/dev/null 2>&1'", self.binary_name())
    }

    /// Remote command that attaches to (or creates) the named session cleanly.
    /// Session name is strictly sanitized to `[A-Za-z0-9_.-]` to prevent shell injection.
    pub fn attach_command(self, raw_session: Option<&str>) -> String {
        let safe = sanitize_session_name(raw_session.unwrap_or("main"));
        match self {
            Self::Tmux => format!("sh -lc 'exec tmux new-session -A -s \"{safe}\"'"),
            Self::Zellij => format!("sh -lc 'exec zellij attach -c \"{safe}\"'"),
        }
    }
}

/// Strictly sanitize a tmux/zellij session name to `[A-Za-z0-9_.-]` (falling back to `"main"`).
pub fn sanitize_session_name(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        "main".to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_progresses_exponentially_and_caps_at_30s() {
        let mut b = BackoffSchedule::default();
        let delays: Vec<(u32, u64)> = (0..7)
            .map(|_| {
                let (n, d) = b.next_delay();
                (n, d.as_secs())
            })
            .collect();
        assert_eq!(
            delays,
            vec![(1, 1), (2, 2), (3, 4), (4, 8), (5, 16), (6, 30), (7, 30)]
        );
        b.reset();
        assert_eq!(b.next_delay(), (1, Duration::from_secs(1)));
    }

    #[test]
    fn wake_detector_ignores_normal_ticks_and_catches_sleep_jump() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let mut wd = WakeDetector {
            last_wall: t0,
            expected_tick: Duration::from_secs(3),
            jump_threshold: Duration::from_secs(12),
        };
        assert!(!wd.check_at(t0 + Duration::from_secs(3)));
        assert!(!wd.check_at(t0 + Duration::from_secs(7)));
        // Laptop slept for 5 minutes
        assert!(wd.check_at(t0 + Duration::from_secs(310)));
        // Subsequent normal tick does not re-fire
        assert!(!wd.check_at(t0 + Duration::from_secs(313)));
    }

    #[test]
    fn multiplexer_sanitizes_session_names_against_shell_injection() {
        assert_eq!(sanitize_session_name("dev-api_1.0"), "dev-api_1.0");
        assert_eq!(sanitize_session_name("   "), "main");
        assert_eq!(sanitize_session_name("work; rm -rf /"), "work--rm--rf");
        assert_eq!(
            MultiplexerKind::Tmux.attach_command(Some("prod")),
            "sh -lc 'exec tmux new-session -A -s \"prod\"'"
        );
        assert_eq!(
            MultiplexerKind::Zellij.attach_command(None),
            "sh -lc 'exec zellij attach -c \"main\"'"
        );
    }
}
