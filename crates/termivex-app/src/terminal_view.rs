//! Native GPU-accelerated Terminal Emulator view powered by `termivex-terminal` (`alacritty_terminal`).

use crate::theme::{self, ACCENT, ACCENT_SOFT, CANVAS, CHROME, FG, LINE, MUTED, RAISED, SURFACE};
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::sync::{Arc, Mutex};
use termivex_core::CoreState;
use termivex_core::clipboard_manager::{
    CLIPBOARD_READ_TIMEOUT, read_clipboard_with_timeout, write_clipboard_text,
};
use termivex_terminal::{TermPalette, TerminalEmulator, encode_key_event};

const FONT_SIZE_PX: f32 = 13.5;
const CELL_HEIGHT_PX: f32 = 20.5;
const GRID_PAD_X: f32 = 12.0;
const GRID_PAD_Y: f32 = 10.0;

pub struct TerminalView {
    core: Arc<CoreState>,
    rt: tokio::runtime::Handle,
    pub session_id: Option<String>,
    emulator: Arc<Mutex<TerminalEmulator>>,
    focus_handle: FocusHandle,
    search_open: bool,
    search_input: Entity<InputState>,
    last_bounds_cells: (usize, usize),
    measured_cell_width: f32,
    toast: Option<String>,
}

impl TerminalView {
    pub fn new(
        core: Arc<CoreState>,
        rt: tokio::runtime::Handle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Find in terminal..."));
        Self {
            core,
            rt,
            session_id: None,
            emulator: Arc::new(Mutex::new(TerminalEmulator::new(100, 30))),
            focus_handle: cx.focus_handle(),
            search_open: false,
            search_input,
            last_bounds_cells: (100, 30),
            measured_cell_width: 8.15,
            toast: None,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle.focus(window, cx);
    }

    pub fn set_session_id(&mut self, session_id: String, cx: &mut Context<Self>) {
        self.session_id = Some(session_id.clone());
        let (cols, rows) = self.last_bounds_cells;
        let core = self.core.clone();
        self.rt.spawn(async move {
            let _ = core
                .resize_terminal(&session_id, cols as u16, rows as u16)
                .await;
        });
        cx.notify();
    }

    /// Feed raw PTY/SSH output bytes into `alacritty_terminal`. Returns updated CWD if OSC 9;9/7 fired.
    pub fn feed_bytes(&mut self, bytes: &[u8], cx: &mut Context<Self>) -> Option<String> {
        let (cwd, replies) = {
            let mut emu = self.emulator.lock().ok()?;
            let cwd = emu.feed(bytes);
            let replies = emu.drain_pty_replies();
            (cwd, replies)
        };
        if !replies.is_empty()
            && let Some(sid) = self.session_id.clone()
        {
            let core = self.core.clone();
            self.rt.spawn(async move {
                for reply in replies {
                    let _ = core.write_terminal(&sid, &reply).await;
                }
            });
        }
        cx.notify();
        cwd
    }

    pub fn feed_status_line(&mut self, msg: &str, cx: &mut Context<Self>) {
        let _ = self.feed_bytes(msg.as_bytes(), cx);
    }

    pub fn send_bytes(&self, bytes: Vec<u8>) {
        let Some(sid) = self.session_id.clone() else {
            return;
        };
        let core = self.core.clone();
        self.rt.spawn(async move {
            let _ = core.write_terminal(&sid, &bytes).await;
        });
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if let Ok(mut emu) = self.emulator.lock() {
            emu.clear();
        }
        cx.notify();
    }

    pub fn copy_visible(&mut self, cx: &mut Context<Self>) {
        if let Ok(emu) = self.emulator.lock() {
            let text = emu.visible_text();
            std::thread::spawn(move || {
                let _ = write_clipboard_text(text);
            });
            self.toast = Some("Copied terminal screen".into());
            cx.notify();
        }
    }

    pub fn smart_paste(&mut self, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id.clone() else {
            return;
        };
        let core = self.core.clone();
        let bracketed = self
            .emulator
            .lock()
            .ok()
            .is_some_and(|e| e.snapshot().bracketed_paste);
        self.toast = Some("Pasting...".into());
        cx.notify();

        self.rt.spawn(async move {
            let res =
                tokio::task::spawn_blocking(|| read_clipboard_with_timeout(CLIPBOARD_READ_TIMEOUT))
                    .await;
            if let Ok(Ok(payload)) = res
                && !payload.content.is_empty()
            {
                let mut bytes = Vec::new();
                if bracketed && payload.kind == "text" {
                    bytes.extend_from_slice(b"\x1b[200~");
                    bytes.extend_from_slice(payload.content.as_bytes());
                    bytes.extend_from_slice(b"\x1b[201~");
                } else {
                    bytes.extend_from_slice(payload.content.as_bytes());
                }
                let _ = core.write_terminal(&sid, &bytes).await;
            }
        });
    }

    pub fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = !self.search_open;
        if self.search_open {
            self.search_input.update(cx, |s, cx| s.focus(window, cx));
        } else {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    fn sync_size_from_pixels(&mut self, width_px: f32, height_px: f32, cell_width_px: f32) {
        if width_px < 80.0 || height_px < 40.0 || cell_width_px < 4.0 {
            return;
        }
        self.measured_cell_width = cell_width_px;
        let cols = ((width_px - GRID_PAD_X * 2.0) / cell_width_px)
            .floor()
            .max(20.0) as usize;
        let rows = ((height_px - GRID_PAD_Y * 2.0) / CELL_HEIGHT_PX)
            .floor()
            .max(5.0) as usize;
        if (cols, rows) == self.last_bounds_cells {
            return;
        }
        self.last_bounds_cells = (cols, rows);
        let changed = self
            .emulator
            .lock()
            .ok()
            .is_some_and(|mut e| e.resize(cols, rows));
        if changed && let Some(sid) = self.session_id.clone() {
            let core = self.core.clone();
            self.rt.spawn(async move {
                let _ = core.resize_terminal(&sid, cols as u16, rows as u16).await;
            });
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let ctrl = ks.modifiers.control;
        let alt = ks.modifiers.alt;
        let shift = ks.modifiers.shift;
        let cmd = ks.modifiers.platform;

        // App shortcuts while terminal is focused
        if (ctrl && shift && ks.key.eq_ignore_ascii_case("v"))
            || (cmd && ks.key.eq_ignore_ascii_case("v"))
        {
            self.smart_paste(cx);
            cx.stop_propagation();
            return;
        }
        if (ctrl && shift && ks.key.eq_ignore_ascii_case("c"))
            || (cmd && ks.key.eq_ignore_ascii_case("c"))
        {
            self.copy_visible(cx);
            cx.stop_propagation();
            return;
        }
        if (ctrl && shift && ks.key.eq_ignore_ascii_case("f"))
            || (cmd && ks.key.eq_ignore_ascii_case("f"))
        {
            self.toggle_search(window, cx);
            cx.stop_propagation();
            return;
        }

        // Scrollback shortcuts
        if shift && ks.key.eq_ignore_ascii_case("pageup") {
            if let Ok(mut emu) = self.emulator.lock() {
                emu.scroll_display(10);
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if shift && ks.key.eq_ignore_ascii_case("pagedown") {
            if let Ok(mut emu) = self.emulator.lock() {
                emu.scroll_display(-10);
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }

        // Snap to bottom on typing
        let app_cursor = if let Ok(mut emu) = self.emulator.lock() {
            emu.scroll_to_bottom();
            emu.snapshot().app_cursor_mode
        } else {
            false
        };

        if let Some(encoded) = encode_key_event(&ks.key, ctrl, alt, shift, app_cursor) {
            self.send_bytes(encoded);
            cx.stop_propagation();
            return;
        }

        // Printable text (handles Unicode, shifted symbols, etc.)
        if !ctrl
            && !cmd
            && let Some(ref key_char) = ks.key_char
            && !key_char.is_empty()
        {
            let mut bytes = Vec::new();
            if alt {
                bytes.push(0x1b);
            }
            bytes.extend_from_slice(key_char.as_bytes());
            self.send_bytes(bytes);
            cx.stop_propagation();
        }
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = self
            .emulator
            .lock()
            .map(|e| e.snapshot())
            .unwrap_or_else(|_| TerminalEmulator::new(80, 24).snapshot());

        let search_query = self.search_input.read(cx).value().to_string();
        let search_matches: Vec<usize> = if self.search_open && !search_query.trim().is_empty() {
            self.emulator
                .lock()
                .map(|e| e.search_visible(&search_query))
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let is_focused = self.focus_handle.is_focused(window);
        let entity_weak = cx.entity().downgrade();
        let mono_family = theme::mono_font();

        // Measure the exact advance width of a monospace cell from the loaded font.
        let measure_run = TextRun {
            len: 1,
            font: Font {
                family: mono_family.clone(),
                weight: FontWeight::NORMAL,
                style: FontStyle::Normal,
                features: FontFeatures::default(),
                fallbacks: None,
            },
            color: Hsla::from(theme::c(FG)),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let measured = window
            .text_system()
            .shape_line("M".into(), px(FONT_SIZE_PX), &[measure_run], None)
            .width;
        let cell_w_f32: f32 = f32::from(measured).max(6.0);
        let cell_w = px(cell_w_f32);
        let cell_h = px(CELL_HEIGHT_PX);
        let font_size = px(FONT_SIZE_PX);

        // Strict fixed-cell GPU terminal canvas: every column is locked to `x0 + col * cell_w`.
        let search_match_count = search_matches.len();
        let display_offset = snapshot.display_offset;
        let terminal_canvas = canvas(
            move |bounds, _window, cx| {
                if let Some(view) = entity_weak.upgrade() {
                    let w: f32 = bounds.size.width.into();
                    let h: f32 = bounds.size.height.into();
                    view.update(cx, |this, _| {
                        this.sync_size_from_pixels(w, h, cell_w_f32);
                    });
                }
                bounds
            },
            move |bounds, _, window, cx| {
                let x0 = bounds.origin.x + px(GRID_PAD_X);
                let y0 = bounds.origin.y + px(GRID_PAD_Y);
                let row_w = (bounds.size.width - px(GRID_PAD_X * 2.0)).max(px(0.));
                let match_bg = Hsla::from(theme::c(RAISED));
                let muted_fg = Hsla::from(theme::c(MUTED));

                for (row_idx, row_cells) in snapshot.rows_data.iter().enumerate() {
                    let y = y0 + px(row_idx as f32 * CELL_HEIGHT_PX);

                    if search_matches.contains(&row_idx) {
                        window.paint_quad(fill(
                            Bounds::new(point(x0, y), size(row_w, cell_h)),
                            match_bg,
                        ));
                    }

                    // Pass 1: paint contiguous cell backgrounds + cursor block on exact cell grid
                    let mut bg_start: Option<(usize, [u8; 3])> = None;
                    for (col_idx, cell) in row_cells.iter().enumerate() {
                        let is_cursor = snapshot.cursor_visible
                            && row_idx == snapshot.cursor_row
                            && col_idx == snapshot.cursor_col;
                        let bg = if is_cursor {
                            TermPalette::CURSOR
                        } else {
                            cell.bg
                        };

                        match bg_start {
                            Some((_, cur_bg)) if cur_bg == bg => {}
                            Some((start_col, cur_bg)) => {
                                if cur_bg != TermPalette::BG {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(x0 + cell_w * start_col as f32, y),
                                            size(cell_w * (col_idx - start_col) as f32, cell_h),
                                        ),
                                        Hsla::from(theme::rgb_bytes(cur_bg)),
                                    ));
                                }
                                bg_start = Some((col_idx, bg));
                            }
                            None => bg_start = Some((col_idx, bg)),
                        }
                    }
                    if let Some((start_col, cur_bg)) = bg_start
                        && cur_bg != TermPalette::BG
                    {
                        let span = row_cells.len().saturating_sub(start_col);
                        window.paint_quad(fill(
                            Bounds::new(
                                point(x0 + cell_w * start_col as f32, y),
                                size(cell_w * span as f32, cell_h),
                            ),
                            Hsla::from(theme::rgb_bytes(cur_bg)),
                        ));
                    }

                    // Pass 2: paint text segments locked to `force_width: Some(cell_w)`.
                    let mut seg_start_col: usize = 0;
                    let mut seg_text = String::with_capacity(row_cells.len());
                    let mut seg_runs: Vec<TextRun> = Vec::with_capacity(16);

                    let flush_segment = |start_col: usize,
                                         text: &mut String,
                                         runs: &mut Vec<TextRun>,
                                         window: &mut Window,
                                         cx: &mut App| {
                        if text.is_empty() {
                            return;
                        }
                        let shaped = window.text_system().shape_line(
                            SharedString::from(std::mem::take(text)),
                            font_size,
                            runs,
                            Some(cell_w),
                        );
                        let _ = shaped.paint(
                            point(x0 + cell_w * start_col as f32, y),
                            cell_h,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                        runs.clear();
                    };

                    for (col_idx, cell) in row_cells.iter().enumerate() {
                        if cell.wide_spacer {
                            continue;
                        }
                        let is_wide = row_cells
                            .get(col_idx + 1)
                            .is_some_and(|next| next.wide_spacer);
                        let is_cursor = snapshot.cursor_visible
                            && row_idx == snapshot.cursor_row
                            && col_idx == snapshot.cursor_col;

                        let fg_hsla = if is_cursor {
                            Hsla::from(theme::rgb_bytes(TermPalette::BG))
                        } else if cell.dim {
                            muted_fg
                        } else {
                            Hsla::from(theme::rgb_bytes(cell.fg))
                        };

                        let font = Font {
                            family: mono_family.clone(),
                            weight: if cell.bold {
                                FontWeight::BOLD
                            } else {
                                FontWeight::NORMAL
                            },
                            style: if cell.italic {
                                FontStyle::Italic
                            } else {
                                FontStyle::Normal
                            },
                            features: FontFeatures::default(),
                            fallbacks: None,
                        };
                        let underline = if cell.underline {
                            Some(UnderlineStyle {
                                thickness: px(1.),
                                color: Some(fg_hsla),
                                wavy: false,
                            })
                        } else {
                            None
                        };

                        let ch = cell.ch;
                        let ch_len = ch.len_utf8();

                        if is_wide {
                            flush_segment(seg_start_col, &mut seg_text, &mut seg_runs, window, cx);
                            let wide_run = TextRun {
                                len: ch_len,
                                font,
                                color: fg_hsla,
                                background_color: None,
                                underline,
                                strikethrough: None,
                            };
                            let shaped = window.text_system().shape_line(
                                SharedString::from(ch.to_string()),
                                font_size,
                                &[wide_run],
                                None,
                            );
                            let _ = shaped.paint(
                                point(x0 + cell_w * col_idx as f32, y),
                                cell_h,
                                TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                            seg_start_col = col_idx + 2;
                            continue;
                        }

                        if seg_text.is_empty() {
                            seg_start_col = col_idx;
                        }
                        seg_text.push(ch);

                        let can_merge = seg_runs.last().is_some_and(|last| {
                            last.color == fg_hsla
                                && last.font.weight == font.weight
                                && last.font.style == font.style
                                && last.underline.is_some() == underline.is_some()
                        });
                        if can_merge {
                            if let Some(last) = seg_runs.last_mut() {
                                last.len += ch_len;
                            }
                        } else {
                            seg_runs.push(TextRun {
                                len: ch_len,
                                font,
                                color: fg_hsla,
                                background_color: None,
                                underline,
                                strikethrough: None,
                            });
                        }
                    }

                    flush_segment(seg_start_col, &mut seg_text, &mut seg_runs, window, cx);
                }
            },
        )
        .size_full();

        div()
            .id("terminal-surface")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::c(CANVAS))
            .overflow_hidden()
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_handle.focus(window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    this.focus_handle.focus(window, cx);
                    this.smart_paste(cx);
                }),
            )
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let delta_y: f32 = match ev.delta {
                    ScrollDelta::Lines(p) => p.y,
                    ScrollDelta::Pixels(p) => {
                        let py: f32 = p.y.into();
                        py / 24.0
                    }
                };
                let lines = (delta_y * 3.0).round() as i32;
                if lines != 0 {
                    if let Ok(mut emu) = this.emulator.lock() {
                        emu.scroll_display(lines);
                    }
                    cx.notify();
                }
            }))
            // Optional inline Search Bar
            .when(self.search_open, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1p5()
                        .bg(theme::c(CHROME))
                        .border_b_1()
                        .border_color(theme::c(LINE))
                        .child(
                            div().w(px(260.)).child(
                                Input::new(&self.search_input).small().focus_bordered(false),
                            ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::c(MUTED))
                                .child(format!("{search_match_count} line(s)")),
                        )
                        .child(
                            Button::new("close-term-search")
                                .ghost()
                                .xsmall()
                                .label("Close")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_search(window, cx);
                                })),
                        ),
                )
            })
            // True GPU Cell-Grid Terminal Canvas
            .child(
                div()
                    .flex_1()
                    .size_full()
                    .overflow_hidden()
                    .when(!is_focused, |d| d.opacity(0.96))
                    .child(terminal_canvas),
            )
            // Scrollback indicator pill
            .when(display_offset > 0, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom_3()
                        .right_4()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .bg(theme::c(SURFACE))
                        .border_1()
                        .border_color(theme::c(ACCENT))
                        .text_xs()
                        .text_color(theme::c(FG))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if let Ok(mut emu) = this.emulator.lock() {
                                    emu.scroll_to_bottom();
                                }
                                cx.notify();
                            }),
                        )
                        .child(theme::icon(IconName::ArrowUp, 12.0, ACCENT_SOFT))
                        .child(format!("{display_offset} lines · Jump to bottom")),
                )
            })
            // Brief status toast
            .when_some(self.toast.clone(), |d, msg| {
                d.child(
                    div()
                        .absolute()
                        .top_2()
                        .right_3()
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .bg(theme::c(SURFACE))
                        .border_1()
                        .border_color(theme::c(LINE))
                        .text_xs()
                        .text_color(theme::c(FG))
                        .child(msg),
                )
            })
    }
}
