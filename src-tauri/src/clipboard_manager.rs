use crate::error::{AppError, AppResult};
use arboard::Clipboard;
use chrono::Utc;
use png::{BitDepth, ColorType, Encoder};
use serde::Serialize;
use std::fs::File;
use std::io::BufWriter;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
pub struct ClipboardTerminalPayload {
    pub kind: String, // "text" | "files" | "image" | "empty"
    pub content: String,
    pub saved_path: Option<String>,
}

pub fn format_path_for_terminal(raw_path: &str) -> String {
    let clean = raw_path
        .trim()
        .strip_prefix(r"\\?\")
        .unwrap_or(raw_path.trim());
    if clean.contains(' ') && !clean.starts_with('"') {
        format!("\"{clean}\"")
    } else {
        clean.to_string()
    }
}

pub fn format_paths_for_terminal(paths: Vec<String>) -> String {
    paths
        .iter()
        .map(|p| format_path_for_terminal(p))
        .collect::<Vec<_>>()
        .join(" ")
}

fn screenshots_temp_dir() -> AppResult<PathBuf> {
    let dir = std::env::temp_dir().join("terminux_screenshots");
    if !dir.exists() {
        std::fs::create_dir_all(&dir)?;
    }
    Ok(dir)
}

/// How long a paste may wait for the clipboard owner before giving up.
pub const CLIPBOARD_READ_TIMEOUT: Duration = Duration::from_secs(3);

/// [`read_clipboard_for_terminal`] on its own thread, bounded by `timeout`.
///
/// On Wayland/X11 reading the clipboard asks the app that owns it for the data. After an
/// auto-copy that owner is Terminux itself, served by the GTK main loop — so the read must
/// never run on the main thread (permanent deadlock), and an owner that never answers must
/// not hang the paste forever (arboard has no timeout of its own).
pub fn read_clipboard_with_timeout(timeout: Duration) -> AppResult<ClipboardTerminalPayload> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("clipboard-read".into())
        .spawn(move || {
            let _ = tx.send(read_clipboard_for_terminal());
        })?;
    rx.recv_timeout(timeout)
        .map_err(|_| AppError::InvalidInput("Clipboard owner did not respond in time".into()))?
}

/// Reads the native OS Clipboard for terminal paste / drop fallback:
/// 1. If copied files (`CF_HDROP`, e.g. from Greenshot or Windows Explorer) exist, returns their formatted paths.
/// 2. If a screenshot bitmap (`CF_DIB` / RGBA from Greenshot "Auto copy to clipboard" or Snipping Tool) exists,
///    saves it to `%TEMP%\terminux_screenshots\screenshot_<hash>.png` and returns its path.
/// 3. If plain text exists, returns the text.
pub fn read_clipboard_for_terminal() -> AppResult<ClipboardTerminalPayload> {
    let mut clipboard = Clipboard::new()
        .map_err(|e| AppError::InvalidInput(format!("Clipboard access error: {e}")))?;

    // 1. Check for copied file list (CF_HDROP) first
    if let Ok(files) = clipboard.get().file_list() {
        if !files.is_empty() {
            let path_strings: Vec<String> = files
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect();
            let first = path_strings.first().cloned();
            let formatted = format_paths_for_terminal(path_strings);
            return Ok(ClipboardTerminalPayload {
                kind: "files".to_string(),
                content: formatted,
                saved_path: first,
            });
        }
    }

    // 2. Check for clipboard image (Greenshot auto-copy to clipboard / Win+Shift+S / PrintScreen)
    if let Ok(img) = clipboard.get_image() {
        if img.width > 0 && img.height > 0 && !img.bytes.is_empty() {
            let dir = screenshots_temp_dir()?;

            // Compute a fast fingerprint of the image so pasting the same screenshot reuses the file
            let mut hash: u64 = 0xcbf29ce484222325;
            let step = (img.bytes.len() / 512).max(1);
            for &b in img.bytes.iter().step_by(step) {
                hash ^= b as u64;
                hash = hash.wrapping_mul(0x100000001b3);
            }
            hash ^= (img.width as u64) << 32 | (img.height as u64);

            let file_name = format!("greenshot_{:016x}.png", hash);
            let file_path = dir.join(file_name);

            if !file_path.exists() {
                let file = File::create(&file_path)?;
                let w = BufWriter::new(file);
                let mut encoder = Encoder::new(w, img.width as u32, img.height as u32);
                encoder.set_color(ColorType::Rgba);
                encoder.set_depth(BitDepth::Eight);
                let mut writer = encoder
                    .write_header()
                    .map_err(|e| AppError::InvalidInput(format!("PNG header error: {e}")))?;
                writer
                    .write_image_data(&img.bytes)
                    .map_err(|e| AppError::InvalidInput(format!("PNG encode error: {e}")))?;
            }

            let raw_path = file_path.to_string_lossy().to_string();
            let formatted = format_path_for_terminal(&raw_path);
            return Ok(ClipboardTerminalPayload {
                kind: "image".to_string(),
                content: formatted,
                saved_path: Some(raw_path),
            });
        }
    }

    // 3. Check for plain text
    if let Ok(text) = clipboard.get_text() {
        if !text.is_empty() {
            return Ok(ClipboardTerminalPayload {
                kind: "text".to_string(),
                content: text,
                saved_path: None,
            });
        }
    }

    Ok(ClipboardTerminalPayload {
        kind: "empty".to_string(),
        content: String::new(),
        saved_path: None,
    })
}

/// Saves raw dropped file/image bytes (from HTML5 DataTransfer.files fallback) to `%TEMP%\terminux_screenshots\`
/// and returns the formatted path for terminal insertion.
pub fn save_dropped_file_bytes(file_name: String, bytes: Vec<u8>) -> AppResult<String> {
    let dir = screenshots_temp_dir()?;
    let safe_name: String = file_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let final_name = if safe_name.trim().is_empty() {
        format!("dropped_{}.png", Utc::now().timestamp_millis())
    } else {
        format!("{}_{}", Utc::now().timestamp_millis(), safe_name)
    };
    let target = dir.join(final_name);
    std::fs::write(&target, bytes)?;
    let raw_path = target.to_string_lossy().to_string();
    Ok(format_path_for_terminal(&raw_path))
}
