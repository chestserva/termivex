use crate::TermivexApp;
use crate::app_models::{ActiveModal, ProjectFormModal};
use crate::theme::{
    self, ACCENT, CANVAS, CHROME, FG, HdButtonExt as _, LINE, MUTED, SOFT, SURFACE,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::InputState;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::*;
use termivex_core::db::ProjectRecord;

impl TermivexApp {
    pub fn open_project_form(
        &mut self,
        existing: Option<&ProjectRecord>,
        default_cwd: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name_val = existing.map(|p| p.name.clone()).unwrap_or_default();
        let path_val = existing
            .map(|p| p.path.clone())
            .or(default_cwd)
            .unwrap_or_default();
        let default_shell = if cfg!(windows) {
            "powershell".to_string()
        } else {
            "system".to_string()
        };
        self.modal = Some(ActiveModal::ProjectForm(ProjectFormModal {
            editing_id: existing.map(|p| p.id.clone()),
            name: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Project name")
                    .default_value(name_val)
            }),
            path: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Folder path")
                    .default_value(path_val)
            }),
            shell: existing.map(|p| p.shell.clone()).unwrap_or(default_shell),
        }));
        cx.notify();
    }

    pub fn render_projects_view(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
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
                        IconName::FolderOpen,
                        "Projects",
                        "One click opens a native terminal tab directly inside the project directory.",
                    ))
                    .child(
                        Button::new("new-project-btn")
                            .primary()
                            .small()
                            .icon(Icon::new(IconName::Plus))
                            .label("New Project")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_project_form(None, None, window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("projects-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .p_6()
                    .child(if self.projects.is_empty() {
                        theme::empty_state(
                            IconName::FolderOpen,
                            "No saved projects yet",
                            "Bookmark your local workspaces for instant terminal and Files Panel launch.",
                        )
                        .child(
                            div().mt_2().child(
                                Button::new("empty-new-project")
                                    .primary()
                                    .small()
                                    .icon(Icon::new(IconName::Plus))
                                    .label("New Project")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_project_form(None, None, window, cx);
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
                            .children(self.projects.iter().map(|proj| {
                                let p_open = proj.clone();
                                let p_edit = proj.clone();
                                let p_del = proj.id.clone();

                                div()
                                    .id(SharedString::from(format!("proj-card-{}", proj.id)))
                                    .w_full()
                                    .min_w_0()
                                    .px_4()
                                    .py_3p5()
                                    .rounded_xl()
                                    .bg(theme::c(SURFACE))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .cursor_pointer()
                                    .hover(|d| {
                                        d.bg(theme::c(theme::RAISED))
                                            .border_color(theme::c(ACCENT))
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let _ = this.core.db.touch_project_opened(&p_open.id);
                                        this.open_local_shell_tab(
                                            Some(p_open.shell.clone()),
                                            Some(p_open.path.clone()),
                                            Some(p_open.name.clone()),
                                            window,
                                            cx,
                                        );
                                    }))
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
                                            .flex_row()
                                            .items_center()
                                            .gap_3()
                                            .child(
                                                div()
                                                    .w(px(34.))
                                                    .h(px(34.))
                                                    .flex_shrink_0()
                                                    .rounded_lg()
                                                    .bg(theme::c(CHROME))
                                                    .border_1()
                                                    .border_color(theme::c(LINE))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(theme::icon(
                                                        IconName::FolderOpen,
                                                        15.0,
                                                        theme::ACCENT_SOFT,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_0p5()
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_row()
                                                            .items_center()
                                                            .gap_2()
                                                            .child(
                                                                div()
                                                                    .text_sm()
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(theme::c(FG))
                                                                    .truncate()
                                                                    .child(proj.name.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .px_1p5()
                                                                    .py_0p5()
                                                                    .rounded_sm()
                                                                    .bg(theme::c(CHROME))
                                                                    .text_xs()
                                                                    .text_color(theme::c(MUTED))
                                                                    .child(proj.shell.clone()),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_family(theme::mono_font())
                                                            .text_color(theme::c(SOFT))
                                                            .truncate()
                                                            .child(proj.path.clone()),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .flex_shrink_0()
                                            .gap_0p5()
                                            .child(
                                                Button::new(SharedString::from(format!(
                                                    "edit-proj-{}",
                                                    proj.id
                                                )))
                                                .ghost()
                                                .hd_icon()
                                                .icon(Icon::new(IconName::Pencil))
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        cx.stop_propagation();
                                                        this.open_project_form(
                                                            Some(&p_edit),
                                                            None,
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                )),
                                            )
                                            .child(
                                                Button::new(SharedString::from(format!(
                                                    "del-proj-{}",
                                                    proj.id
                                                )))
                                                .ghost()
                                                .hd_icon()
                                                .icon(Icon::new(IconName::Trash))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    if let Err(e) =
                                                        this.core.db.delete_project(&p_del)
                                                    {
                                                        this.banner_error = Some(e.to_string());
                                                    } else {
                                                        this.refresh_vault(cx);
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
