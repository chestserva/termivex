//! Opt-in terminal session recorder writing standard asciinema v2 (`.cast`) files.
//!
//! Security note: recordings capture all terminal output printed on screen, which can
//! include echoed secrets or tokens. Every `.cast` file is restricted to current-user
//! permissions (`0600` on Unix / owner-only ACL on Windows) upon creation.

use crate::error::{AppError, AppResult};
use crate::key_export::restrict_to_current_user;
use crate::utf8_stream::Utf8Stream;
use chrono::Utc;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Serialize)]
struct CastHeader<'a> {
    version: u8,
    width: u16,
    height: u16,
    timestamp: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
    env: BTreeMap<&'static str, &'static str>,
}

#[derive(Debug, Clone)]
pub struct RecordingSummary {
    pub path: PathBuf,
    pub duration_secs: f64,
    pub event_count: u64,
}

pub struct SessionRecorder {
    path: PathBuf,
    writer: BufWriter<File>,
    started_at: Instant,
    decoder: Utf8Stream,
    event_count: u64,
}

impl SessionRecorder {
    /// Default directory for `.cast` recordings inside the Termivex app data folder.
    pub fn default_recordings_dir() -> PathBuf {
        crate::default_app_data_dir().join("recordings")
    }

    /// Build a safe default `.cast` file path for a given session title.
    pub fn default_cast_path(title: &str) -> PathBuf {
        let slug: String = title
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let slug = slug.trim_matches('-');
        let slug = if slug.is_empty() { "session" } else { slug };
        let ts = Utc::now().format("%Y%m%d-%H%M%S");
        Self::default_recordings_dir().join(format!("{slug}-{ts}.cast"))
    }

    /// Create a new asciinema v2 `.cast` file at `path` (restricted to current user only).
    pub fn start(path: PathBuf, width: u16, height: u16, title: Option<&str>) -> AppResult<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path)?;

        if let Err(e) = restrict_to_current_user(&path, false) {
            let _ = std::fs::remove_file(&path);
            return Err(e);
        }

        let mut env = BTreeMap::new();
        env.insert("TERM", "xterm-256color");

        let header = CastHeader {
            version: 2,
            width: width.max(20),
            height: height.max(5),
            timestamp: Utc::now().timestamp(),
            title,
            env,
        };
        let mut writer = BufWriter::new(file);
        let header_line = serde_json::to_string(&header)
            .map_err(|e| AppError::InvalidInput(format!("Could not encode cast header: {e}")))?;
        writeln!(writer, "{header_line}")?;
        writer.flush()?;

        Ok(Self {
            path,
            writer,
            started_at: Instant::now(),
            decoder: Utf8Stream::new(),
            event_count: 0,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn elapsed_secs(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    /// Record raw PTY/SSH output bytes as an asciinema v2 `"o"` event.
    pub fn record_output_bytes(&mut self, bytes: &[u8]) -> AppResult<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        let text = self.decoder.decode(bytes);
        if text.is_empty() {
            return Ok(());
        }
        let elapsed = (self.started_at.elapsed().as_secs_f64() * 1_000_000.0).round() / 1_000_000.0;
        let line = serde_json::to_string(&(elapsed, "o", text))
            .map_err(|e| AppError::InvalidInput(format!("Could not encode cast event: {e}")))?;
        writeln!(self.writer, "{line}")?;
        self.event_count += 1;
        if self.event_count.is_multiple_of(32) {
            let _ = self.writer.flush();
        }
        Ok(())
    }

    /// Record a terminal resize as an asciinema v2 `"r"` event.
    pub fn record_resize(&mut self, cols: u16, rows: u16) -> AppResult<()> {
        let elapsed = (self.started_at.elapsed().as_secs_f64() * 1_000_000.0).round() / 1_000_000.0;
        let dim = format!("{cols}x{rows}");
        let line = serde_json::to_string(&(elapsed, "r", dim))
            .map_err(|e| AppError::InvalidInput(format!("Could not encode resize event: {e}")))?;
        writeln!(self.writer, "{line}")?;
        self.event_count += 1;
        Ok(())
    }

    /// Flush and finalize the `.cast` recording file.
    pub fn stop(mut self) -> AppResult<RecordingSummary> {
        self.writer.flush()?;
        Ok(RecordingSummary {
            path: self.path,
            duration_secs: self.started_at.elapsed().as_secs_f64(),
            event_count: self.event_count,
        })
    }
}

/// Metadata summary for a saved asciinema v2 `.cast` recording on disk.
#[derive(Debug, Clone)]
pub struct RecordingMeta {
    pub path: PathBuf,
    pub filename: String,
    pub title: Option<String>,
    pub width: u16,
    pub height: u16,
    pub timestamp: Option<i64>,
    pub duration_secs: f64,
    pub file_size_bytes: u64,
    pub event_count: usize,
}

/// Format elapsed seconds as `MM:SS` (or `HH:MM:SS` over 1h) for the live `REC` badge.
pub fn format_recording_timer(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// List all `.cast` recordings inside the default Termivex recordings folder, newest first.
pub fn list_recordings() -> Vec<RecordingMeta> {
    list_recordings_in_dir(&SessionRecorder::default_recordings_dir())
}

/// List all `.cast` recordings inside `dir`, sorted newest first.
pub fn list_recordings_in_dir(dir: &Path) -> Vec<RecordingMeta> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("cast") {
            continue;
        }
        if let Some(meta) = inspect_cast_file(&path) {
            items.push(meta);
        }
    }
    items.sort_by(|a, b| {
        b.timestamp
            .cmp(&a.timestamp)
            .then_with(|| b.filename.cmp(&a.filename))
    });
    items
}

fn inspect_cast_file(path: &Path) -> Option<RecordingMeta> {
    let file_size_bytes = std::fs::metadata(path).ok()?.len();
    let filename = path.file_name()?.to_string_lossy().to_string();
    let file = File::open(path).ok()?;
    let reader = BufReader::new(file);
    let mut lines = reader.lines();

    let header_line = lines.next()?.ok()?;
    let header: serde_json::Value = serde_json::from_str(&header_line).ok()?;
    let width = header.get("width").and_then(|v| v.as_u64()).unwrap_or(100) as u16;
    let height = header.get("height").and_then(|v| v.as_u64()).unwrap_or(30) as u16;
    let timestamp = header.get("timestamp").and_then(|v| v.as_i64());
    let title = header
        .get("title")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty());

    let mut duration_secs = 0.0f64;
    let mut event_count = 0usize;
    for line in lines.map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(arr) = serde_json::from_str::<serde_json::Value>(trimmed)
            && let Some(ts) = arr.get(0).and_then(|v| v.as_f64())
        {
            if ts > duration_secs {
                duration_secs = ts;
            }
            event_count += 1;
        }
    }

    Some(RecordingMeta {
        path: path.to_path_buf(),
        filename,
        title,
        width,
        height,
        timestamp,
        duration_secs,
        file_size_bytes,
        event_count,
    })
}

/// Parse asciinema v2 output (`"o"`) events as `(elapsed_secs, bytes)` for native in-app playback.
pub fn parse_cast_events(path: &Path) -> AppResult<Vec<(f64, Vec<u8>)>> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let mut lines = reader.lines();
    // Skip v2 JSON header line
    let _ = lines.next();
    let mut events = Vec::new();
    for line in lines {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(arr) = serde_json::from_str::<serde_json::Value>(trimmed)
            && let (Some(ts), Some(kind), Some(data)) = (
                arr.get(0).and_then(|v| v.as_f64()),
                arr.get(1).and_then(|v| v.as_str()),
                arr.get(2).and_then(|v| v.as_str()),
            )
            && kind == "o"
        {
            events.push((ts.max(0.0), data.as_bytes().to_vec()));
        }
    }
    Ok(events)
}

/// Delete a `.cast` recording file from disk.
pub fn delete_recording(path: &Path) -> AppResult<()> {
    if path.extension().and_then(|e| e.to_str()) != Some("cast") {
        return Err(AppError::InvalidInput(
            "Only .cast recording files can be deleted here.".into(),
        ));
    }
    std::fs::remove_file(path)?;
    Ok(())
}

/// Detect whether the external `asciinema` CLI is available on `PATH`, returning its version string.
pub fn detect_asciinema_cli() -> Option<String> {
    let out = std::process::Command::new("asciinema")
        .arg("--version")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() {
        let err_text = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if err_text.is_empty() {
            Some("asciinema".into())
        } else {
            Some(err_text)
        }
    } else {
        Some(text)
    }
}

/// Open a directory in the OS native file manager (`xdg-open`, `open`, or `explorer`).
pub fn open_folder_in_file_manager(dir: &Path) -> AppResult<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(target_os = "linux")]
    let cmd = "xdg-open";
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(target_os = "windows")]
    let cmd = "explorer";

    std::process::Command::new(cmd)
        .arg(dir)
        .spawn()
        .map_err(|e| AppError::InvalidInput(format!("Failed to open folder with {cmd}: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use uuid::Uuid;

    #[test]
    fn writes_valid_asciinema_v2_header_and_events_with_restricted_perms() {
        let dir = std::env::temp_dir().join(format!("termivex-cast-{}", Uuid::new_v4()));
        let cast_path = dir.join("demo.cast");

        let mut rec = SessionRecorder::start(cast_path.clone(), 120, 40, Some("Prod API")).unwrap();
        rec.record_output_bytes(b"\x1b[32mhello \"world\"\x1b[0m\r\n")
            .unwrap();
        // Split a 4-byte UTF-8 emoji across two writes
        let emoji = "🚀".as_bytes();
        rec.record_output_bytes(&emoji[..2]).unwrap();
        rec.record_output_bytes(&emoji[2..]).unwrap();
        rec.record_resize(100, 30).unwrap();
        let summary = rec.stop().unwrap();

        assert_eq!(summary.event_count, 3);
        let raw = std::fs::read_to_string(&cast_path).unwrap();
        let lines: Vec<&str> = raw.lines().collect();
        assert_eq!(lines.len(), 4);

        let header: Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(header["version"], 2);
        assert_eq!(header["width"], 120);
        assert_eq!(header["height"], 40);
        assert_eq!(header["title"], "Prod API");
        assert_eq!(header["env"]["TERM"], "xterm-256color");

        let ev1: Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(ev1[1], "o");
        assert_eq!(ev1[2], "\x1b[32mhello \"world\"\x1b[0m\r\n");

        let ev2: Value = serde_json::from_str(lines[2]).unwrap();
        assert_eq!(ev2[1], "o");
        assert_eq!(ev2[2], "🚀");

        let ev3: Value = serde_json::from_str(lines[3]).unwrap();
        assert_eq!(ev3[1], "r");
        assert_eq!(ev3[2], "100x30");
        assert!(ev3[0].as_f64().unwrap() >= ev1[0].as_f64().unwrap());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&cast_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let listed = list_recordings_in_dir(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].title.as_deref(), Some("Prod API"));
        assert_eq!(listed[0].width, 120);
        assert_eq!(listed[0].height, 40);
        assert_eq!(listed[0].event_count, 3);

        let parsed_events = parse_cast_events(&cast_path).unwrap();
        assert_eq!(parsed_events.len(), 2); // 2 "o" events, 1 "r" resize skipped
        assert_eq!(parsed_events[1].1, "🚀".as_bytes());

        delete_recording(&cast_path).unwrap();
        assert!(list_recordings_in_dir(&dir).is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }
}
