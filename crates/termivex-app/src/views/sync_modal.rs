use crate::TermivexApp;
use crate::app_models::{ActiveModal, CloudSyncModal, PendingSyncConflicts};
use crate::theme::{
    self, ACCENT, ACCENT_SOFT, CANVAS, CHROME, DANGER, DANGER_SOFT, FG, LINE, MUTED, OK, OK_SOFT,
    SOFT, SURFACE, WARN, WARN_SOFT,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::InputState;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;
use termivex_core::sync::git::GitSyncConfig;
use termivex_core::sync::merge::{ConflictKind, ConflictResolution};
use termivex_core::sync::s3::S3Config;
use termivex_core::sync::webdav::WebDavConfig;
use termivex_core::sync::{SyncBackendKind, SyncConfig, SyncEngine, SyncResult, SyncSecrets};

fn sync_field(label: &'static str, control: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::c(SOFT))
                .child(label),
        )
        .child(control)
}

impl TermivexApp {
    pub fn refresh_sync_status(&mut self) {
        self.sync_status = SyncEngine::load_profile(&self.core.db)
            .ok()
            .flatten()
            .map(|p| (p.config.kind(), p.last_synced_at));
    }

    pub fn open_cloud_sync_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let profile = SyncEngine::load_profile(&self.core.db).ok().flatten();
        let has_saved = profile.is_some();
        let mut backend = SyncBackendKind::S3;
        let mut s3_cfg = S3Config::default();
        let mut dav_cfg = WebDavConfig::default();
        let mut git_cfg = GitSyncConfig::default();
        let mut secrets = SyncSecrets::default();
        let mut remember_passphrase = false;
        let mut last_synced_at = None;

        if let Some(p) = profile {
            backend = p.config.kind();
            remember_passphrase = p.remember_passphrase;
            last_synced_at = p.last_synced_at;
            secrets = p.secrets;
            match p.config {
                SyncConfig::S3(c) => s3_cfg = c,
                SyncConfig::WebDav(c) => dav_cfg = c,
                SyncConfig::Git(c) => git_cfg = c,
            }
        }

        let initial_pass = self.sync_session_passphrase.clone().or_else(|| {
            if remember_passphrase {
                SyncEngine::load_remembered_passphrase(&self.core.db)
            } else {
                None
            }
        });

        let modal = CloudSyncModal {
            backend,
            s3_endpoint: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("https://s3.us-east-1.amazonaws.com or R2/MinIO URL")
                    .default_value(s3_cfg.endpoint_url)
            }),
            s3_region: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("us-east-1 or auto")
                    .default_value(s3_cfg.region)
            }),
            s3_bucket: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("my-termivex-vault")
                    .default_value(s3_cfg.bucket)
            }),
            s3_key: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("termivex-sync.tvex")
                    .default_value(s3_cfg.object_key)
            }),
            s3_access_key: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Access Key ID")
                    .default_value(s3_cfg.access_key_id)
            }),
            s3_secret_key: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Secret Access Key")
                    .masked(true)
                    .default_value(secrets.s3_secret_access_key)
            }),
            s3_path_style: s3_cfg.path_style,
            dav_url: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("https://cloud.example.com/remote.php/dav/files/user/Termivex")
                    .default_value(dav_cfg.base_url)
            }),
            dav_path: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("termivex-sync.tvex")
                    .default_value(dav_cfg.remote_path)
            }),
            dav_user: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Username")
                    .default_value(dav_cfg.username)
            }),
            dav_pass: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Password or App Password")
                    .masked(true)
                    .default_value(secrets.webdav_password)
            }),
            git_url: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("git@github.com:you/my-vault.git")
                    .default_value(git_cfg.repo_url)
            }),
            git_branch: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("main")
                    .default_value(git_cfg.branch)
            }),
            git_path: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("termivex-sync.tvex")
                    .default_value(git_cfg.file_path)
            }),
            passphrase: cx.new(|cx| {
                let s = InputState::new(window, cx)
                    .placeholder("Sync passphrase (separate from OS keyring)")
                    .masked(true);
                if let Some(pw) = initial_pass {
                    s.default_value(pw)
                } else {
                    s
                }
            }),
            remember_passphrase,
            has_saved_profile: has_saved,
            last_synced_at,
            busy: false,
            status_msg: None,
            error_msg: None,
            pending_conflicts: None,
        };

        self.modal = Some(ActiveModal::CloudSync(Box::new(modal)));
        cx.notify();
    }

    fn extract_sync_inputs(&self, cx: &App) -> Option<(SyncConfig, SyncSecrets, String, bool)> {
        let Some(ActiveModal::CloudSync(ref m)) = self.modal else {
            return None;
        };
        let config = match m.backend {
            SyncBackendKind::S3 => SyncConfig::S3(S3Config {
                endpoint_url: m.s3_endpoint.read(cx).value().trim().to_string(),
                region: m.s3_region.read(cx).value().trim().to_string(),
                bucket: m.s3_bucket.read(cx).value().trim().to_string(),
                object_key: m.s3_key.read(cx).value().trim().to_string(),
                access_key_id: m.s3_access_key.read(cx).value().trim().to_string(),
                path_style: m.s3_path_style,
            }),
            SyncBackendKind::WebDav => SyncConfig::WebDav(WebDavConfig {
                base_url: m.dav_url.read(cx).value().trim().to_string(),
                remote_path: m.dav_path.read(cx).value().trim().to_string(),
                username: m.dav_user.read(cx).value().trim().to_string(),
            }),
            SyncBackendKind::Git => SyncConfig::Git(GitSyncConfig {
                repo_url: m.git_url.read(cx).value().trim().to_string(),
                branch: m.git_branch.read(cx).value().trim().to_string(),
                file_path: m.git_path.read(cx).value().trim().to_string(),
            }),
        };
        let secrets = SyncSecrets {
            s3_secret_access_key: m.s3_secret_key.read(cx).value().trim().to_string(),
            webdav_password: m.dav_pass.read(cx).value().to_string(),
        };
        let passphrase = m.passphrase.read(cx).value().to_string();
        let remember = m.remember_passphrase;
        Some((config, secrets, passphrase, remember))
    }

    pub fn save_cloud_sync_config(&mut self, cx: &mut Context<Self>) {
        let Some((config, secrets, passphrase, remember)) = self.extract_sync_inputs(cx) else {
            return;
        };
        if !passphrase.is_empty() {
            self.sync_session_passphrase = Some(passphrase.clone());
        }
        match SyncEngine::save_profile(
            &self.core.db,
            &config,
            &secrets,
            remember,
            if passphrase.is_empty() {
                None
            } else {
                Some(passphrase.as_str())
            },
        ) {
            Ok(()) => {
                self.refresh_sync_status();
                if let Some(ActiveModal::CloudSync(ref mut m)) = self.modal {
                    m.has_saved_profile = true;
                    m.error_msg = None;
                    m.status_msg =
                        Some("Sync configuration saved (credentials encrypted locally).".into());
                }
            }
            Err(e) => {
                if let Some(ActiveModal::CloudSync(ref mut m)) = self.modal {
                    m.status_msg = None;
                    m.error_msg = Some(e.to_string());
                }
            }
        }
        cx.notify();
    }

    pub fn test_cloud_sync_connection(&mut self, cx: &mut Context<Self>) {
        let Some((config, secrets, _, _)) = self.extract_sync_inputs(cx) else {
            return;
        };
        if let Some(ActiveModal::CloudSync(ref mut m)) = self.modal {
            m.busy = true;
            m.error_msg = None;
            m.status_msg = Some("Testing connection…".into());
        }
        cx.notify();

        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { SyncEngine::test_connection(&config, &secrets).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(ActiveModal::CloudSync(ref mut m)) = this.modal {
                    m.busy = false;
                    match res {
                        Ok(Ok(())) => {
                            m.error_msg = None;
                            m.status_msg = Some("Connection verified successfully.".into());
                        }
                        Ok(Err(e)) => {
                            m.status_msg = None;
                            m.error_msg = Some(e.to_string());
                        }
                        Err(e) => {
                            m.status_msg = None;
                            m.error_msg = Some(e.to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn run_cloud_sync_now(&mut self, cx: &mut Context<Self>) {
        let Some((config, secrets, passphrase, remember)) = self.extract_sync_inputs(cx) else {
            return;
        };
        if passphrase.trim().is_empty() {
            if let Some(ActiveModal::CloudSync(ref mut m)) = self.modal {
                m.status_msg = None;
                m.error_msg = Some(
                    "Enter your Sync Passphrase (separate from OS keyring) to encrypt/decrypt your vault.".into(),
                );
            }
            cx.notify();
            return;
        }

        // Persist config & remember-preference before syncing
        if let Err(e) = SyncEngine::save_profile(
            &self.core.db,
            &config,
            &secrets,
            remember,
            Some(passphrase.as_str()),
        ) {
            if let Some(ActiveModal::CloudSync(ref mut m)) = self.modal {
                m.error_msg = Some(e.to_string());
            }
            cx.notify();
            return;
        }
        self.sync_session_passphrase = Some(passphrase.clone());
        self.refresh_sync_status();

        if let Some(ActiveModal::CloudSync(ref mut m)) = self.modal {
            m.has_saved_profile = true;
            m.busy = true;
            m.error_msg = None;
            m.status_msg = Some("Encrypting & syncing vault…".into());
        }
        cx.notify();

        let db = self.core.db.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(
                    async move { SyncEngine::run_sync(&db, &config, &secrets, &passphrase).await },
                )
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(SyncResult::Completed {
                        stats,
                        synced_at,
                        remote_created,
                    })) => {
                        this.refresh_vault(cx);
                        this.refresh_sync_status();
                        if let Some(ActiveModal::CloudSync(ref mut m)) = this.modal {
                            m.busy = false;
                            m.error_msg = None;
                            m.last_synced_at = Some(synced_at);
                            m.status_msg = Some(if remote_created {
                                format!(
                                    "Initialized encrypted remote vault ({} records uploaded).",
                                    stats.pushed
                                )
                            } else {
                                format!(
                                    "Sync complete — {} pulled, {} pushed, {} unchanged.",
                                    stats.pulled, stats.pushed, stats.unchanged
                                )
                            });
                        }
                    }
                    Ok(Ok(SyncResult::Conflicts { plan, remote_etag })) => {
                        let mut resolutions = HashMap::new();
                        for c in &plan.conflicts {
                            resolutions.insert(c.conflict_id.clone(), ConflictResolution::KeepBoth);
                        }
                        if let Some(ActiveModal::CloudSync(ref mut m)) = this.modal {
                            m.busy = false;
                            m.error_msg = None;
                            m.status_msg = None;
                            m.pending_conflicts = Some(PendingSyncConflicts {
                                plan,
                                remote_etag,
                                resolutions,
                            });
                        }
                    }
                    Ok(Err(e)) => {
                        if let Some(ActiveModal::CloudSync(ref mut m)) = this.modal {
                            m.busy = false;
                            m.status_msg = None;
                            m.error_msg = Some(e.to_string());
                        }
                    }
                    Err(e) => {
                        if let Some(ActiveModal::CloudSync(ref mut m)) = this.modal {
                            m.busy = false;
                            m.status_msg = None;
                            m.error_msg = Some(e.to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply_cloud_sync_conflicts(&mut self, cx: &mut Context<Self>) {
        let Some((config, secrets, passphrase, _)) = self.extract_sync_inputs(cx) else {
            return;
        };
        let pending = if let Some(ActiveModal::CloudSync(ref mut m)) = self.modal {
            m.busy = true;
            m.error_msg = None;
            m.status_msg =
                Some("Applying conflict resolutions & uploading encrypted vault…".into());
            m.pending_conflicts.take()
        } else {
            None
        };
        let Some(pending) = pending else {
            return;
        };
        cx.notify();

        let db = self.core.db.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    SyncEngine::finish_sync_with_resolutions(
                        &db,
                        &config,
                        &secrets,
                        &passphrase,
                        pending.plan,
                        &pending.resolutions,
                        pending.remote_etag.as_deref(),
                    )
                    .await
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(SyncResult::Completed {
                        stats, synced_at, ..
                    })) => {
                        this.refresh_vault(cx);
                        this.refresh_sync_status();
                        if let Some(ActiveModal::CloudSync(ref mut m)) = this.modal {
                            m.busy = false;
                            m.error_msg = None;
                            m.last_synced_at = Some(synced_at);
                            m.status_msg = Some(format!(
                                "Conflicts resolved & synced ({} resolved, {} pulled, {} pushed).",
                                stats.conflicts, stats.pulled, stats.pushed
                            ));
                        }
                    }
                    Ok(Ok(SyncResult::Conflicts { .. })) => {}
                    Ok(Err(e)) => {
                        if let Some(ActiveModal::CloudSync(ref mut m)) = this.modal {
                            m.busy = false;
                            m.status_msg = None;
                            m.error_msg = Some(e.to_string());
                        }
                    }
                    Err(e) => {
                        if let Some(ActiveModal::CloudSync(ref mut m)) = this.modal {
                            m.busy = false;
                            m.status_msg = None;
                            m.error_msg = Some(e.to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn render_cloud_sync_modal(
        &self,
        m: &CloudSyncModal,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if let Some(ref pending) = m.pending_conflicts {
            return self
                .render_sync_conflicts_view(m, pending, cx)
                .into_any_element();
        }

        let backend = m.backend;
        let busy = m.busy;
        let remember = m.remember_passphrase;
        let path_style = m.s3_path_style;
        let dav_insecure = backend == SyncBackendKind::WebDav
            && m.dav_url.read(cx).value().trim().starts_with("http://");

        div()
            .w(px(590.))
            .max_h(px(760.))
            .rounded_xl()
            .bg(theme::c(SURFACE))
            .border_1()
            .border_color(theme::c(LINE))
            .shadow_lg()
            .flex()
            .flex_col()
            .overflow_hidden()
            // Header
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px_6()
                    .py_4()
                    .border_b_1()
                    .border_color(theme::c(LINE))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .w(px(34.))
                                    .h(px(34.))
                                    .rounded_lg()
                                    .bg(theme::hsla(ACCENT).opacity(0.16))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(theme::icon(IconName::Cloud, 17.0, ACCENT_SOFT)),
                            )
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
                                            .child("End-to-End Encrypted Sync"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .child("Client-side Argon2id + ChaCha20-Poly1305 (.tvex) · Storage never sees plaintext."),
                                    ),
                            ),
                    )
                    .child(
                        Button::new("sync-modal-close")
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(IconName::X))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_modal(cx);
                            })),
                    ),
            )
            // Body
            .child(
                div()
                    .id("sync-modal-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .on_scroll(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .px_6()
                    .py_4()
                    .flex()
                    .flex_col()
                    .gap_4()
                    // Backend Segmented Control
                    .child(sync_field(
                        "Storage Backend (User-Owned)",
                        div()
                            .w_full()
                            .p_1()
                            .rounded_lg()
                            .bg(theme::c(CHROME))
                            .border_1()
                            .border_color(theme::c(LINE))
                            .flex()
                            .flex_row()
                            .gap_1()
                            .child(
                                div().flex_1().child(
                                    Button::new("sync-be-s3")
                                        .with_variant(if backend == SyncBackendKind::S3 {
                                            gpui_kit::component::button::ButtonVariant::Primary
                                        } else {
                                            gpui_kit::component::button::ButtonVariant::Ghost
                                        })
                                        .small()
                                        .w_full()
                                        .label("S3 / R2 / MinIO")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(ActiveModal::CloudSync(ref mut m)) =
                                                this.modal
                                            {
                                                m.backend = SyncBackendKind::S3;
                                                m.error_msg = None;
                                            }
                                            cx.notify();
                                        })),
                                ),
                            )
                            .child(
                                div().flex_1().child(
                                    Button::new("sync-be-dav")
                                        .with_variant(if backend == SyncBackendKind::WebDav {
                                            gpui_kit::component::button::ButtonVariant::Primary
                                        } else {
                                            gpui_kit::component::button::ButtonVariant::Ghost
                                        })
                                        .small()
                                        .w_full()
                                        .label("WebDAV")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(ActiveModal::CloudSync(ref mut m)) =
                                                this.modal
                                            {
                                                m.backend = SyncBackendKind::WebDav;
                                                m.error_msg = None;
                                            }
                                            cx.notify();
                                        })),
                                ),
                            )
                            .child(
                                div().flex_1().child(
                                    Button::new("sync-be-git")
                                        .with_variant(if backend == SyncBackendKind::Git {
                                            gpui_kit::component::button::ButtonVariant::Primary
                                        } else {
                                            gpui_kit::component::button::ButtonVariant::Ghost
                                        })
                                        .small()
                                        .w_full()
                                        .label("Git Repo")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(ActiveModal::CloudSync(ref mut m)) =
                                                this.modal
                                            {
                                                m.backend = SyncBackendKind::Git;
                                                m.error_msg = None;
                                            }
                                            cx.notify();
                                        })),
                                ),
                            ),
                    ))
                    // Backend-specific configuration fields
                    .child(match backend {
                        SyncBackendKind::S3 => div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(sync_field("Endpoint URL", theme::clean_input(&m.s3_endpoint)))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap_3()
                                    .child(
                                        div()
                                            .flex_1()
                                            .child(sync_field("Bucket", theme::clean_input(&m.s3_bucket))),
                                    )
                                    .child(
                                        div()
                                            .w(px(170.))
                                            .child(sync_field("Region", theme::clean_input(&m.s3_region))),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap_3()
                                    .child(div().flex_1().child(sync_field(
                                        "Object Key",
                                        theme::clean_input(&m.s3_key),
                                    )))
                                    .child(div().w(px(210.)).child(sync_field(
                                        "URL Style",
                                        div()
                                            .w_full()
                                            .p_1()
                                            .rounded_lg()
                                            .bg(theme::c(CHROME))
                                            .border_1()
                                            .border_color(theme::c(LINE))
                                            .flex()
                                            .flex_row()
                                            .gap_1()
                                            .child(
                                                div().flex_1().child(
                                                    Button::new("s3-style-path")
                                                        .with_variant(if path_style {
                                                            gpui_kit::component::button::ButtonVariant::Primary
                                                        } else {
                                                            gpui_kit::component::button::ButtonVariant::Ghost
                                                        })
                                                        .small()
                                                        .w_full()
                                                        .label("Path")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            if let Some(ActiveModal::CloudSync(
                                                                ref mut m,
                                                            )) = this.modal
                                                            {
                                                                m.s3_path_style = true;
                                                            }
                                                            cx.notify();
                                                        })),
                                                ),
                                            )
                                            .child(
                                                div().flex_1().child(
                                                    Button::new("s3-style-vhost")
                                                        .with_variant(if !path_style {
                                                            gpui_kit::component::button::ButtonVariant::Primary
                                                        } else {
                                                            gpui_kit::component::button::ButtonVariant::Ghost
                                                        })
                                                        .small()
                                                        .w_full()
                                                        .label("VHost")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            if let Some(ActiveModal::CloudSync(
                                                                ref mut m,
                                                            )) = this.modal
                                                            {
                                                                m.s3_path_style = false;
                                                            }
                                                            cx.notify();
                                                        })),
                                                ),
                                            ),
                                    ))),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap_3()
                                    .child(div().flex_1().child(sync_field(
                                        "Access Key ID",
                                        theme::clean_input(&m.s3_access_key),
                                    )))
                                    .child(div().flex_1().child(sync_field(
                                        "Secret Access Key",
                                        theme::clean_input(&m.s3_secret_key),
                                    ))),
                            )
                            .into_any_element(),
                        SyncBackendKind::WebDav => div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(sync_field("WebDAV Folder URL", theme::clean_input(&m.dav_url)))
                            .when(dav_insecure, |d| {
                                d.child(
                                    div()
                                        .px_3()
                                        .py_2()
                                        .rounded_lg()
                                        .bg(theme::hsla(WARN).opacity(0.14))
                                        .border_1()
                                        .border_color(theme::c(WARN))
                                        .text_xs()
                                        .text_color(theme::c(WARN_SOFT))
                                        .child("Warning: HTTP is unencrypted transport. Payload stays E2EE, but HTTPS is strongly recommended."),
                                )
                            })
                            .child(sync_field("Remote Filename", theme::clean_input(&m.dav_path)))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap_3()
                                    .child(div().flex_1().child(sync_field(
                                        "Username",
                                        theme::clean_input(&m.dav_user),
                                    )))
                                    .child(div().flex_1().child(sync_field(
                                        "Password / App Password",
                                        theme::clean_input(&m.dav_pass),
                                    ))),
                            )
                            .into_any_element(),
                        SyncBackendKind::Git => div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(sync_field("Git Remote URL", theme::clean_input(&m.git_url)))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap_3()
                                    .child(div().w(px(180.)).child(sync_field(
                                        "Branch",
                                        theme::clean_input(&m.git_branch),
                                    )))
                                    .child(div().flex_1().child(sync_field(
                                        "Encrypted File Path",
                                        theme::clean_input(&m.git_path),
                                    ))),
                            )
                            .child(
                                div()
                                    .px_3()
                                    .py_2()
                                    .rounded_lg()
                                    .bg(theme::c(CANVAS))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .text_xs()
                                    .text_color(theme::c(MUTED))
                                    .child("Uses your system `git` CLI and existing SSH keys / credential helper. Only the encrypted .tvex blob is ever committed."),
                            )
                            .into_any_element(),
                    })
                    // Sync Passphrase Card
                    .child(
                        div()
                            .p_3p5()
                            .rounded_xl()
                            .bg(theme::c(CANVAS))
                            .border_1()
                            .border_color(theme::c(LINE))
                            .flex()
                            .flex_col()
                            .gap_2p5()
                            .child(sync_field(
                                "Sync Passphrase (Never leaves your device)",
                                theme::clean_input(&m.passphrase),
                            ))
                            .child(
                                div()
                                    .id("sync-remember-pass-toggle")
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(ActiveModal::CloudSync(ref mut m)) = this.modal
                                        {
                                            m.remember_passphrase = !m.remember_passphrase;
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .w(px(16.))
                                            .h(px(16.))
                                            .rounded_sm()
                                            .border_1()
                                            .border_color(theme::c(if remember {
                                                ACCENT
                                            } else {
                                                LINE
                                            }))
                                            .bg(if remember {
                                                theme::hsla(ACCENT).opacity(0.22)
                                            } else {
                                                theme::hsla(CHROME)
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when(remember, |d| {
                                                d.child(theme::icon(
                                                    IconName::Check,
                                                    11.0,
                                                    ACCENT_SOFT,
                                                ))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(SOFT))
                                            .child("Remember sync passphrase in OS Keyring (off by default — kept in memory per session otherwise)"),
                                    ),
                            ),
                    )
                    // Status / Error Feedback
                    .when_some(m.status_msg.clone(), |d, msg| {
                        d.child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded_lg()
                                .bg(theme::hsla(OK).opacity(0.14))
                                .border_1()
                                .border_color(theme::c(OK))
                                .text_xs()
                                .text_color(theme::c(OK_SOFT))
                                .child(msg),
                        )
                    })
                    .when_some(m.error_msg.clone(), |d, err| {
                        d.child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded_lg()
                                .bg(theme::hsla(DANGER).opacity(0.14))
                                .border_1()
                                .border_color(theme::c(DANGER))
                                .text_xs()
                                .text_color(theme::c(DANGER_SOFT))
                                .child(err),
                        )
                    })
                    .when_some(m.last_synced_at.clone(), |d, ts| {
                        d.child(
                            div()
                                .text_xs()
                                .font_family(theme::mono_font())
                                .text_color(theme::c(MUTED))
                                .child(format!("Last synced: {ts}")),
                        )
                    }),
            )
            // Footer
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_6()
                    .py_3p5()
                    .border_t_1()
                    .border_color(theme::c(LINE))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .when(m.has_saved_profile, |d| {
                                d.child(
                                    Button::new("sync-clear-btn")
                                        .ghost()
                                        .small()
                                        .disabled(busy)
                                        .label("Disconnect")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let _ = SyncEngine::clear_profile(&this.core.db);
                                            this.sync_session_passphrase = None;
                                            this.refresh_sync_status();
                                            this.modal = None;
                                            this.banner_info = Some(
                                                "Cloud Sync disconnected (local vault untouched)."
                                                    .into(),
                                            );
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                Button::new("sync-test-btn")
                                    .secondary()
                                    .small()
                                    .disabled(busy)
                                    .label("Test Connection")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.test_cloud_sync_connection(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("sync-save-btn")
                                    .secondary()
                                    .small()
                                    .disabled(busy)
                                    .label("Save")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_cloud_sync_config(cx);
                                    })),
                            )
                            .child(
                                Button::new("sync-now-btn")
                                    .primary()
                                    .small()
                                    .disabled(busy)
                                    .icon(Icon::new(IconName::RefreshCw))
                                    .label(if busy { "Syncing…" } else { "Sync Now" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.run_cloud_sync_now(cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_sync_conflicts_view(
        &self,
        m: &CloudSyncModal,
        pending: &PendingSyncConflicts,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let count = pending.plan.conflicts.len();
        let busy = m.busy;

        div()
            .w(px(640.))
            .max_h(px(760.))
            .rounded_xl()
            .bg(theme::c(SURFACE))
            .border_1()
            .border_color(theme::c(WARN))
            .shadow_lg()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px_6()
                    .py_4()
                    .border_b_1()
                    .border_color(theme::c(LINE))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .w(px(34.))
                                    .h(px(34.))
                                    .rounded_lg()
                                    .bg(theme::hsla(WARN).opacity(0.18))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(theme::icon(IconName::TriangleAlert, 17.0, WARN_SOFT)),
                            )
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
                                            .child(format!(
                                                "Resolve {count} Sync {}",
                                                if count == 1 { "Conflict" } else { "Conflicts" }
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(MUTED))
                                            .child("Both local and remote changed these records. Choose which version to keep (no silent data loss)."),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .id("sync-conflicts-scroll")
                    .flex_1()
                    .min_h_0()
                    .h(px(420.))
                    .overflow_y_scroll()
                    .on_scroll(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .px_6()
                    .py_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(pending.plan.conflicts.iter().map(|c| {
                        let current_choice = pending
                            .resolutions
                            .get(&c.conflict_id)
                            .copied()
                            .unwrap_or(ConflictResolution::KeepBoth);
                        let kind_badge = match c.conflict_kind {
                            ConflictKind::BothModified => "Both Modified",
                            ConflictKind::DeletedLocallyModifiedRemotely => {
                                "Deleted Locally · Edited Remotely"
                            }
                            ConflictKind::ModifiedLocallyDeletedRemotely => {
                                "Edited Locally · Deleted Remotely"
                            }
                        };
                        let cid_l = c.conflict_id.clone();
                        let cid_r = c.conflict_id.clone();
                        let cid_b = c.conflict_id.clone();

                        div()
                            .p_3p5()
                            .rounded_xl()
                            .bg(theme::c(CANVAS))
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
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(theme::hsla(ACCENT).opacity(0.18))
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(ACCENT_SOFT))
                                                    .child(c.entity_kind.display_name()),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::c(FG))
                                                    .child(c.label.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::c(WARN_SOFT))
                                            .child(kind_badge),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_family(theme::mono_font())
                                            .text_color(theme::c(SOFT))
                                            .child(format!("Local:  {}", c.local_summary)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_family(theme::mono_font())
                                            .text_color(theme::c(SOFT))
                                            .child(format!("Remote: {}", c.remote_summary)),
                                    ),
                            )
                            // Standard 3-option segmented control
                            .child(
                                div()
                                    .w_full()
                                    .p_1()
                                    .rounded_lg()
                                    .bg(theme::c(CHROME))
                                    .border_1()
                                    .border_color(theme::c(LINE))
                                    .flex()
                                    .flex_row()
                                    .gap_1()
                                    .child(
                                        div().flex_1().child(
                                            Button::new(SharedString::from(format!(
                                                "c-local-{}",
                                                c.conflict_id
                                            )))
                                            .with_variant(
                                                if current_choice == ConflictResolution::KeepLocal {
                                                    gpui_kit::component::button::ButtonVariant::Primary
                                                } else {
                                                    gpui_kit::component::button::ButtonVariant::Ghost
                                                },
                                            )
                                            .small()
                                            .w_full()
                                            .label("Keep Local")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(ActiveModal::CloudSync(ref mut m)) =
                                                    this.modal
                                                    && let Some(ref mut p) = m.pending_conflicts
                                                {
                                                    p.resolutions.insert(
                                                        cid_l.clone(),
                                                        ConflictResolution::KeepLocal,
                                                    );
                                                }
                                                cx.notify();
                                            })),
                                        ),
                                    )
                                    .child(
                                        div().flex_1().child(
                                            Button::new(SharedString::from(format!(
                                                "c-remote-{}",
                                                c.conflict_id
                                            )))
                                            .with_variant(
                                                if current_choice == ConflictResolution::KeepRemote
                                                {
                                                    gpui_kit::component::button::ButtonVariant::Primary
                                                } else {
                                                    gpui_kit::component::button::ButtonVariant::Ghost
                                                },
                                            )
                                            .small()
                                            .w_full()
                                            .label("Keep Remote")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(ActiveModal::CloudSync(ref mut m)) =
                                                    this.modal
                                                    && let Some(ref mut p) = m.pending_conflicts
                                                {
                                                    p.resolutions.insert(
                                                        cid_r.clone(),
                                                        ConflictResolution::KeepRemote,
                                                    );
                                                }
                                                cx.notify();
                                            })),
                                        ),
                                    )
                                    .child(
                                        div().flex_1().child(
                                            Button::new(SharedString::from(format!(
                                                "c-both-{}",
                                                c.conflict_id
                                            )))
                                            .with_variant(
                                                if current_choice == ConflictResolution::KeepBoth {
                                                    gpui_kit::component::button::ButtonVariant::Primary
                                                } else {
                                                    gpui_kit::component::button::ButtonVariant::Ghost
                                                },
                                            )
                                            .small()
                                            .w_full()
                                            .label("Keep Both")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(ActiveModal::CloudSync(ref mut m)) =
                                                    this.modal
                                                    && let Some(ref mut p) = m.pending_conflicts
                                                {
                                                    p.resolutions.insert(
                                                        cid_b.clone(),
                                                        ConflictResolution::KeepBoth,
                                                    );
                                                }
                                                cx.notify();
                                            })),
                                        ),
                                    ),
                            )
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .px_6()
                    .py_3p5()
                    .border_t_1()
                    .border_color(theme::c(LINE))
                    .child(
                        Button::new("sync-conflict-cancel")
                            .ghost()
                            .small()
                            .disabled(busy)
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(ActiveModal::CloudSync(ref mut m)) = this.modal {
                                    m.pending_conflicts = None;
                                    m.status_msg =
                                        Some("Sync cancelled — local vault unchanged.".into());
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("sync-conflict-apply")
                            .primary()
                            .small()
                            .disabled(busy)
                            .icon(Icon::new(IconName::Check))
                            .label(if busy {
                                "Applying…"
                            } else {
                                "Apply & Finish Sync"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.apply_cloud_sync_conflicts(cx);
                            })),
                    ),
            )
    }
}
