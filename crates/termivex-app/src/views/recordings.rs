use crate::TermivexApp;
use crate::theme::{
    self, ACCENT, ACCENT_SOFT, CANVAS, FAINT, FG, HdButtonExt as _, LINE, MUTED, OK, OK_SOFT, SOFT,
    SURFACE, WARN, WARN_SOFT,
};
use chrono::{DateTime, Local};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use termivex_core::clipboard_manager::write_clipboard_text;
use termivex_core::recording::{
    SessionRecorder, delete_recording, format_recording_timer, open_folder_in_file_manager,
};
use termivex_core::server_status::format_bytes_compact;

fn recommended_asciinema_install_cmd() -> &'static str {
    if cfg!(target_os = "macos") {
        "brew install asciinema"
    } else if cfg!(target_os = "windows") {
        "pipx install asciinema"
    } else if std::path::Path::new("/etc/arch-release").exists() {
        "sudo pacman -S asciinema"
    } else if std::path::Path::new("/etc/debian_version").exists() {
        "sudo apt install asciinema"
    } else {
        "pipx install asciinema"
    }
}

fn format_recorded_time(ts: Option<i64>) -> String {
    let Some(secs) = ts else {
        return "Unknown time".into();
    };
    DateTime::from_timestamp(secs, 0)
        .map(|dt| {
            dt.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| "Unknown time".into())
}

impl TermivexApp {
    pub fn render_recordings_view(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let dir_display = SessionRecorder::default_recordings_dir()
            .to_string_lossy()
            .to_string();
        let asciinema_ver = self.asciinema_version.clone();
        let has_asciinema = asciinema_ver.is_some();
        let install_cmd = recommended_asciinema_install_cmd();

        div()
            .flex_1()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::c(CANVAS))
            .overflow_hidden()
            // Header
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_5()
                    .py_3p5()
                    .border_b_1()
                    .border_color(theme::c(LINE))
                    .child(theme::page_title(
                        IconName::Video,
                        "Session Recordings",
                        "Saved asciinema v2 (.cast) recordings locked to owner-only permissions (0600).",
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .when_some(asciinema_ver, |d, ver| {
                                d.child(
                                    div()
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .bg(theme::hsla(OK).opacity(0.14))
                                        .border_1()
                                        .border_color(theme::c(OK))
                                        .font_family(theme::mono_font())
                                        .text_xs()
                                        .text_color(theme::c(OK_SOFT))
                                        .child(ver),
                                )
                            })
                            .child(
                                Button::new("rec-open-folder")
                                    .hd_surface()
                                    .hd()
                                    .icon(Icon::new(IconName::FolderOpen))
                                    .label("Open Folder")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let dir = SessionRecorder::default_recordings_dir();
                                        if let Err(e) = open_folder_in_file_manager(&dir) {
                                            this.banner_error = Some(e.to_string());
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("rec-refresh")
                                    .hd_outline()
                                    .hd()
                                    .icon(Icon::new(IconName::RefreshCw))
                                    .label("Refresh")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_recordings(cx);
                                    })),
                            ),
                    ),
            )
            // Scrollable body
            .child(
                div()
                    .id("recordings-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_4()
                    // Explicit warning when asciinema CLI is missing
                    .when(!has_asciinema, |d| {
                        d.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .p_4()
                                .rounded_xl()
                                .bg(theme::hsla(WARN).opacity(0.14))
                                .border_1()
                                .border_color(theme::c(WARN))
                                .flex()
                                .flex_row()
                                .items_start()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_row()
                                        .items_start()
                                        .gap_2p5()
                                        .child(div().flex_shrink_0().mt_0p5().child(theme::icon(
                                            IconName::TriangleAlert,
                                            16.0,
                                            WARN_SOFT,
                                        )))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme::c(WARN_SOFT))
                                                        .child("`asciinema` command not found on PATH"),
                                                )
                                                .child(
                                                    div()
                                                        .whitespace_normal()
                                                        .text_xs()
                                                        .text_color(theme::c(SOFT))
                                                        .child(format!(
                                                            "You can still record and replay .cast sessions directly inside Termivex (Built-in Replay). To play or export .cast files from your system terminal, install asciinema first: `{install_cmd}`."
                                                        )),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1p5()
                                        .flex_shrink_0()
                                        .child(
                                            Button::new("rec-copy-install")
                                                .hd_surface()
                                                .hd_compact()
                                                .icon(Icon::new(IconName::Copy))
                                                .label("Copy Install Cmd")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let cmd = install_cmd.to_string();
                                                    std::thread::spawn(move || {
                                                        let _ = write_clipboard_text(cmd);
                                                    });
                                                    this.banner_info = Some(format!(
                                                        "Copied `{install_cmd}` to clipboard."
                                                    ));
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("rec-recheck-cli")
                                                .hd_outline()
                                                .hd_compact()
                                                .icon(Icon::new(IconName::RefreshCw))
                                                .label("Recheck")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.refresh_recordings(cx);
                                                })),
                                        ),
                                ),
                        )
                    })
                    // Storage location bar
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .px_3()
                            .py_2()
                            .rounded_lg()
                            .bg(theme::c(SURFACE))
                            .border_1()
                            .border_color(theme::c(LINE))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .flex_shrink_0()
                                            .child("Recordings folder:"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_family(theme::mono_font())
                                            .text_color(theme::c(SOFT))
                                            .truncate()
                                            .child(dir_display.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(FAINT))
                                    .flex_shrink_0()
                                    .child(format!("{} file(s)", self.recordings.len())),
                            ),
                    )
                    // Recordings list or empty state
                    .child(if self.recordings.is_empty() {
                        theme::empty_state(
                            IconName::Video,
                            "No session recordings yet",
                            "Open any local or SSH terminal tab and click Record in the top toolbar to save an asciinema v2 (.cast) recording here.",
                        )
                        .into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_col()
                            .gap_2p5()
                            .w_full()
                            .children(self.recordings.iter().map(|rec| {
                                let rec_play = rec.clone();
                                let path_asc = rec.path.clone();
                                let title_asc = rec
                                    .title
                                    .clone()
                                    .unwrap_or_else(|| rec.filename.clone());
                                let path_copy = rec.path.to_string_lossy().to_string();
                                let path_del = rec.path.clone();
                                let display_title = rec
                                    .title
                                    .clone()
                                    .unwrap_or_else(|| rec.filename.clone());
                                let duration_str =
                                    format_recording_timer(rec.duration_secs.round() as u64);
                                let size_str = format_bytes_compact(rec.file_size_bytes);
                                let when_str = format_recorded_time(rec.timestamp);

                                div()
                                    .w_full()
                                    .min_w_0()
                                    .p_4()
                                    .rounded_xl()
                                    .bg(theme::c(SURFACE))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_2()
                                                    .min_w_0()
                                                    .child(div().flex_shrink_0().child(
                                                        theme::icon(
                                                            IconName::Video,
                                                            14.0,
                                                            ACCENT_SOFT,
                                                        ),
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(theme::c(FG))
                                                            .truncate()
                                                            .child(display_title),
                                                    )
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded_sm()
                                                            .bg(theme::hsla(ACCENT).opacity(0.14))
                                                            .font_family(theme::mono_font())
                                                            .text_xs()
                                                            .text_color(theme::c(ACCENT_SOFT))
                                                            .flex_shrink_0()
                                                            .child(duration_str),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .gap_2()
                                                    .text_xs()
                                                    .font_family(theme::mono_font())
                                                    .text_color(theme::c(MUTED))
                                                    .child(rec.filename.clone())
                                                    .child("·")
                                                    .child(format!("{}×{}", rec.width, rec.height))
                                                    .child("·")
                                                    .child(size_str)
                                                    .child("·")
                                                    .child(when_str),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .flex_shrink_0()
                                            .child(
                                                Button::new(SharedString::from(format!(
                                                    "rec-play-{}",
                                                    rec.filename
                                                )))
                                                .primary()
                                                .hd_compact()
                                                .icon(Icon::new(IconName::Play))
                                                .label("Replay")
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.play_recording_native(
                                                            rec_play.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                )),
                                            )
                                            .when(has_asciinema, |d| {
                                                d.child(
                                                    Button::new(SharedString::from(format!(
                                                        "rec-asc-{}",
                                                        rec.filename
                                                    )))
                                                    .hd_surface()
                                                    .hd_compact()
                                                    .icon(Icon::new(IconName::Terminal))
                                                    .label("asciinema")
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.play_recording_with_asciinema(
                                                                path_asc.clone(),
                                                                title_asc.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                                )
                                            })
                                            .child(
                                                Button::new(SharedString::from(format!(
                                                    "rec-copy-{}",
                                                    rec.filename
                                                )))
                                                .hd_outline()
                                                .hd_icon()
                                                .icon(Icon::new(IconName::Copy))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let p = path_copy.clone();
                                                    std::thread::spawn(move || {
                                                        let _ = write_clipboard_text(p);
                                                    });
                                                    this.banner_info = Some(
                                                        "Recording path copied to clipboard."
                                                            .into(),
                                                    );
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                Button::new(SharedString::from(format!(
                                                    "rec-del-{}",
                                                    rec.filename
                                                )))
                                                .hd_outline()
                                                .hd_icon()
                                                .icon(Icon::new(IconName::Trash))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    match delete_recording(&path_del) {
                                                        Ok(()) => {
                                                            this.banner_info = Some(
                                                                "Recording deleted.".into(),
                                                            );
                                                            this.refresh_recordings(cx);
                                                        }
                                                        Err(e) => {
                                                            this.banner_error =
                                                                Some(e.to_string());
                                                            cx.notify();
                                                        }
                                                    }
                                                })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
    }
}
