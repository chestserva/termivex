//! Native terminal emulator state machine built on `alacritty_terminal`.
//!
//! Features:
//! - Full VT100/xterm/256-color/truecolor + alternate screen (vim, htop, Claude Code TUI)
//! - Warm-dark Termivex ANSI palette
//! - Streaming OSC 9;9 (Windows PowerShell/CMD) & OSC 7 (Linux/macOS) CWD detection
//! - ConPTY-safe resize deduplication
//! - Keyboard encoder including `Shift+Enter` -> `ESC + CR` for modern CLI TUIs

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor, Rgb};
use std::sync::{Arc, Mutex};

/// Warm-dark Termivex terminal color palette (matches the GPUI app theme).
pub struct TermPalette;

impl TermPalette {
    pub const BG: [u8; 3] = [0x26, 0x26, 0x24];
    pub const FG: [u8; 3] = [0xf0, 0xee, 0xe6];
    pub const CURSOR: [u8; 3] = [0xd9, 0x77, 0x57];

    pub fn resolve(color: Color, default_fg: [u8; 3], default_bg: [u8; 3]) -> [u8; 3] {
        match color {
            Color::Spec(Rgb { r, g, b }) => [r, g, b],
            Color::Named(name) => match name {
                NamedColor::Black => [0x1f, 0x1e, 0x1d],
                NamedColor::Red => [0xd9, 0x72, 0x6b],
                NamedColor::Green => [0x8f, 0xae, 0x7b],
                NamedColor::Yellow => [0xd6, 0xa6, 0x56],
                NamedColor::Blue => [0x7f, 0x9f, 0xbf],
                NamedColor::Magenta => [0xb9, 0x8e, 0xbf],
                NamedColor::Cyan => [0x7c, 0xb2, 0xad],
                NamedColor::White => [0xcf, 0xcc, 0xc2],
                NamedColor::BrightBlack => [0x6e, 0x6b, 0x64],
                NamedColor::BrightRed => [0xe6, 0x92, 0x8b],
                NamedColor::BrightGreen => [0xa9, 0xc4, 0x97],
                NamedColor::BrightYellow => [0xe3, 0xbd, 0x78],
                NamedColor::BrightBlue => [0xa3, 0xbd, 0xd6],
                NamedColor::BrightMagenta => [0xcf, 0xa8, 0xd4],
                NamedColor::BrightCyan => [0x99, 0xc8, 0xc4],
                NamedColor::BrightWhite => [0xf0, 0xee, 0xe6],
                NamedColor::Foreground | NamedColor::BrightForeground => default_fg,
                NamedColor::DimForeground => [0xa5, 0xa1, 0x96],
                NamedColor::Background => default_bg,
                NamedColor::Cursor => Self::CURSOR,
                NamedColor::DimBlack => [0x19, 0x18, 0x17],
                NamedColor::DimRed => [0xb0, 0x5b, 0x55],
                NamedColor::DimGreen => [0x70, 0x8a, 0x5f],
                NamedColor::DimYellow => [0xad, 0x86, 0x45],
                NamedColor::DimBlue => [0x64, 0x7f, 0x99],
                NamedColor::DimMagenta => [0x92, 0x70, 0x97],
                NamedColor::DimCyan => [0x61, 0x8c, 0x88],
                NamedColor::DimWhite => [0xa5, 0xa1, 0x96],
            },
            Color::Indexed(idx) => xterm_256_rgb(idx),
        }
    }
}

fn xterm_256_rgb(idx: u8) -> [u8; 3] {
    match idx {
        0 => TermPalette::resolve(
            Color::Named(NamedColor::Black),
            TermPalette::FG,
            TermPalette::BG,
        ),
        1 => TermPalette::resolve(
            Color::Named(NamedColor::Red),
            TermPalette::FG,
            TermPalette::BG,
        ),
        2 => TermPalette::resolve(
            Color::Named(NamedColor::Green),
            TermPalette::FG,
            TermPalette::BG,
        ),
        3 => TermPalette::resolve(
            Color::Named(NamedColor::Yellow),
            TermPalette::FG,
            TermPalette::BG,
        ),
        4 => TermPalette::resolve(
            Color::Named(NamedColor::Blue),
            TermPalette::FG,
            TermPalette::BG,
        ),
        5 => TermPalette::resolve(
            Color::Named(NamedColor::Magenta),
            TermPalette::FG,
            TermPalette::BG,
        ),
        6 => TermPalette::resolve(
            Color::Named(NamedColor::Cyan),
            TermPalette::FG,
            TermPalette::BG,
        ),
        7 => TermPalette::resolve(
            Color::Named(NamedColor::White),
            TermPalette::FG,
            TermPalette::BG,
        ),
        8 => TermPalette::resolve(
            Color::Named(NamedColor::BrightBlack),
            TermPalette::FG,
            TermPalette::BG,
        ),
        9 => TermPalette::resolve(
            Color::Named(NamedColor::BrightRed),
            TermPalette::FG,
            TermPalette::BG,
        ),
        10 => TermPalette::resolve(
            Color::Named(NamedColor::BrightGreen),
            TermPalette::FG,
            TermPalette::BG,
        ),
        11 => TermPalette::resolve(
            Color::Named(NamedColor::BrightYellow),
            TermPalette::FG,
            TermPalette::BG,
        ),
        12 => TermPalette::resolve(
            Color::Named(NamedColor::BrightBlue),
            TermPalette::FG,
            TermPalette::BG,
        ),
        13 => TermPalette::resolve(
            Color::Named(NamedColor::BrightMagenta),
            TermPalette::FG,
            TermPalette::BG,
        ),
        14 => TermPalette::resolve(
            Color::Named(NamedColor::BrightCyan),
            TermPalette::FG,
            TermPalette::BG,
        ),
        15 => TermPalette::resolve(
            Color::Named(NamedColor::BrightWhite),
            TermPalette::FG,
            TermPalette::BG,
        ),
        16..=231 => {
            let v = idx - 16;
            let r = v / 36;
            let g = (v % 36) / 6;
            let b = v % 6;
            let level = |c: u8| if c == 0 { 0 } else { 55 + c * 40 };
            [level(r), level(g), level(b)]
        }
        232..=255 => {
            let gray = 8 + (idx - 232) * 10;
            [gray, gray, gray]
        }
    }
}

#[derive(Debug, Clone)]
pub struct TerminalGridCell {
    pub ch: char,
    pub fg: [u8; 3],
    pub bg: [u8; 3],
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub dim: bool,
    pub wide_spacer: bool,
}

#[derive(Debug, Clone)]
pub struct TerminalSnapshot {
    pub cols: usize,
    pub rows: usize,
    pub cursor_col: usize,
    pub cursor_row: usize,
    pub cursor_visible: bool,
    pub display_offset: usize,
    pub app_cursor_mode: bool,
    pub bracketed_paste: bool,
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub rows_data: Vec<Vec<TerminalGridCell>>,
}

#[derive(Clone, Copy)]
struct TermSize {
    cols: usize,
    rows: usize,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

#[derive(Clone, Default)]
struct TermEventState {
    title: Option<String>,
    bell_count: u64,
    pty_replies: Vec<Vec<u8>>,
}

#[derive(Clone, Default)]
struct TermEventProxy {
    state: Arc<Mutex<TermEventState>>,
}

impl EventListener for TermEventProxy {
    fn send_event(&self, event: Event) {
        if let Ok(mut s) = self.state.lock() {
            match event {
                Event::Title(t) => s.title = Some(t),
                Event::ResetTitle => s.title = None,
                Event::Bell => s.bell_count += 1,
                Event::PtyWrite(reply) => s.pty_replies.push(reply.into_bytes()),
                _ => {}
            }
        }
    }
}

/// Scans raw terminal output for `OSC 9;9;<cwd>` (Windows) and `OSC 7;file://host<cwd>` (POSIX).
#[derive(Default)]
struct OscCwdScanner {
    in_esc: bool,
    in_osc: bool,
    osc_esc: bool,
    buf: Vec<u8>,
    last_cwd: Option<String>,
}

impl OscCwdScanner {
    fn feed(&mut self, bytes: &[u8]) -> Option<String> {
        let mut updated = None;
        for &b in bytes {
            if self.in_osc {
                if self.osc_esc {
                    self.osc_esc = false;
                    if b == b'\\' {
                        if let Some(cwd) = self.finish_osc() {
                            updated = Some(cwd);
                        }
                        continue;
                    }
                    // Not ST — keep scanning
                }
                if b == 0x07 {
                    if let Some(cwd) = self.finish_osc() {
                        updated = Some(cwd);
                    }
                } else if b == 0x1b {
                    self.osc_esc = true;
                } else if self.buf.len() < 4096 {
                    self.buf.push(b);
                } else {
                    self.in_osc = false;
                    self.buf.clear();
                }
            } else if self.in_esc {
                self.in_esc = false;
                if b == b']' {
                    self.in_osc = true;
                    self.buf.clear();
                }
            } else if b == 0x1b {
                self.in_esc = true;
            }
        }
        updated
    }

    fn finish_osc(&mut self) -> Option<String> {
        self.in_osc = false;
        let text = String::from_utf8_lossy(&self.buf).to_string();
        self.buf.clear();

        let parsed = if let Some(rest) = text.strip_prefix("9;9;") {
            let trimmed = rest.trim().trim_matches('"').trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        } else if let Some(rest) = text.strip_prefix("7;") {
            parse_osc7_uri(rest)
        } else {
            None
        };

        if let Some(cwd) = parsed
            && self.last_cwd.as_deref() != Some(cwd.as_str())
        {
            self.last_cwd = Some(cwd.clone());
            return Some(cwd);
        }
        None
    }
}

fn parse_osc7_uri(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let slash_idx = rest.find('/')?;
    let path_encoded = &rest[slash_idx..];
    let decoded = percent_decode(path_encoded);
    if decoded.is_empty() {
        None
    } else {
        Some(decoded)
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

pub struct TerminalEmulator {
    term: Term<TermEventProxy>,
    processor: Processor,
    proxy: TermEventProxy,
    osc_scanner: OscCwdScanner,
    cols: usize,
    rows: usize,
}

impl TerminalEmulator {
    pub fn new(cols: usize, rows: usize) -> Self {
        let cols = cols.max(20);
        let rows = rows.max(5);
        let config = Config {
            scrolling_history: 10_000,
            ..Default::default()
        };
        let proxy = TermEventProxy::default();
        let term = Term::new(config, &TermSize { cols, rows }, proxy.clone());
        Self {
            term,
            processor: Processor::new(),
            proxy,
            osc_scanner: OscCwdScanner::default(),
            cols,
            rows,
        }
    }

    /// Feed raw PTY/SSH bytes into the terminal emulator. Returns newly detected CWD if changed.
    pub fn feed(&mut self, bytes: &[u8]) -> Option<String> {
        let cwd_change = self.osc_scanner.feed(bytes);
        self.processor.advance(&mut self.term, bytes);
        cwd_change
    }

    /// Drain any terminal query replies (e.g. DSR cursor position) that should be sent back to PTY.
    pub fn drain_pty_replies(&self) -> Vec<Vec<u8>> {
        self.proxy
            .state
            .lock()
            .map(|mut s| std::mem::take(&mut s.pty_replies))
            .unwrap_or_default()
    }

    /// Resize grid only when dimensions actually changed (prevents ConPTY repaint glitches).
    pub fn resize(&mut self, cols: usize, rows: usize) -> bool {
        let cols = cols.max(20);
        let rows = rows.max(5);
        if self.cols == cols && self.rows == rows {
            return false;
        }
        self.cols = cols;
        self.rows = rows;
        self.term.resize(TermSize { cols, rows });
        true
    }

    pub fn size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    pub fn scroll_display(&mut self, delta: i32) {
        self.term.scroll_display(Scroll::Delta(delta));
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    pub fn clear(&mut self) {
        self.feed(b"\x1b[2J\x1b[3J\x1b[H");
    }

    pub fn cwd(&self) -> Option<&str> {
        self.osc_scanner.last_cwd.as_deref()
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    pub fn snapshot(&self) -> TerminalSnapshot {
        let content = self.term.renderable_content();
        let display_offset = content.display_offset;
        let mode = content.mode;
        let cursor_visible = content.cursor.shape != CursorShape::Hidden && display_offset == 0;
        let cursor_col = content.cursor.point.column.0;
        let cursor_row = content.cursor.point.line.0.max(0) as usize;

        let default_cell = TerminalGridCell {
            ch: ' ',
            fg: TermPalette::FG,
            bg: TermPalette::BG,
            bold: false,
            italic: false,
            underline: false,
            dim: false,
            wide_spacer: false,
        };
        let mut rows_data = vec![vec![default_cell; self.cols]; self.rows];

        for indexed in content.display_iter {
            let line_idx = indexed.point.line.0 + display_offset as i32;
            if line_idx < 0 || (line_idx as usize) >= self.rows {
                continue;
            }
            let col_idx = indexed.point.column.0;
            if col_idx >= self.cols {
                continue;
            }
            let cell = indexed.cell;
            let flags = cell.flags;
            let mut fg = TermPalette::resolve(cell.fg, TermPalette::FG, TermPalette::BG);
            let mut bg = TermPalette::resolve(cell.bg, TermPalette::FG, TermPalette::BG);
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            let ch = if flags.contains(Flags::HIDDEN) {
                ' '
            } else {
                cell.c
            };
            rows_data[line_idx as usize][col_idx] = TerminalGridCell {
                ch,
                fg,
                bg,
                bold: flags.contains(Flags::BOLD),
                italic: flags.contains(Flags::ITALIC),
                underline: flags.contains(Flags::UNDERLINE),
                dim: flags.contains(Flags::DIM),
                wide_spacer: flags.contains(Flags::WIDE_CHAR_SPACER),
            };
        }

        let title = self.proxy.state.lock().ok().and_then(|s| s.title.clone());

        TerminalSnapshot {
            cols: self.cols,
            rows: self.rows,
            cursor_col,
            cursor_row,
            cursor_visible,
            display_offset,
            app_cursor_mode: mode.contains(TermMode::APP_CURSOR),
            bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
            title,
            cwd: self.osc_scanner.last_cwd.clone(),
            rows_data,
        }
    }

    /// Extract visible screen text (useful for copy / search).
    pub fn visible_text(&self) -> String {
        let grid = self.term.grid();
        let mut out = String::new();
        for row in 0..self.rows {
            let line = Line(row as i32);
            let mut line_str = String::with_capacity(self.cols);
            for col in 0..self.cols {
                let c = grid[line][Column(col)].c;
                line_str.push(c);
            }
            out.push_str(line_str.trim_end());
            out.push('\n');
        }
        out
    }

    /// Search visible lines case-insensitively and return matching row indices.
    pub fn search_visible(&self, query: &str) -> Vec<usize> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let grid = self.term.grid();
        let mut matches = Vec::new();
        for row in 0..self.rows {
            let line = Line(row as i32);
            let mut line_str = String::with_capacity(self.cols);
            for col in 0..self.cols {
                line_str.push(grid[line][Column(col)].c);
            }
            if line_str.to_lowercase().contains(&q) {
                matches.push(row);
            }
        }
        matches
    }
}

/// Encode a keyboard event into terminal VT/xterm input bytes.
pub fn encode_key_event(
    key: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
    app_cursor: bool,
) -> Option<Vec<u8>> {
    // Shift+Enter sends ESC+CR so CLIs like Claude Code insert a newline instead of submitting.
    if key.eq_ignore_ascii_case("enter") {
        if shift && !ctrl && !alt {
            return Some(b"\x1b\r".to_vec());
        }
        if alt {
            return Some(b"\x1b\r".to_vec());
        }
        return Some(b"\r".to_vec());
    }

    if key.eq_ignore_ascii_case("tab") {
        return Some(if shift {
            b"\x1b[Z".to_vec()
        } else {
            b"\t".to_vec()
        });
    }

    if key.eq_ignore_ascii_case("backspace") {
        return Some(if alt {
            b"\x1b\x7f".to_vec()
        } else if ctrl {
            b"\x08".to_vec()
        } else {
            b"\x7f".to_vec()
        });
    }

    if key.eq_ignore_ascii_case("escape") {
        return Some(b"\x1b".to_vec());
    }

    let arrow_prefix = if app_cursor && !ctrl && !alt && !shift {
        "\x1bO"
    } else {
        "\x1b["
    };

    let special = match key.to_lowercase().as_str() {
        "up" => Some(format!("{arrow_prefix}A")),
        "down" => Some(format!("{arrow_prefix}B")),
        "right" => Some(format!("{arrow_prefix}C")),
        "left" => Some(format!("{arrow_prefix}D")),
        "home" => Some("\x1b[H".into()),
        "end" => Some("\x1b[F".into()),
        "delete" => Some("\x1b[3~".into()),
        "insert" => Some("\x1b[2~".into()),
        "pageup" => Some("\x1b[5~".into()),
        "pagedown" => Some("\x1b[6~".into()),
        "f1" => Some("\x1bOP".into()),
        "f2" => Some("\x1bOQ".into()),
        "f3" => Some("\x1bOR".into()),
        "f4" => Some("\x1bOS".into()),
        "f5" => Some("\x1b[15~".into()),
        "f6" => Some("\x1b[17~".into()),
        "f7" => Some("\x1b[18~".into()),
        "f8" => Some("\x1b[19~".into()),
        "f9" => Some("\x1b[20~".into()),
        "f10" => Some("\x1b[21~".into()),
        "f11" => Some("\x1b[23~".into()),
        "f12" => Some("\x1b[24~".into()),
        "space" => Some(if ctrl { "\x00".into() } else { " ".into() }),
        _ => None,
    };
    if let Some(seq) = special {
        return Some(seq.into_bytes());
    }

    if ctrl && key.len() == 1 {
        let ch = key.chars().next()?;
        let lower = ch.to_ascii_lowercase();
        let ctrl_byte = match lower {
            'a'..='z' => Some((lower as u8) - b'a' + 1),
            '[' => Some(0x1b),
            '\\' => Some(0x1c),
            ']' => Some(0x1d),
            '^' | '6' => Some(0x1e),
            '_' | '-' => Some(0x1f),
            _ => None,
        };
        if let Some(b) = ctrl_byte {
            return Some(if alt { vec![0x1b, b] } else { vec![b] });
        }
    }

    if alt && key.len() == 1 {
        let mut out = vec![0x1b];
        out.extend_from_slice(key.as_bytes());
        return Some(out);
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_text_and_tracks_osc99_and_osc7_cwd() {
        let mut emu = TerminalEmulator::new(80, 24);
        let cwd1 = emu.feed(b"\x1b]9;9;\"C:\\Users\\dev\\termivex\"\x07hello world\r\n");
        assert_eq!(cwd1.as_deref(), Some(r"C:\Users\dev\termivex"));
        assert!(emu.visible_text().contains("hello world"));

        let cwd2 = emu.feed(b"\x1b]7;file://myhost/home/dev/my%20app\x1b\\");
        assert_eq!(cwd2.as_deref(), Some("/home/dev/my app"));
    }

    #[test]
    fn deduplicates_identical_resizes() {
        let mut emu = TerminalEmulator::new(100, 30);
        assert!(!emu.resize(100, 30));
        assert!(emu.resize(120, 40));
        assert!(!emu.resize(120, 40));
    }

    #[test]
    fn encodes_shift_enter_and_ctrl_c() {
        assert_eq!(
            encode_key_event("enter", false, false, true, false),
            Some(b"\x1b\r".to_vec())
        );
        assert_eq!(
            encode_key_event("enter", false, false, false, false),
            Some(b"\r".to_vec())
        );
        assert_eq!(
            encode_key_event("c", true, false, false, false),
            Some(vec![0x03])
        );
    }
}
