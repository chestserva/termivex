//! Keyboard-driven fuzzy Command Palette (`Ctrl+K` / `Cmd+K`).
//! Searches across open terminal tabs, Vault SSH hosts, `~/.ssh/config` hosts,
//! command snippets, saved local projects, and workspace/app actions.

use crate::TermivexApp;
use crate::app_models::{ActiveModal, CommandPaletteModal, NavSection, VaultTransferMode};
use crate::theme::{
    self, ACCENT, ACCENT_SOFT, CHROME, FAINT, FG, INFO_SOFT, LINE, MUTED, OK_SOFT, SOFT, SURFACE,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use termivex_core::cli_ipc::register_ssh_url_handler;
use termivex_core::fuzzy::fuzzy_score;
use termivex_core::pane_tree::SplitAxis;

#[derive(Clone)]
pub enum PaletteAction {
    FocusTab(String),
    ConnectVaultHost {
        id: String,
        label: String,
        endpoint: String,
    },
    ConnectSshConfig(String),
    RunSnippet {
        label: String,
        command: String,
    },
    OpenProject {
        id: String,
        name: String,
        path: String,
        shell: String,
    },
    NewLocalTerminal,
    NewSshHost,
    ImportSshHosts,
    OpenCloudSync,
    BackupVault,
    RestoreVault,
    Navigate(NavSection),
    SplitActive(SplitAxis),
    ToggleBroadcast,
    ToggleRecording,
    ToggleDockerPanel,
    ToggleFilesPanel,
    RegisterSshHandler,
    OpenAgentTestShell,
    AgentKillSwitch,
}

#[derive(Clone)]
pub struct PaletteItem {
    pub category: &'static str,
    pub title: String,
    pub subtitle: String,
    pub icon: IconName,
    pub icon_color: u32,
    pub action: PaletteAction,
    pub score: i64,
}

impl TermivexApp {
    pub fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.modal, Some(ActiveModal::CommandPalette(_))) {
            self.modal = None;
            cx.notify();
            return;
        }
        let query = cx.new(|cx| {
            let s = InputState::new(window, cx)
                .placeholder("Type a host, tab, snippet, project, or action…");
            s.focus(window, cx);
            s
        });
        self.modal = Some(ActiveModal::CommandPalette(CommandPaletteModal {
            query,
            selected_index: 0,
        }));
        cx.notify();
    }

    pub fn build_palette_items(&self, query: &str) -> Vec<PaletteItem> {
        let mut items: Vec<PaletteItem> = Vec::new();
        let mut push_if_match = |category: &'static str,
                                 title: String,
                                 subtitle: String,
                                 icon: IconName,
                                 icon_color: u32,
                                 priority_boost: i64,
                                 action: PaletteAction| {
            let haystack = format!("{title} {subtitle} {category}");
            if let Some(s) = fuzzy_score(query, &haystack) {
                items.push(PaletteItem {
                    category,
                    title,
                    subtitle,
                    icon,
                    icon_color,
                    action,
                    score: s + priority_boost,
                });
            }
        };

        // 1. Open terminal tabs
        for tab in &self.tabs {
            push_if_match(
                "Open Tab",
                tab.title.clone(),
                tab.subtitle.clone(),
                IconName::Terminal,
                OK_SOFT,
                40,
                PaletteAction::FocusTab(tab.id.clone()),
            );
        }

        // 2. Saved Vault SSH hosts
        for h in &self.hosts {
            let endpoint = format!("{}@{}:{}", h.username, h.address, h.port);
            let tags_str = if h.tags.is_empty() {
                endpoint.clone()
            } else {
                format!("{endpoint} · {}", h.tags.join(", "))
            };
            push_if_match(
                "Host",
                h.label.clone(),
                tags_str,
                IconName::Server,
                ACCENT_SOFT,
                30,
                PaletteAction::ConnectVaultHost {
                    id: h.id.clone(),
                    label: h.label.clone(),
                    endpoint,
                },
            );
        }

        // 3. ~/.ssh/config hosts
        for c in &self.ssh_config_hosts {
            let endpoint = format!(
                "{}@{}:{}",
                c.user.as_deref().unwrap_or("root"),
                c.hostname,
                c.port
            );
            push_if_match(
                "~/.ssh/config",
                c.alias.clone(),
                endpoint,
                IconName::Cloud,
                INFO_SOFT,
                20,
                PaletteAction::ConnectSshConfig(c.alias.clone()),
            );
        }

        // 4. Snippets
        for sn in &self.snippets {
            let preview: String = sn
                .command
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(64)
                .collect();
            push_if_match(
                "Snippet",
                sn.label.clone(),
                format!("[{}] {}", sn.category, preview),
                IconName::Code,
                SOFT,
                15,
                PaletteAction::RunSnippet {
                    label: sn.label.clone(),
                    command: sn.command.clone(),
                },
            );
        }

        // 5. Projects
        for pr in &self.projects {
            push_if_match(
                "Project",
                pr.name.clone(),
                pr.path.clone(),
                IconName::FolderOpen,
                SOFT,
                10,
                PaletteAction::OpenProject {
                    id: pr.id.clone(),
                    name: pr.name.clone(),
                    path: pr.path.clone(),
                    shell: pr.shell.clone(),
                },
            );
        }

        // 6. Workspace & App Actions
        let has_active_tab = self.active_tab_id.is_some();
        let actions: Vec<(&str, &str, IconName, PaletteAction)> = vec![
            (
                "New Local Terminal",
                "Ctrl+Shift+T / Cmd+T",
                IconName::Terminal,
                PaletteAction::NewLocalTerminal,
            ),
            (
                "New SSH Host",
                "Add a host to the encrypted Vault",
                IconName::Plus,
                PaletteAction::NewSshHost,
            ),
            (
                "Import SSH Hosts",
                "OpenSSH Config, PuTTY, MobaXterm, WindTerm",
                IconName::Download,
                PaletteAction::ImportSshHosts,
            ),
            (
                "Cloud Sync (E2EE)",
                "Sync encrypted vault to S3, WebDAV, or Git",
                IconName::Cloud,
                PaletteAction::OpenCloudSync,
            ),
            (
                "Backup Vault (.tvex)",
                "Export encrypted vault archive",
                IconName::Upload,
                PaletteAction::BackupVault,
            ),
            (
                "Restore Vault (.tvex)",
                "Import encrypted vault archive",
                IconName::Download,
                PaletteAction::RestoreVault,
            ),
            (
                "Go to Hosts",
                "View saved and ~/.ssh/config hosts",
                IconName::Server,
                PaletteAction::Navigate(NavSection::Hosts),
            ),
            (
                "Go to SFTP",
                "Dual-pane local & remote SFTP browser",
                IconName::ArrowLeftRight,
                PaletteAction::Navigate(NavSection::Sftp),
            ),
            (
                "Go to Keychain & SSH Agent",
                "Manage SSH keys, agent identities, and known_hosts",
                IconName::KeyRound,
                PaletteAction::Navigate(NavSection::Keychain),
            ),
            (
                "Go to Port Forwarding Tunnels",
                "Manage -L / -R / SOCKS5 tunnels",
                IconName::Network,
                PaletteAction::Navigate(NavSection::PortForward),
            ),
            (
                "Go to Snippets",
                "Manage reusable command templates",
                IconName::Code,
                PaletteAction::Navigate(NavSection::Snippets),
            ),
            (
                "Go to Recordings",
                "Browse, replay, or delete saved .cast session recordings",
                IconName::Video,
                PaletteAction::Navigate(NavSection::Recordings),
            ),
            (
                "Go to AI Agent Broker",
                "Manage per-host agent permissions, tokens, and encrypted audit log",
                IconName::Bot,
                PaletteAction::Navigate(NavSection::Agents),
            ),
            (
                "Open Test Agent Shell (tvx)",
                "Mint a session token and launch a terminal preconfigured for tvx CLI",
                IconName::Terminal,
                PaletteAction::OpenAgentTestShell,
            ),
            (
                "Agent Kill Switch (Revoke All Tokens)",
                "Ctrl+Shift+K / Cmd+Shift+K — stop all active agents immediately",
                IconName::OctagonX,
                PaletteAction::AgentKillSwitch,
            ),
            (
                "Register ssh:// URL Handler",
                "Handle ssh://user@host:port links in OS",
                IconName::Link,
                PaletteAction::RegisterSshHandler,
            ),
        ];

        for (title, sub, icon, act) in actions {
            push_if_match("Action", title.into(), sub.into(), icon, MUTED, 5, act);
        }

        if has_active_tab {
            for (title, sub, icon, act) in [
                (
                    "Split Pane Right",
                    "Ctrl+Shift+E / Cmd+D",
                    IconName::Columns2,
                    PaletteAction::SplitActive(SplitAxis::Horizontal),
                ),
                (
                    "Split Pane Down",
                    "Ctrl+Shift+O / Cmd+Shift+D",
                    IconName::Rows2,
                    PaletteAction::SplitActive(SplitAxis::Vertical),
                ),
                (
                    "Toggle Broadcast Input",
                    "Ctrl+Shift+I / Cmd+Shift+I",
                    IconName::Radio,
                    PaletteAction::ToggleBroadcast,
                ),
                (
                    "Toggle Session Recording (.cast)",
                    "Record active pane to asciinema v2 file",
                    IconName::Video,
                    PaletteAction::ToggleRecording,
                ),
                (
                    "Toggle Docker / Podman Panel",
                    "Inspect containers & stream logs",
                    IconName::Box,
                    PaletteAction::ToggleDockerPanel,
                ),
                (
                    "Toggle Files Panel",
                    "Browse & edit remote/local files",
                    IconName::FolderOpen,
                    PaletteAction::ToggleFilesPanel,
                ),
            ] {
                push_if_match(
                    "Terminal",
                    title.into(),
                    sub.into(),
                    icon,
                    ACCENT_SOFT,
                    25,
                    act,
                );
            }
        }

        items.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.cmp(&b.title)));
        items.truncate(24);
        items
    }

    pub fn move_palette_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let query = match self.modal.as_ref() {
            Some(ActiveModal::CommandPalette(cp)) => cp.query.read(cx).value().to_string(),
            _ => return,
        };
        let count = self.build_palette_items(&query).len();
        if count == 0 {
            return;
        }
        if let Some(ActiveModal::CommandPalette(ref mut cp)) = self.modal {
            let cur = cp.selected_index.min(count - 1) as isize;
            cp.selected_index = (cur + delta).rem_euclid(count as isize) as usize;
            cx.notify();
        }
    }

    pub fn execute_palette_action(
        &mut self,
        action: PaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.modal = None;
        match action {
            PaletteAction::FocusTab(tid) => {
                self.active_tab_id = Some(tid.clone());
                if let Some(t) = self.tabs.iter().find(|t| t.id == tid)
                    && let Some(p) = t.focused_pane()
                {
                    let term = p.terminal.clone();
                    term.update(cx, |tv, cx| tv.focus(window, cx));
                }
            }
            PaletteAction::ConnectVaultHost {
                id,
                label,
                endpoint,
            } => {
                self.connect_ssh_host_tab(id, label, endpoint, window, cx);
            }
            PaletteAction::ConnectSshConfig(alias) => {
                self.connect_ssh_config_tab(alias, window, cx);
            }
            PaletteAction::RunSnippet { label, command } => {
                self.trigger_snippet_run(label, command, false, window, cx);
            }
            PaletteAction::OpenProject {
                id,
                name,
                path,
                shell,
            } => {
                let _ = self.core.db.touch_project_opened(&id);
                self.open_local_shell_tab(Some(shell), Some(path), Some(name), window, cx);
            }
            PaletteAction::NewLocalTerminal => {
                self.open_local_shell_tab(None, None, None, window, cx);
            }
            PaletteAction::NewSshHost => {
                self.open_host_form(None, window, cx);
            }
            PaletteAction::ImportSshHosts => {
                self.open_import_hosts_wizard(cx);
            }
            PaletteAction::OpenCloudSync => {
                self.open_cloud_sync_modal(window, cx);
            }
            PaletteAction::BackupVault => {
                self.open_vault_transfer_modal(VaultTransferMode::Export, window, cx);
            }
            PaletteAction::RestoreVault => {
                self.open_vault_transfer_modal(VaultTransferMode::Import, window, cx);
            }
            PaletteAction::Navigate(sec) => {
                self.active_tab_id = None;
                self.active_section = sec;
            }
            PaletteAction::SplitActive(axis) => {
                if let Some(tid) = self.active_tab_id.clone() {
                    self.split_focused_pane(&tid, axis, window, cx);
                }
            }
            PaletteAction::ToggleBroadcast => {
                if let Some(tid) = self.active_tab_id.clone() {
                    self.toggle_broadcast(&tid, cx);
                }
            }
            PaletteAction::ToggleRecording => {
                if let Some(tid) = self.active_tab_id.clone() {
                    self.toggle_focused_pane_recording(&tid, window, cx);
                }
            }
            PaletteAction::ToggleDockerPanel => {
                if let Some(tid) = self.active_tab_id.clone() {
                    self.toggle_tab_docker_panel(&tid, cx);
                }
            }
            PaletteAction::ToggleFilesPanel => {
                if let Some(tid) = self.active_tab_id.clone() {
                    self.toggle_tab_files_panel(&tid, cx);
                }
            }
            PaletteAction::RegisterSshHandler => match register_ssh_url_handler() {
                Ok(msg) => self.banner_info = Some(msg),
                Err(e) => self.banner_error = Some(e.to_string()),
            },
            PaletteAction::OpenAgentTestShell => {
                self.open_agent_test_shell_tab(window, cx);
            }
            PaletteAction::AgentKillSwitch => {
                self.trigger_agent_kill_switch(cx);
            }
        }
        cx.notify();
    }

    pub fn execute_palette_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (query, idx) = match self.modal.as_ref() {
            Some(ActiveModal::CommandPalette(cp)) => {
                (cp.query.read(cx).value().to_string(), cp.selected_index)
            }
            _ => return,
        };
        let items = self.build_palette_items(&query);
        if let Some(item) = items.get(idx).or_else(|| items.first()) {
            self.execute_palette_action(item.action.clone(), window, cx);
        }
    }

    pub fn render_command_palette_modal(
        &self,
        cp: &CommandPaletteModal,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let query = cp.query.read(cx).value().to_string();
        let items = self.build_palette_items(&query);
        let selected_idx = if items.is_empty() {
            0
        } else {
            cp.selected_index.min(items.len() - 1)
        };

        div()
            .w(px(580.))
            .max_h(px(520.))
            .rounded_xl()
            .bg(theme::c(SURFACE))
            .border_1()
            .border_color(theme::c(ACCENT))
            .shadow_lg()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .p_3()
                    .border_b_1()
                    .border_color(theme::c(LINE))
                    .child(theme::search_input(&cp.query)),
            )
            .child(
                div()
                    .id("cmd-palette-list")
                    .flex_1()
                    .min_h_0()
                    .h(px(360.))
                    .overflow_y_scroll()
                    .on_scroll(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .when(items.is_empty(), |d| {
                        d.child(
                            div()
                                .py_8()
                                .flex()
                                .justify_center()
                                .text_xs()
                                .text_color(theme::c(MUTED))
                                .child("No matching hosts, tabs, snippets, or actions."),
                        )
                    })
                    .children(items.into_iter().enumerate().map(|(i, item)| {
                        let is_sel = i == selected_idx;
                        let act = item.action.clone();
                        div()
                            .id(SharedString::from(format!("cp-item-{i}")))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2p5()
                            .px_3()
                            .py_2()
                            .rounded_lg()
                            .cursor_pointer()
                            .bg(if is_sel {
                                theme::hsla(ACCENT).opacity(0.18)
                            } else {
                                theme::hsla(SURFACE)
                            })
                            .border_1()
                            .border_color(if is_sel {
                                theme::c(ACCENT)
                            } else {
                                theme::c(SURFACE)
                            })
                            .hover(|s| s.bg(theme::c(CHROME)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.execute_palette_action(act.clone(), window, cx);
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2p5()
                                    .child(theme::icon(item.icon, 14.0, item.icon_color))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme::c(FG))
                                                    .truncate()
                                                    .child(item.title),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_family(theme::mono_font())
                                                    .text_color(theme::c(MUTED))
                                                    .truncate()
                                                    .child(item.subtitle),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(theme::c(CHROME))
                                    .text_xs()
                                    .text_color(theme::c(FAINT))
                                    .flex_shrink_0()
                                    .child(item.category),
                            )
                    })),
            )
            .child(
                div()
                    .px_3p5()
                    .py_2()
                    .border_t_1()
                    .border_color(theme::c(LINE))
                    .bg(theme::c(CHROME))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .text_color(theme::c(FAINT))
                    .child("↑/↓ Navigate · Enter Execute · Esc Close")
                    .child("Ctrl+K / Cmd+K"),
            )
    }
}
