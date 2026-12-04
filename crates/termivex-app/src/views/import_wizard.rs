//! 3-step SSH Client Import Wizard modal (`OpenSSH Config`, `PuTTY`, `MobaXterm`, `WindTerm`).

use crate::TermivexApp;
use crate::app_models::{ActiveModal, ImportHostsModal, ImportWizardStep};
use crate::theme::{
    self, ACCENT, ACCENT_SOFT, CANVAS, CHROME, DANGER, DANGER_SOFT, FG, HdButtonExt as _,
    INFO_SOFT, LINE, MUTED, OK, OK_SOFT, RAISED, SOFT, SURFACE, WARN, WARN_SOFT,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::PathBuf;
use termivex_core::importer::{
    DuplicateStatus, ImportOptions, ImportOutcomeKind, ImportSource, KeyImportMode, execute_import,
    preview_import,
};

impl TermivexApp {
    pub fn open_import_hosts_wizard(&mut self, cx: &mut Context<Self>) {
        let default_source = ImportSource::SshConfig;
        let default_path = default_source
            .default_path()
            .map(|p| p.to_string_lossy().to_string());
        self.modal = Some(ActiveModal::ImportHosts(ImportHostsModal {
            step: ImportWizardStep::PickSource,
            source: default_source,
            source_path: default_path,
            preview: None,
            key_mode: KeyImportMode::ImportIntoKeychain,
            create_groups: true,
            report: None,
            error_msg: None,
            busy: false,
        }));
        cx.notify();
    }

    fn pick_import_source_path(&mut self, directories: bool, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: !directories,
            directories,
            multiple: false,
            prompt: Some(if directories {
                "Select PuTTY sessions folder".into()
            } else {
                "Select SSH client config or export file".into()
            }),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(chosen) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(ActiveModal::ImportHosts(m)) = this.modal.as_mut() {
                    m.source_path = Some(chosen.to_string_lossy().to_string());
                    m.error_msg = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn scan_import_source(&mut self, cx: &mut Context<Self>) {
        let (source, path_str) = match self.modal.as_mut() {
            Some(ActiveModal::ImportHosts(m)) => {
                let Some(p) = m.source_path.clone().filter(|s| !s.trim().is_empty()) else {
                    m.error_msg = Some("Please select a config file or folder first.".into());
                    cx.notify();
                    return;
                };
                m.error_msg = None;
                m.busy = true;
                (m.source, p)
            }
            _ => return,
        };
        cx.notify();

        let db = self.core.db.clone();
        let rt = self.rt.clone();
        let path = PathBuf::from(path_str);

        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn_blocking(move || preview_import(&db, source, &path))
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(ActiveModal::ImportHosts(m)) = this.modal.as_mut() {
                    m.busy = false;
                    match res {
                        Ok(Ok(prev)) => {
                            m.preview = Some(prev);
                            m.report = None;
                            m.step = ImportWizardStep::Preview;
                            m.error_msg = None;
                        }
                        Ok(Err(e)) => {
                            m.error_msg = Some(e.to_string());
                        }
                        Err(e) => {
                            m.error_msg = Some(e.to_string());
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn run_import_execution(&mut self, dry_run: bool, cx: &mut Context<Self>) {
        let (preview, options) = match self.modal.as_mut() {
            Some(ActiveModal::ImportHosts(m)) => {
                let Some(prev) = m.preview.clone() else {
                    return;
                };
                let selected_indices: Vec<usize> = prev
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.selected)
                    .map(|(i, _)| i)
                    .collect();
                m.error_msg = None;
                m.busy = true;
                (
                    prev,
                    ImportOptions {
                        dry_run,
                        key_mode: m.key_mode,
                        create_groups: m.create_groups,
                        selected_indices,
                    },
                )
            }
            _ => return,
        };
        cx.notify();

        let db = self.core.db.clone();
        let rt = self.rt.clone();

        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn_blocking(move || execute_import(&db, &preview, &options))
                .await;
            let _ = this.update(cx, |this, cx| {
                let mut did_write = false;
                if let Some(ActiveModal::ImportHosts(m)) = this.modal.as_mut() {
                    m.busy = false;
                    match res {
                        Ok(Ok(rep)) => {
                            did_write = !rep.dry_run && rep.imported > 0;
                            m.report = Some(rep);
                            m.step = ImportWizardStep::Report;
                            m.error_msg = None;
                        }
                        Ok(Err(e)) => {
                            m.error_msg = Some(e.to_string());
                        }
                        Err(e) => {
                            m.error_msg = Some(e.to_string());
                        }
                    }
                }
                if did_write {
                    this.refresh_vault(cx);
                } else {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn render_import_hosts_modal(
        &self,
        m: &ImportHostsModal,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let step_subtitle = match m.step {
            ImportWizardStep::PickSource => "Step 1 of 3 — Choose an SSH client source",
            ImportWizardStep::Preview => "Step 2 of 3 — Review hosts, duplicates & key handling",
            ImportWizardStep::Report => "Step 3 of 3 — Import summary report",
        };

        let body: AnyElement = match m.step {
            ImportWizardStep::PickSource => self.render_import_step_pick(m, cx).into_any_element(),
            ImportWizardStep::Preview => self.render_import_step_preview(m, cx).into_any_element(),
            ImportWizardStep::Report => self.render_import_step_report(m, cx).into_any_element(),
        };

        div()
            .w(px(640.))
            .max_h(px(640.))
            .p_5()
            .rounded_xl()
            .bg(theme::c(SURFACE))
            .border_1()
            .border_color(theme::c(LINE))
            .flex()
            .flex_col()
            .gap_3p5()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(FG))
                                    .child("Import SSH Hosts"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child(step_subtitle),
                            ),
                    )
                    .child(
                        Button::new("imp-wiz-x")
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(IconName::X))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_modal(cx);
                            })),
                    ),
            )
            .when_some(m.error_msg.clone(), |d, err| {
                d.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(theme::hsla(DANGER).opacity(0.16))
                        .border_1()
                        .border_color(theme::c(DANGER))
                        .text_xs()
                        .text_color(theme::c(DANGER_SOFT))
                        .child(err),
                )
            })
            .child(body)
    }

    fn render_import_step_pick(
        &self,
        m: &ImportHostsModal,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sources = [
            ImportSource::SshConfig,
            ImportSource::Putty,
            ImportSource::MobaXterm,
            ImportSource::WindTerm,
        ];
        let is_putty = m.source == ImportSource::Putty;
        let selected_path_display = m
            .source_path
            .clone()
            .unwrap_or_else(|| "No file selected".into());
        let has_path = m.source_path.as_deref().is_some_and(|s| !s.is_empty());

        div()
            .flex()
            .flex_col()
            .gap_3p5()
            // 2-column grid of source cards
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_2p5()
                    .children(sources.into_iter().enumerate().map(|(i, src)| {
                        let active = m.source == src;
                        div()
                            .id(("imp-src", i))
                            .p_3()
                            .rounded_lg()
                            .cursor_pointer()
                            .bg(if active {
                                theme::hsla(ACCENT).opacity(0.14)
                            } else {
                                theme::hsla(CHROME)
                            })
                            .border_1()
                            .border_color(if active {
                                theme::c(ACCENT)
                            } else {
                                theme::c(LINE)
                            })
                            .hover(|s| {
                                s.bg(if active {
                                    theme::hsla(ACCENT).opacity(0.18)
                                } else {
                                    theme::hsla(RAISED)
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(ActiveModal::ImportHosts(modal)) = this.modal.as_mut() {
                                    modal.source = src;
                                    modal.source_path = src
                                        .default_path()
                                        .map(|p| p.to_string_lossy().to_string());
                                    modal.error_msg = None;
                                    cx.notify();
                                }
                            }))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::c(FG))
                                    .child(src.display_name()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child(src.file_hint()),
                            )
                    })),
            )
            // File/folder picker row
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::c(SOFT))
                            .child("Source File or Folder"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px_3()
                                    .py_2()
                                    .rounded_md()
                                    .bg(theme::c(CANVAS))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .font_family(theme::mono_font())
                                    .text_xs()
                                    .text_color(if has_path {
                                        theme::c(FG)
                                    } else {
                                        theme::c(MUTED)
                                    })
                                    .truncate()
                                    .child(selected_path_display),
                            )
                            .child(
                                Button::new("imp-pick-file")
                                    .secondary()
                                    .small()
                                    .icon(Icon::new(IconName::FolderOpen))
                                    .label("Choose File")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pick_import_source_path(false, cx);
                                    })),
                            )
                            .when(is_putty, |d| {
                                d.child(
                                    Button::new("imp-pick-dir")
                                        .secondary()
                                        .small()
                                        .label("Folder")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.pick_import_source_path(true, cx);
                                        })),
                                )
                            }),
                    ),
            )
            // Termius guidance note
            .child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(theme::c(CHROME))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .text_xs()
                    .text_color(theme::c(MUTED))
                    .child("Migrating from Termius? Termius has no built-in local export; run `termius export-ssh-config` via termius-cli and select OpenSSH Config above."),
            )
            // Footer
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("imp-cancel")
                            .ghost()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_modal(cx);
                            })),
                    )
                    .child(
                        Button::new("imp-scan")
                            .primary()
                            .small()
                            .label(if m.busy { "Scanning..." } else { "Scan & Preview" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.scan_import_source(cx);
                            })),
                    ),
            )
    }

    fn render_import_step_preview(
        &self,
        m: &ImportHostsModal,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(prev) = m.preview.as_ref() else {
            return div().child("No preview loaded.");
        };

        let total = prev.entries.len();
        let selected_count = prev.entries.iter().filter(|e| e.selected).count();
        let dup_count = prev
            .entries
            .iter()
            .filter(|e| e.duplicate_status != DuplicateStatus::Unique)
            .count();
        let skipped_parse = prev.skipped_on_parse.len();
        let key_mode = m.key_mode;
        let create_groups = m.create_groups;
        let busy = m.busy;

        div()
            .flex()
            .flex_col()
            .gap_3()
            // Summary + quick toggles
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::c(SOFT))
                            .child(format!(
                                "{total} hosts found · {selected_count} selected · {dup_count} duplicates · {skipped_parse} skipped"
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_1p5()
                            .child(
                                Button::new("imp-sel-new")
                                    .hd_outline()
                                    .hd_compact()
                                    .label("Select New")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(ActiveModal::ImportHosts(modal)) =
                                            this.modal.as_mut()
                                            && let Some(p) = modal.preview.as_mut()
                                        {
                                            for e in &mut p.entries {
                                                e.selected =
                                                    e.duplicate_status == DuplicateStatus::Unique;
                                            }
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("imp-desel-all")
                                    .hd_outline()
                                    .hd_compact()
                                    .label("Clear")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(ActiveModal::ImportHosts(modal)) =
                                            this.modal.as_mut()
                                            && let Some(p) = modal.preview.as_mut()
                                        {
                                            for e in &mut p.entries {
                                                e.selected = false;
                                            }
                                            cx.notify();
                                        }
                                    })),
                            ),
                    ),
            )
            // Scrollable preview list
            .child(
                div()
                    .id("imp-preview-scroll")
                    .max_h(px(250.))
                    .min_h_0()
                    .overflow_y_scroll()
                    .rounded_lg()
                    .bg(theme::c(CANVAS))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .when(prev.entries.is_empty(), |d| {
                        d.child(
                            div()
                                .p_4()
                                .text_xs()
                                .text_color(theme::c(MUTED))
                                .child("No importable SSH hosts found in this file."),
                        )
                    })
                    .children(prev.entries.iter().enumerate().map(|(idx, entry)| {
                        let c = &entry.candidate;
                        let is_dup = entry.duplicate_status != DuplicateStatus::Unique;
                        let dup_badge = match &entry.duplicate_status {
                            DuplicateStatus::Unique => ("New", OK, OK_SOFT),
                            DuplicateStatus::ExistingInVault { .. } => {
                                ("Exists in Vault", WARN, WARN_SOFT)
                            }
                            DuplicateStatus::DuplicateInBatch => ("Dup in File", WARN, WARN_SOFT),
                        };
                        let target = format!("{}@{}:{}", c.username, c.address, c.port);
                        let has_key = c.identity_file_path.is_some();
                        let has_jump = c.proxy_jump.is_some();
                        let key_warn = c.key_warning.clone();
                        let group_badge = c.group_name.clone();

                        div()
                            .id(("imp-row", idx))
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(if entry.selected {
                                theme::c(SURFACE)
                            } else {
                                theme::c(CHROME)
                            })
                            .border_1()
                            .border_color(if entry.selected {
                                theme::c(ACCENT)
                            } else {
                                theme::c(LINE)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(ActiveModal::ImportHosts(modal)) = this.modal.as_mut()
                                    && let Some(p) = modal.preview.as_mut()
                                    && let Some(row) = p.entries.get_mut(idx)
                                {
                                    row.selected = !row.selected;
                                    cx.notify();
                                }
                            }))
                            .flex()
                            .flex_col()
                            .gap_1()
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
                                                    .w(px(16.))
                                                    .h(px(16.))
                                                    .rounded_sm()
                                                    .border_1()
                                                    .border_color(if entry.selected {
                                                        theme::c(ACCENT)
                                                    } else {
                                                        theme::c(MUTED)
                                                    })
                                                    .bg(if entry.selected {
                                                        theme::c(ACCENT)
                                                    } else {
                                                        theme::c(CANVAS)
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_xs()
                                                    .text_color(theme::c(FG))
                                                    .child(if entry.selected { "✓" } else { "" }),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if is_dup {
                                                        theme::c(SOFT)
                                                    } else {
                                                        theme::c(FG)
                                                    })
                                                    .truncate()
                                                    .child(c.label.clone()),
                                            )
                                            .child(
                                                div()
                                                    .font_family(theme::mono_font())
                                                    .text_xs()
                                                    .text_color(theme::c(MUTED))
                                                    .truncate()
                                                    .child(target),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_1()
                                            .flex_shrink_0()
                                            .when_some(group_badge, |d, g| {
                                                d.child(pill_badge(g, INFO_SOFT, INFO_SOFT))
                                            })
                                            .when(has_jump, |d| {
                                                d.child(pill_badge("Jump", INFO_SOFT, INFO_SOFT))
                                            })
                                            .when(has_key, |d| {
                                                d.child(pill_badge("Key", ACCENT, ACCENT_SOFT))
                                            })
                                            .child(pill_badge(
                                                dup_badge.0,
                                                dup_badge.1,
                                                dup_badge.2,
                                            )),
                                    ),
                            )
                            .when_some(key_warn, |d, w| {
                                d.child(
                                    div()
                                        .pl_6()
                                        .text_xs()
                                        .text_color(theme::c(WARN))
                                        .child(w),
                                )
                            })
                    })),
            )
            // Options bar: Key handling + Groups toggle
            .child(
                div()
                    .p_3()
                    .rounded_lg()
                    .bg(theme::c(CHROME))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::c(SOFT))
                                    .child("SSH Keys"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap_1()
                                    .children([
                                        (KeyImportMode::ImportIntoKeychain, "Import to Keychain"),
                                        (KeyImportMode::LinkByPath, "Link by Path"),
                                        (KeyImportMode::SkipKeys, "Skip Keys"),
                                    ].into_iter().enumerate().map(|(i, (mode, lbl))| {
                                        let active = key_mode == mode;
                                        div()
                                            .id(("imp-kmode", i))
                                            .px_2p5()
                                            .py_1()
                                            .rounded_md()
                                            .cursor_pointer()
                                            .text_xs()
                                            .bg(if active {
                                                theme::hsla(ACCENT).opacity(0.16)
                                            } else {
                                                theme::hsla(SURFACE)
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                theme::c(ACCENT)
                                            } else {
                                                theme::c(LINE)
                                            })
                                            .text_color(if active {
                                                theme::c(FG)
                                            } else {
                                                theme::c(MUTED)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(ActiveModal::ImportHosts(modal)) =
                                                    this.modal.as_mut()
                                                {
                                                    modal.key_mode = mode;
                                                    cx.notify();
                                                }
                                            }))
                                            .child(lbl)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::c(SOFT))
                                    .child("Create Vault groups from client folders"),
                            )
                            .child(
                                div()
                                    .id("imp-grp-toggle")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .text_xs()
                                    .bg(if create_groups {
                                        theme::hsla(OK).opacity(0.16)
                                    } else {
                                        theme::hsla(SURFACE)
                                    })
                                    .border_1()
                                    .border_color(if create_groups {
                                        theme::c(OK)
                                    } else {
                                        theme::c(LINE)
                                    })
                                    .text_color(theme::c(FG))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(ActiveModal::ImportHosts(modal)) =
                                            this.modal.as_mut()
                                        {
                                            modal.create_groups = !modal.create_groups;
                                            cx.notify();
                                        }
                                    }))
                                    .child(if create_groups { "Enabled" } else { "Off" }),
                            ),
                    ),
            )
            // Footer
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        Button::new("imp-back-pick")
                            .ghost()
                            .small()
                            .label("Back")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(ActiveModal::ImportHosts(modal)) = this.modal.as_mut() {
                                    modal.step = ImportWizardStep::PickSource;
                                    modal.error_msg = None;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .child(
                                Button::new("imp-dry-run")
                                    .secondary()
                                    .small()
                                    .label("Dry Run")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.run_import_execution(true, cx);
                                    })),
                            )
                            .child(
                                Button::new("imp-commit")
                                    .primary()
                                    .small()
                                    .label(if busy {
                                        "Importing...".to_string()
                                    } else {
                                        format!("Import ({selected_count})")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.run_import_execution(false, cx);
                                    })),
                            ),
                    ),
            )
    }

    fn render_import_step_report(
        &self,
        m: &ImportHostsModal,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(rep) = m.report.as_ref() else {
            return div().child("No report available.");
        };

        let is_dry = rep.dry_run;
        let busy = m.busy;

        div()
            .flex()
            .flex_col()
            .gap_3()
            .when(is_dry, |d| {
                d.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(theme::hsla(INFO_SOFT).opacity(0.14))
                        .border_1()
                        .border_color(theme::c(INFO_SOFT))
                        .text_xs()
                        .text_color(theme::c(FG))
                        .child("Dry Run complete — no changes were written to your Vault."),
                )
            })
            // Stat summary strip
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(pill_badge(
                        format!(
                            "{}: {}",
                            if is_dry { "Would Import" } else { "Imported" },
                            rep.imported
                        ),
                        OK,
                        OK_SOFT,
                    ))
                    .child(pill_badge(
                        format!("Skipped: {}", rep.skipped),
                        WARN,
                        WARN_SOFT,
                    ))
                    .child(pill_badge(
                        format!("Failed: {}", rep.failed),
                        if rep.failed > 0 { DANGER } else { MUTED },
                        if rep.failed > 0 { DANGER_SOFT } else { MUTED },
                    ))
                    .child(pill_badge(
                        format!("Keys: {}", rep.keys_imported),
                        ACCENT,
                        ACCENT_SOFT,
                    ))
                    .child(pill_badge(
                        format!("Groups: {}", rep.groups_created),
                        INFO_SOFT,
                        INFO_SOFT,
                    )),
            )
            // Scrollable item breakdown
            .child(
                div()
                    .id("imp-report-scroll")
                    .max_h(px(270.))
                    .min_h_0()
                    .overflow_y_scroll()
                    .rounded_lg()
                    .bg(theme::c(CANVAS))
                    .border_1()
                    .border_color(theme::c(LINE))
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .children(rep.items.iter().enumerate().map(|(i, item)| {
                        let (lbl, bg, fg) = match item.kind {
                            ImportOutcomeKind::Imported => {
                                (if is_dry { "Dry OK" } else { "Imported" }, OK, OK_SOFT)
                            }
                            ImportOutcomeKind::Skipped => ("Skipped", WARN, WARN_SOFT),
                            ImportOutcomeKind::Failed => ("Failed", DANGER, DANGER_SOFT),
                        };
                        div()
                            .id(("imp-rep-row", i))
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(theme::c(SURFACE))
                            .border_1()
                            .border_color(theme::c(LINE))
                            .flex()
                            .flex_col()
                            .gap_0p5()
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
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(FG))
                                                    .truncate()
                                                    .child(item.label.clone()),
                                            )
                                            .when(!item.target.is_empty(), |d| {
                                                d.child(
                                                    div()
                                                        .font_family(theme::mono_font())
                                                        .text_xs()
                                                        .text_color(theme::c(MUTED))
                                                        .truncate()
                                                        .child(item.target.clone()),
                                                )
                                            }),
                                    )
                                    .child(pill_badge(lbl, bg, fg)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child(item.reason.clone()),
                            )
                    })),
            )
            // Footer
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        Button::new("imp-rep-back")
                            .ghost()
                            .small()
                            .label("Back to Preview")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(ActiveModal::ImportHosts(modal)) = this.modal.as_mut() {
                                    modal.step = ImportWizardStep::Preview;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .when(is_dry, |d| {
                                d.child(
                                    Button::new("imp-run-actual")
                                        .primary()
                                        .small()
                                        .label(if busy {
                                            "Importing..."
                                        } else {
                                            "Run Actual Import"
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.run_import_execution(false, cx);
                                        })),
                                )
                            })
                            .when(!is_dry, |d| {
                                d.child(
                                    Button::new("imp-done")
                                        .primary()
                                        .small()
                                        .label("Done")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.close_modal(cx);
                                        })),
                                )
                            }),
                    ),
            )
    }
}

fn pill_badge(label: impl Into<SharedString>, tint: u32, fg: u32) -> impl IntoElement {
    div()
        .px_2()
        .py_0p5()
        .rounded_md()
        .bg(theme::hsla(tint).opacity(0.16))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::c(fg))
        .child(label.into())
}
