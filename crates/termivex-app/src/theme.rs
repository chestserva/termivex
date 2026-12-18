//! Warm-dark Termivex design tokens, GPUI Kit theme sync, and shared UI primitives.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{
    AnyElement, App, Entity, FontWeight, Hsla, IntoElement, ParentElement, Rgba, SharedString,
    Styled, Window, div, img, px, rgb,
};
use std::sync::OnceLock;

static UI_FONT: OnceLock<SharedString> = OnceLock::new();
static MONO_FONT: OnceLock<SharedString> = OnceLock::new();

const UI_FONT_CANDIDATES: &[&str] = &[
    "Adwaita Sans",
    "Inter",
    "Plus Jakarta Sans",
    "Geist",
    "SF Pro Text",
    "Segoe UI Variable",
    "Manrope",
    "Noto Sans",
];

const MONO_FONT_CANDIDATES: &[&str] = &[
    "JetBrainsMono Nerd Font",
    "JetBrainsMono NF",
    "CaskaydiaMono Nerd Font",
    "Geist Mono",
    "JetBrains Mono",
    "Adwaita Mono",
    "Cascadia Mono",
    "FiraCode Nerd Font",
    "Fira Code",
    "iA Writer Mono S",
    "SF Mono",
    "Liberation Mono",
    "Noto Sans Mono",
];

/// Resolve best installed modern UI & monospace fonts once at startup.
pub fn init_fonts(cx: &App) {
    let installed = cx.text_system().all_font_names();
    let pick = |candidates: &[&str], fallback: &'static str| -> SharedString {
        for &cand in candidates {
            if let Some(exact) = installed.iter().find(|n| n.eq_ignore_ascii_case(cand)) {
                return SharedString::from(exact.clone());
            }
        }
        SharedString::from(fallback)
    };
    let _ = UI_FONT.set(pick(UI_FONT_CANDIDATES, "sans-serif"));
    let _ = MONO_FONT.set(pick(MONO_FONT_CANDIDATES, "monospace"));
}

#[inline]
pub fn ui_font() -> SharedString {
    UI_FONT
        .get()
        .cloned()
        .unwrap_or_else(|| SharedString::from("Manrope"))
}

#[inline]
pub fn mono_font() -> SharedString {
    MONO_FONT
        .get()
        .cloned()
        .unwrap_or_else(|| SharedString::from("JetBrainsMono Nerd Font"))
}

pub const CHROME: u32 = 0x1a1918; // titlebar, sidebar, deep wells
pub const CANVAS: u32 = 0x222120; // main content & terminal background
pub const SURFACE: u32 = 0x2b2a28; // cards, panels, modals
pub const RAISED: u32 = 0x353431; // hover / selected
pub const RAISED_2: u32 = 0x403e3a; // stronger hover / active pills

pub const LINE_SUBTLE: u32 = 0x2d2c29;
pub const LINE: u32 = 0x3a3834;
pub const LINE_STRONG: u32 = 0x4a4741;

pub const FG: u32 = 0xf2f0e8;
pub const SOFT: u32 = 0xcfcbc1;
pub const MUTED: u32 = 0x9b978c;
pub const FAINT: u32 = 0x6f6c64;

pub const ACCENT_SOFT: u32 = 0xe8a387;
pub const ACCENT: u32 = 0xd97757;
pub const ACCENT_STRONG: u32 = 0xc2603f;
pub const ACCENT_ACTIVE: u32 = 0xae5234;

pub const OK_SOFT: u32 = 0xa9c497;
pub const OK: u32 = 0x8fae7b;
pub const WARN_SOFT: u32 = 0xe3bd78;
pub const WARN: u32 = 0xd6a656;
pub const DANGER_SOFT: u32 = 0xe6928b;
pub const DANGER: u32 = 0xd9726b;
pub const DANGER_STRONG: u32 = 0xbb554f;
pub const INFO_SOFT: u32 = 0xa3bdd6;

#[inline]
pub fn c(hex: u32) -> Rgba {
    rgb(hex)
}

#[inline]
pub fn hsla(hex: u32) -> Hsla {
    Hsla::from(rgb(hex))
}

#[inline]
pub fn rgb_bytes(bytes: [u8; 3]) -> Rgba {
    let hex = ((bytes[0] as u32) << 16) | ((bytes[1] as u32) << 8) | (bytes[2] as u32);
    rgb(hex)
}

/// Crisp monochrome Lucide SVG icon helper (never uses color emojis).
pub fn icon(name: IconName, size_px: f32, color: u32) -> impl IntoElement {
    Icon::new(name).size(px(size_px)).text_color(c(color))
}

/// Standardized HD Termivex button styling (replaces cramped 20px `.xsmall()` pills).
pub trait HdButtonExt: Sized {
    /// 32px standard action button (page headers, modal footers, primary CTAs).
    fn hd(self) -> Self;
    /// 28px crisp compact action button (cards, toolbars, side panels, banners).
    fn hd_compact(self) -> Self;
    /// 28x28 crisp icon-only button (copy, edit, delete, close).
    fn hd_icon(self) -> Self;
    /// Elevated secondary button with crisp 1px hairline border.
    fn hd_surface(self) -> Self;
    /// Subtle hairline-outlined ghost button for secondary card/toolbar actions.
    fn hd_outline(self) -> Self;
}

impl HdButtonExt for Button {
    fn hd(self) -> Self {
        self.small()
            .h(px(32.))
            .px_3p5()
            .rounded_lg()
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
    }

    fn hd_compact(self) -> Self {
        self.small()
            .h(px(28.))
            .px_2p5()
            .rounded_md()
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
    }

    fn hd_icon(self) -> Self {
        self.small()
            .w(px(28.))
            .h(px(28.))
            .rounded_md()
            .cursor_pointer()
    }

    fn hd_surface(self) -> Self {
        self.secondary()
            .border_1()
            .border_color(c(LINE_STRONG))
            .cursor_pointer()
    }

    fn hd_outline(self) -> Self {
        self.ghost()
            .border_1()
            .border_color(c(LINE))
            .cursor_pointer()
    }
}

/// Clean single-bordered form input (roomy 38px height, dark well, zero double focus-ring).
pub fn clean_input(state: &Entity<InputState>) -> impl IntoElement {
    div()
        .w_full()
        .h(px(38.))
        .px_3()
        .rounded_lg()
        .bg(c(CHROME))
        .border_1()
        .border_color(c(LINE))
        .flex()
        .items_center()
        .child(
            Input::new(state)
                .appearance(false)
                .focus_bordered(false)
                .w_full(),
        )
}

/// Clean compact single-bordered search input (34px height, zero double focus-ring).
pub fn search_input(state: &Entity<InputState>) -> impl IntoElement {
    div()
        .w_full()
        .h(px(34.))
        .px_3()
        .rounded_lg()
        .bg(c(CHROME))
        .border_1()
        .border_color(c(LINE))
        .flex()
        .items_center()
        .gap_2()
        .child(icon(IconName::Search, 14.0, MUTED))
        .child(
            div().flex_1().min_w_0().child(
                Input::new(state)
                    .appearance(false)
                    .focus_bordered(false)
                    .w_full(),
            ),
        )
}

/// Clean single-bordered multi-line textarea (dark well, zero double focus-ring).
pub fn clean_textarea(state: &Entity<TextareaState>, height_px: f32) -> impl IntoElement {
    div()
        .w_full()
        .h(px(height_px))
        .p_2()
        .rounded_lg()
        .bg(c(CHROME))
        .border_1()
        .border_color(c(LINE))
        .child(
            Textarea::new(state)
                .appearance(false)
                .w_full()
                .h(px(height_px - 18.0)),
        )
}

/// Brand accent hex color for each supported AI agent harness.
pub fn harness_brand_color(harness_id: &str) -> u32 {
    match harness_id {
        "claude-code" => 0xd97757,     // Warm Anthropic terracotta
        "codex" => 0xe4e4e7,           // OpenAI crisp monochrome
        "opencode" => 0xf1ecec,        // OpenCode crisp ivory
        "pi" => 0xf4f4f5,              // Pi crisp monochrome
        "omp" => 0x9b4dff,             // Oh My Pi violet-cyan gradient
        "antigravity-cli" => 0x4285f4, // Google Antigravity blue
        _ => ACCENT_SOFT,
    }
}

/// Asset path for an official full-color harness brand PNG served by `TermivexAssets`.
pub fn harness_logo_path(harness_id: &str) -> Option<&'static str> {
    match harness_id {
        "claude-code" => Some("agents/claude-code.png"),
        "codex" => Some("agents/codex.png"),
        "opencode" => Some("agents/opencode.png"),
        "pi" => Some("agents/pi.png"),
        "omp" => Some("agents/omp.png"),
        "antigravity-cli" => Some("agents/antigravity-cli.png"),
        _ => None,
    }
}

/// Official full-color brand icon for an AI harness (falls back to Lucide Bot for custom CLI agents).
pub fn harness_logo(harness_id: &str, size_px: f32) -> AnyElement {
    if let Some(asset_path) = harness_logo_path(harness_id) {
        img(asset_path)
            .w(px(size_px))
            .h(px(size_px))
            .flex_shrink_0()
            .into_any_element()
    } else {
        icon(IconName::Bot, size_px, harness_brand_color(harness_id)).into_any_element()
    }
}

/// Crisp dark rounded icon container showcasing the official harness brand icon with clean contrast.
pub fn harness_logo_badge(harness_id: &str, box_px: f32) -> AnyElement {
    let icon_px = (box_px * 0.60).round();
    div()
        .w(px(box_px))
        .h(px(box_px))
        .flex_shrink_0()
        .rounded_lg()
        .bg(c(CHROME))
        .border_1()
        .border_color(c(LINE))
        .flex()
        .items_center()
        .justify_center()
        .child(harness_logo(harness_id, icon_px))
        .into_any_element()
}

/// Consistent section header badge + title + subtitle.
pub fn page_title(
    icon_name: IconName,
    title: impl Into<gpui_kit::SharedString>,
    subtitle: impl Into<gpui_kit::SharedString>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .min_w_0()
        .child(
            div()
                .w(px(36.))
                .h(px(36.))
                .flex_shrink_0()
                .rounded_lg()
                .bg(c(SURFACE))
                .border_1()
                .border_color(c(LINE))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(icon_name, 16.0, ACCENT_SOFT)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(FG))
                        .truncate()
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(c(MUTED))
                        .truncate()
                        .child(subtitle.into()),
                ),
        )
}

/// Clean centered empty-state container with monochrome Lucide icon tile.
pub fn empty_state(
    icon_name: IconName,
    title: impl Into<gpui_kit::SharedString>,
    description: impl Into<gpui_kit::SharedString>,
) -> gpui_kit::Div {
    div()
        .w_full()
        .max_w(px(420.))
        .mx_auto()
        .mt_12()
        .px_6()
        .py_8()
        .rounded_xl()
        .bg(c(SURFACE))
        .border_1()
        .border_color(c(LINE))
        .flex()
        .flex_col()
        .items_center()
        .gap_3()
        .child(
            div()
                .w(px(44.))
                .h(px(44.))
                .rounded_lg()
                .bg(c(CHROME))
                .border_1()
                .border_color(c(LINE))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(icon_name, 20.0, ACCENT_SOFT)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(FG))
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(c(MUTED))
                        .text_center()
                        .child(description.into()),
                ),
        )
}

/// Apply Termivex's warm dark palette & modern typography via `Theme::update`
/// so `theme.tokens` & all GPUI Component widgets immediately inherit them.
pub fn apply_termivex_theme(window: Option<&mut Window>, cx: &mut App) {
    init_fonts(cx);
    let sans = ui_font();
    let mono = mono_font();

    Theme::change(ThemeMode::Dark, window, cx);
    Theme::update(cx, |theme| {
        theme.font_family = sans;
        theme.mono_font_family = mono;
        theme.font_size = px(14.0);
        theme.mono_font_size = px(13.5);
        theme.radius = px(6.0);
        theme.radius_lg = px(10.0);
        theme.window_radius = px(10.0);
        theme.shadow = false;

        theme.background = hsla(CANVAS);
        theme.foreground = hsla(FG);
        theme.muted = hsla(SURFACE);
        theme.muted_foreground = hsla(MUTED);
        theme.border = hsla(LINE);
        theme.window_border = hsla(LINE_STRONG);
        theme.input = hsla(LINE);
        theme.ring = hsla(ACCENT);

        theme.primary = hsla(ACCENT);
        theme.primary_hover = hsla(ACCENT_STRONG);
        theme.primary_active = hsla(ACCENT_ACTIVE);
        theme.primary_foreground = hsla(0xffffff);

        theme.button_primary = hsla(ACCENT);
        theme.button_primary_hover = hsla(ACCENT_STRONG);
        theme.button_primary_active = hsla(ACCENT_ACTIVE);
        theme.button_primary_foreground = hsla(0xffffff);

        theme.secondary = hsla(RAISED);
        theme.secondary_hover = hsla(RAISED_2);
        theme.secondary_active = hsla(0x4a4843);
        theme.secondary_foreground = hsla(FG);

        theme.button_secondary = hsla(RAISED);
        theme.button_secondary_hover = hsla(RAISED_2);
        theme.button_secondary_active = hsla(0x4a4843);
        theme.button_secondary_foreground = hsla(FG);

        theme.accent = hsla(RAISED);
        theme.accent_foreground = hsla(FG);

        theme.danger = hsla(DANGER);
        theme.danger_hover = hsla(DANGER_STRONG);
        theme.danger_foreground = hsla(0xffffff);

        theme.sidebar = hsla(CHROME);
        theme.sidebar_foreground = hsla(SOFT);
        theme.sidebar_border = hsla(LINE_SUBTLE);

        theme.title_bar = hsla(CHROME);
        theme.title_bar_border = hsla(LINE_SUBTLE);

        theme.popover = hsla(SURFACE);
        theme.popover_foreground = hsla(FG);

        theme.list_hover = hsla(RAISED);
        theme.list_active = hsla(RAISED_2);

        theme.selection = Hsla::from(Rgba {
            r: 0xd9 as f32 / 255.0,
            g: 0x77 as f32 / 255.0,
            b: 0x57 as f32 / 255.0,
            a: 0.32,
        });
    });
}
