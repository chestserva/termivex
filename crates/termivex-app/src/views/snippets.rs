use crate::TermivexApp;
use crate::app_models::{ActiveModal, SnippetFormModal};
use crate::theme::{self, ACCENT_SOFT, CANVAS, CHROME, FG, LINE, SOFT, SURFACE};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use termivex_core::clipboard_manager::write_clipboard_text;

impl TermivexApp {
    pub fn open_snippet_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = Some(ActiveModal::SnippetForm(SnippetFormModal {
            label: cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Restart Nginx")),
            category: cx.new(|cx| InputState::new(window, cx).default_value("Diagnostics")),
            command: cx
                .new(|cx| TextareaState::new(window, cx).placeholder("Shell command to run...")),
        }));
        cx.notify();
    }

    pub fn run_snippet_in_active_terminal(&mut self, command: String, cx: &mut Context<Self>) {
        let target_tab = self
            .active_tab_id
            .as_ref()
            .and_then(|id| self.tabs.iter().find(|t| &t.id == id))
            .or_else(|| self.tabs.last());

        let Some(tab) = target_tab else {
            self.banner_error = Some("Open a terminal tab first to execute a snippet.".into());
            cx.notify();
            return;
        };

        let mut payload = command;
        payload.push('\n');
        if let Some(pane) = tab.focused_pane() {
            pane.terminal.read(cx).send_bytes(payload.into_bytes());
        }
        self.active_tab_id = Some(tab.id.clone());
        cx.notify();
    }

    pub fn render_snippets_view(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let has_terminal = !self.tabs.is_empty();

        div()
            .flex_1()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::c(CANVAS))
            .overflow_hidden()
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
                        IconName::Code,
                        "Command Snippets",
                        "Save reusable shell commands and execute them in one click.",
                    ))
                    .child(
                        Button::new("new-snippet-btn")
                            .primary()
                            .small()
                            .icon(Icon::new(IconName::Plus))
                            .label("New Snippet")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_snippet_form(window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("snippets-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .p_6()
                    .child(if self.snippets.is_empty() {
                        theme::empty_state(
                            IconName::Code,
                            "No snippets saved yet",
                            "Store frequently used shell commands and run them directly in any active terminal.",
                        )
                        .child(
                            div().mt_2().child(
                                Button::new("empty-new-snippet")
                                    .primary()
                                    .small()
                                    .icon(Icon::new(IconName::Plus))
                                    .label("New Snippet")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_snippet_form(window, cx);
                                    })),
                            ),
                        )
                        .into_any_element()
                    } else {
                        div()
                            .grid()
                            .grid_cols(2)
                            .gap_3()
                            .w_full()
                            .children(self.snippets.iter().map(|sn| {
                                let cmd_run = sn.command.clone();
                                let cmd_copy = sn.command.clone();
                                let del_id = sn.id.clone();

                                div()
                                    .w_full()
                                    .min_w_0()
                                    .p_4()
                                    .rounded_xl()
                                    .bg(theme::c(SURFACE))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .flex()
                                    .flex_col()
                                    .gap_2p5()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_2()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(theme::c(FG))
                                                            .truncate()
                                                            .child(sn.label.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded_sm()
                                                            .bg(theme::c(CHROME))
                                                            .text_xs()
                                                            .text_color(theme::c(ACCENT_SOFT))
                                                            .flex_shrink_0()
                                                            .child(sn.category.clone()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .flex_shrink_0()
                                                    .gap_0p5()
                                                    .when(has_terminal, |d| {
                                                        d.child(
                                                            Button::new(SharedString::from(
                                                                format!("run-sn-{}", sn.id),
                                                            ))
                                                            .ghost()
                                                            .xsmall()
                                                            .icon(Icon::new(IconName::Play))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.run_snippet_in_active_terminal(
                                                                        cmd_run.clone(),
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .child(
                                                        Button::new(SharedString::from(format!(
                                                            "cp-sn-{}",
                                                            sn.id
                                                        )))
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(Icon::new(IconName::Copy))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let text = cmd_copy.clone();
                                                                std::thread::spawn(move || {
                                                                    let _ =
                                                                        write_clipboard_text(text);
                                                                });
                                                                this.banner_info =
                                                                    Some("Snippet copied.".into());
                                                                cx.notify();
                                                            },
                                                        )),
                                                    )
                                                    .child(
                                                        Button::new(SharedString::from(format!(
                                                            "del-sn-{}",
                                                            sn.id
                                                        )))
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(Icon::new(IconName::Trash))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let _ = this
                                                                    .core
                                                                    .db
                                                                    .delete_snippet(&del_id);
                                                                this.refresh_vault(cx);
                                                            },
                                                        )),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .px_2p5()
                                            .py_2()
                                            .rounded_md()
                                            .bg(theme::c(CHROME))
                                            .text_xs()
                                            .font_family(theme::mono_font())
                                            .text_color(theme::c(SOFT))
                                            .truncate()
                                            .child(sn.command.clone()),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
    }
}
