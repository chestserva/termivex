//! Integrated Files Panel beside any Local, WSL, or Vault SSH terminal tab.
//! Uses `gpui-component`'s native `Editor` with tree-sitter syntax highlighting.

use crate::theme::{
    self, ACCENT, ACCENT_SOFT, CANVAS, CHROME, DANGER_SOFT, FG, HdButtonExt as _, LINE, MUTED, OK,
    RAISED, SURFACE,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState, Input, InputState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use termivex_core::CoreState;
use termivex_core::files::{FileEntry, FilesContext, FilesTarget, language_for_path};

struct OpenEditorDoc {
    path: String,
    name: String,
    line_ending: String,
    saved_text: String,
    mtime_ms: Option<i64>,
    editor: Entity<EditorState>,
    conflict: bool,
}

impl OpenEditorDoc {
    fn is_dirty(&self, cx: &App) -> bool {
        self.editor.read(cx).value().as_ref() != self.saved_text
    }
}

pub struct FilesPanelView {
    core: Arc<CoreState>,
    rt: tokio::runtime::Handle,
    target: FilesTarget,
    context: Option<FilesContext>,
    root_path: Option<String>,
    expanded_dirs: BTreeSet<String>,
    dir_entries: HashMap<String, Vec<FileEntry>>,
    open_docs: Vec<OpenEditorDoc>,
    active_doc_path: Option<String>,
    loading: bool,
    status_msg: Option<String>,
    error_msg: Option<String>,
    creating_kind: Option<&'static str>, // Some("file") | Some("dir")
    create_name_input: Entity<InputState>,
}

impl FilesPanelView {
    pub fn new(
        core: Arc<CoreState>,
        rt: tokio::runtime::Handle,
        session_id: String,
        host_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let create_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("New file or folder name..."));
        Self {
            core,
            rt,
            target: FilesTarget {
                session_id,
                host_id,
            },
            context: None,
            root_path: None,
            expanded_dirs: BTreeSet::new(),
            dir_entries: HashMap::new(),
            open_docs: Vec::new(),
            active_doc_path: None,
            loading: false,
            status_msg: None,
            error_msg: None,
            creating_kind: None,
            create_name_input,
        }
    }

    pub fn set_session(&mut self, session_id: String, host_id: Option<String>) {
        self.target = FilesTarget {
            session_id,
            host_id,
        };
    }

    pub fn set_live_cwd(&mut self, cwd: String, cx: &mut Context<Self>) {
        if self.root_path.as_deref() != Some(cwd.as_str()) {
            self.root_path = Some(cwd.clone());
            self.expanded_dirs.insert(cwd.clone());
            self.load_dir(cwd, cx);
        }
    }

    pub fn dirty_file_paths(&self, cx: &App) -> Vec<String> {
        self.open_docs
            .iter()
            .filter(|d| d.is_dirty(cx))
            .map(|d| d.path.clone())
            .collect()
    }

    pub fn refresh_context(&mut self, cx: &mut Context<Self>) {
        let core = self.core.clone();
        let target = self.target.clone();
        let rt = self.rt.clone();
        self.loading = true;
        self.error_msg = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { core.files.context(&core, &target).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match res {
                    Ok(Ok(ctx)) => {
                        let initial = ctx.cwd.clone().or_else(|| ctx.home.clone());
                        this.context = Some(ctx);
                        if let Some(dir) = initial {
                            if this.root_path.is_none() {
                                this.root_path = Some(dir.clone());
                                this.expanded_dirs.insert(dir.clone());
                            }
                            if let Some(root) = this.root_path.clone() {
                                this.load_dir(root, cx);
                            }
                        }
                    }
                    Ok(Err(e)) => this.error_msg = Some(e.to_string()),
                    Err(e) => this.error_msg = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn load_dir(&mut self, dir_path: String, cx: &mut Context<Self>) {
        let core = self.core.clone();
        let target = self.target.clone();
        let rt = self.rt.clone();
        let path_clone = dir_path.clone();

        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    let (fs, map) = core.files.backend(&core, &target).await?;
                    let entries = fs.list_dir(&map.to_disk(&path_clone)).await?;
                    Ok::<Vec<FileEntry>, termivex_core::error::AppError>(
                        entries.into_iter().map(|e| map.entry_to_ui(e)).collect(),
                    )
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(entries)) => {
                        this.dir_entries.insert(dir_path, entries);
                        this.error_msg = None;
                    }
                    Ok(Err(e)) => this.error_msg = Some(e.to_string()),
                    Err(e) => this.error_msg = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_file(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_docs.iter().any(|d| d.path == path) {
            self.active_doc_path = Some(path);
            cx.notify();
            return;
        }
        let core = self.core.clone();
        let target = self.target.clone();
        let rt = self.rt.clone();
        let path_clone = path.clone();

        cx.spawn_in(window, async move |this, cx| {
            let res = rt
                .spawn(async move {
                    let (fs, map) = core.files.backend(&core, &target).await?;
                    fs.read_text(&map.to_disk(&path_clone)).await
                })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                match res {
                    Ok(Ok(content)) => {
                        let lang = language_for_path(&path);
                        let text = content.text.clone();
                        let editor = cx.new(|cx| {
                            let mut state = EditorState::new(window, cx).default_value(text);
                            if let Some(l) = lang {
                                state = state.language(l);
                            }
                            state
                        });
                        let name = path.rsplit(['/', '\\']).next().unwrap_or(&path).to_string();
                        this.open_docs.push(OpenEditorDoc {
                            path: path.clone(),
                            name,
                            line_ending: content.line_ending,
                            saved_text: content.text,
                            mtime_ms: content.mtime_ms,
                            editor,
                            conflict: false,
                        });
                        this.active_doc_path = Some(path);
                        this.error_msg = None;
                    }
                    Ok(Err(e)) => this.error_msg = Some(e.to_string()),
                    Err(e) => this.error_msg = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_active(&mut self, force_overwrite: bool, cx: &mut Context<Self>) {
        let Some(active_path) = self.active_doc_path.clone() else {
            return;
        };
        let Some(doc) = self.open_docs.iter().find(|d| d.path == active_path) else {
            return;
        };
        let text = doc.editor.read(cx).value().to_string();
        let line_ending = doc.line_ending.clone();
        let expected_mtime = if force_overwrite { None } else { doc.mtime_ms };
        let core = self.core.clone();
        let target = self.target.clone();
        let rt = self.rt.clone();
        let path_for_task = active_path.clone();
        let text_for_task = text.clone();

        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    let (fs, map) = core.files.backend(&core, &target).await?;
                    fs.write_text(
                        &map.to_disk(&path_for_task),
                        &text_for_task,
                        &line_ending,
                        expected_mtime,
                    )
                    .await
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(stat)) => {
                        if let Some(doc) = this.open_docs.iter_mut().find(|d| d.path == active_path)
                        {
                            doc.saved_text = text;
                            doc.mtime_ms = stat.mtime_ms;
                            doc.conflict = false;
                        }
                        this.status_msg = Some("Saved".into());
                        this.error_msg = None;
                    }
                    Ok(Err(e)) => {
                        let msg = e.to_string();
                        if msg.starts_with("CONFLICT")
                            && let Some(doc) =
                                this.open_docs.iter_mut().find(|d| d.path == active_path)
                        {
                            doc.conflict = true;
                        }
                        this.error_msg = Some(msg);
                    }
                    Err(e) => this.error_msg = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_all_blocking(&mut self, cx: &mut Context<Self>) -> bool {
        let dirty: Vec<(String, String, String)> = self
            .open_docs
            .iter()
            .filter(|d| d.is_dirty(cx))
            .map(|d| {
                (
                    d.path.clone(),
                    d.editor.read(cx).value().to_string(),
                    d.line_ending.clone(),
                )
            })
            .collect();
        for (path, text, line_ending) in dirty {
            let core = self.core.clone();
            let target = self.target.clone();
            let p = path.clone();
            let t = text.clone();
            let res = self.rt.block_on(async move {
                let (fs, map) = core.files.backend(&core, &target).await?;
                fs.write_text(&map.to_disk(&p), &t, &line_ending, None)
                    .await
            });
            match res {
                Ok(stat) => {
                    if let Some(doc) = self.open_docs.iter_mut().find(|d| d.path == path) {
                        doc.saved_text = text;
                        doc.mtime_ms = stat.mtime_ms;
                        doc.conflict = false;
                    }
                }
                Err(e) => {
                    self.error_msg = Some(e.to_string());
                    cx.notify();
                    return false;
                }
            }
        }
        cx.notify();
        true
    }

    fn create_entry(&mut self, cx: &mut Context<Self>) {
        let Some(kind) = self.creating_kind else {
            return;
        };
        let name = self.create_name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.creating_kind = None;
            cx.notify();
            return;
        }
        let Some(root) = self.root_path.clone() else {
            return;
        };
        let sep = if self
            .context
            .as_ref()
            .is_some_and(|c| c.path_style == "windows")
        {
            '\\'
        } else {
            '/'
        };
        let full = format!("{}{}{}", root.trim_end_matches(['/', '\\']), sep, name);
        let core = self.core.clone();
        let target = self.target.clone();
        let rt = self.rt.clone();
        self.creating_kind = None;

        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    let (fs, map) = core.files.backend(&core, &target).await?;
                    if kind == "dir" {
                        fs.create_dir(&map.to_disk(&full)).await
                    } else {
                        fs.create_file(&map.to_disk(&full)).await
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(())) => this.load_dir(root, cx),
                    Ok(Err(e)) => this.error_msg = Some(e.to_string()),
                    Err(e) => this.error_msg = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn collect_tree_rows(&self, dir: &str, depth: usize, out: &mut Vec<(usize, FileEntry)>) {
        if let Some(entries) = self.dir_entries.get(dir) {
            for entry in entries {
                out.push((depth, entry.clone()));
                if entry.is_dir && self.expanded_dirs.contains(&entry.path) {
                    self.collect_tree_rows(&entry.path, depth + 1, out);
                }
            }
        }
    }
}

impl Render for FilesPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let unavailable_reason = self.context.as_ref().and_then(|c| c.reason.clone());

        let mut flat_tree = Vec::new();
        if let Some(ref root) = self.root_path {
            self.collect_tree_rows(root, 0, &mut flat_tree);
        }

        let active_doc_index = self
            .active_doc_path
            .as_ref()
            .and_then(|p| self.open_docs.iter().position(|d| &d.path == p));

        let radii = gpui_kit::component::window_corner_radii(window, cx);

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::c(CHROME))
            .rounded_br(radii.bottom_right)
            .border_l_1()
            .border_color(theme::c(LINE))
            // Header
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme::c(LINE))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(FG))
                                    .child("Files"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .truncate()
                                    .child(
                                        self.root_path
                                            .clone()
                                            .unwrap_or_else(|| "Not connected".into()),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_1()
                            .child(
                                Button::new("files-new-file")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::FilePlus))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.creating_kind = Some("file");
                                        this.create_name_input
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        this.create_name_input
                                            .update(cx, |s, cx| s.focus(window, cx));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("files-new-dir")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::FolderPlus))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.creating_kind = Some("dir");
                                        this.create_name_input
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        this.create_name_input
                                            .update(cx, |s, cx| s.focus(window, cx));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("files-refresh")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::RefreshCw))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_context(cx);
                                    })),
                            ),
                    ),
            )
            // Inline new file/dir input
            .when_some(self.creating_kind, |d, kind| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .px_2()
                        .py_1p5()
                        .bg(theme::c(SURFACE))
                        .border_b_1()
                        .border_color(theme::c(LINE))
                        .child(
                            div().flex_1().child(
                                Input::new(&self.create_name_input)
                                    .small()
                                    .focus_bordered(false),
                            ),
                        )
                        .child(
                            Button::new("files-create-ok")
                                .primary()
                                .hd_compact()
                                .label(if kind == "dir" {
                                    "Create Dir"
                                } else {
                                    "Create"
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.create_entry(cx))),
                        ),
                )
            })
            // Error banner
            .when_some(self.error_msg.clone(), |d, err| {
                d.child(
                    div()
                        .px_3()
                        .py_1p5()
                        .bg(theme::c(SURFACE))
                        .border_b_1()
                        .border_color(theme::c(LINE))
                        .text_xs()
                        .text_color(theme::c(DANGER_SOFT))
                        .child(err),
                )
            })
            // Main body: unsupported notice OR split FileTree + Code Editor
            .child(if let Some(reason) = unavailable_reason {
                div()
                    .flex_1()
                    .p_4()
                    .text_xs()
                    .text_color(theme::c(MUTED))
                    .child(reason)
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    // File Tree section (top 40%)
                    .child(
                        div()
                            .id("files-tree-scroll")
                            .h(px(210.))
                            .overflow_y_scroll()
                            .border_b_1()
                            .border_color(theme::c(LINE))
                            .p_1p5()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .children(flat_tree.into_iter().map(|(depth, entry)| {
                                let is_expanded = self.expanded_dirs.contains(&entry.path);
                                let is_active =
                                    self.active_doc_path.as_deref() == Some(&entry.path);
                                let entry_path = entry.path.clone();
                                let is_dir = entry.is_dir;
                                div()
                                    .id(SharedString::from(format!("fnode-{}", entry.path)))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .pl(px(8.0 + (depth as f32) * 14.0))
                                    .pr_2()
                                    .py_1()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(if is_active {
                                        theme::c(FG)
                                    } else {
                                        theme::c(theme::SOFT)
                                    })
                                    .when(is_active, |d| d.bg(theme::c(RAISED)))
                                    .hover(|d| d.bg(theme::c(RAISED)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if is_dir {
                                            if this.expanded_dirs.contains(&entry_path) {
                                                this.expanded_dirs.remove(&entry_path);
                                            } else {
                                                this.expanded_dirs.insert(entry_path.clone());
                                                this.load_dir(entry_path.clone(), cx);
                                            }
                                            cx.notify();
                                        } else {
                                            this.open_file(entry_path.clone(), window, cx);
                                        }
                                    }))
                                    .when(is_dir, |d| {
                                        d.child(theme::icon(
                                            if is_expanded {
                                                IconName::ChevronDown
                                            } else {
                                                IconName::ChevronRight
                                            },
                                            11.0,
                                            MUTED,
                                        ))
                                        .child(
                                            theme::icon(
                                                if is_expanded {
                                                    IconName::FolderOpen
                                                } else {
                                                    IconName::Folder
                                                },
                                                13.0,
                                                ACCENT_SOFT,
                                            ),
                                        )
                                    })
                                    .when(!is_dir, |d| {
                                        d.child(div().w(px(11.))).child(theme::icon(
                                            if language_for_path(&entry.path).is_some() {
                                                IconName::FileCode
                                            } else {
                                                IconName::File
                                            },
                                            13.0,
                                            MUTED,
                                        ))
                                    })
                                    .child(entry.name)
                            })),
                    )
                    // Open Editor Tabs bar
                    .when(!self.open_docs.is_empty(), |d| {
                        let tabs_el = self.open_docs.iter().map(|doc| {
                            let is_active = self.active_doc_path.as_deref() == Some(&doc.path);
                            let dirty = doc.is_dirty(cx);
                            let p_select = doc.path.clone();
                            let p_close = doc.path.clone();
                            div()
                                .id(SharedString::from(format!("ftab-{}", doc.path)))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1p5()
                                .px_2p5()
                                .py_1()
                                .text_xs()
                                .cursor_pointer()
                                .border_r_1()
                                .border_color(theme::c(LINE))
                                .bg(if is_active {
                                    theme::c(CANVAS)
                                } else {
                                    theme::c(CHROME)
                                })
                                .text_color(if is_active {
                                    theme::c(FG)
                                } else {
                                    theme::c(MUTED)
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.active_doc_path = Some(p_select.clone());
                                    cx.notify();
                                }))
                                .when(dirty, |d| {
                                    d.child(
                                        div()
                                            .w(px(6.))
                                            .h(px(6.))
                                            .rounded_full()
                                            .bg(theme::c(ACCENT)),
                                    )
                                })
                                .child(doc.name.clone())
                                .child(
                                    div()
                                        .id(SharedString::from(format!("ftab-x-{}", doc.path)))
                                        .flex()
                                        .items_center()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_docs.retain(|x| x.path != p_close);
                                            if this.active_doc_path.as_deref()
                                                == Some(p_close.as_str())
                                            {
                                                this.active_doc_path =
                                                    this.open_docs.last().map(|x| x.path.clone());
                                            }
                                            cx.stop_propagation();
                                            cx.notify();
                                        }))
                                        .child(theme::icon(IconName::X, 11.0, MUTED)),
                                )
                        });

                        d.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .bg(theme::c(CHROME))
                                .border_b_1()
                                .border_color(theme::c(LINE))
                                .child(div().flex().flex_row().overflow_hidden().children(tabs_el))
                                .child(
                                    div().flex().flex_row().gap_1().px_2().child(
                                        Button::new("files-save-btn")
                                            .primary()
                                            .hd_compact()
                                            .icon(Icon::new(IconName::Save))
                                            .label("Save")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_active(false, cx);
                                            })),
                                    ),
                                ),
                        )
                    })
                    // Active Code Editor
                    .child(if let Some(idx) = active_doc_index {
                        let doc = &self.open_docs[idx];
                        let is_conflict = doc.conflict;
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .bg(theme::c(CANVAS))
                            .when(is_conflict, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .px_3()
                                        .py_1()
                                        .bg(theme::c(SURFACE))
                                        .text_xs()
                                        .text_color(theme::c(ACCENT))
                                        .child("File changed on disk.")
                                        .child(
                                            Button::new("files-force-save")
                                                .danger()
                                                .hd_compact()
                                                .label("Overwrite Anyway")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.save_active(true, cx);
                                                })),
                                        ),
                                )
                            })
                            .child(
                                div().flex_1().size_full().child(
                                    Editor::new(&doc.editor).bordered(false).h(relative(1.)),
                                ),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(theme::c(MUTED))
                            .child(if self.loading {
                                "Loading workspace files...".to_string()
                            } else if let Some(ref s) = self.status_msg {
                                s.clone()
                            } else {
                                "Select a file above to edit with syntax highlighting".to_string()
                            })
                            .into_any_element()
                    })
                    .into_any_element()
            })
            .when_some(self.status_msg.clone(), |d, msg| {
                d.child(
                    div()
                        .px_3()
                        .py_1()
                        .border_t_1()
                        .border_color(theme::c(LINE))
                        .text_xs()
                        .text_color(theme::c(OK))
                        .child(msg),
                )
            })
    }
}
