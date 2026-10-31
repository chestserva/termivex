import React, { useCallback, useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Fingerprint, Clock, ShieldCheck, Server } from "lucide-react";
import { Sidebar, type NavSection } from "./components/Sidebar";
import { TopTabBar } from "./components/TopTabBar";
import { HostsView } from "./components/HostsView";
import { TerminalWorkspace } from "./components/TerminalWorkspace";
import { SftpDualPane } from "./components/SftpDualPane";
import { KeychainView } from "./components/KeychainView";
import { PortForwardView } from "./components/PortForwardView";
import { SnippetsView } from "./components/SnippetsView";
import { ProjectsView, SHELL_LABELS } from "./components/ProjectsView";
import { ProjectDialog } from "./components/ProjectDialog";
import { useAppUpdater } from "./hooks/useAppUpdater";
import { UnsavedChangesDialog } from "./components/UnsavedChangesDialog";
import { VaultTransferDialog } from "./components/VaultTransferDialog";
import { DEFAULT_SHELL, isWindows } from "./platform";
import type { FilesPanelHandle } from "./components/files/FilesPanel";
import { tauriApi } from "./services/tauriApi";
import type {
  HostConfig,
  HostGroup,
  HostInput,
  LocalShell,
  PortForwardRule,
  PortForwardStatus,
  ProjectInput,
  ProjectRecord,
  SnippetRecord,
  SshConfigHost,
  SshKeyRecord,
  WorkspaceTab,
} from "./types/models";

export const App: React.FC = () => {
  // Startup Loading Animation State
  const [appReady, setAppReady] = useState(false);

  // --- Unsaved editor files (Files panel): ask before anything closes them ---
  const filesPanelsRef = useRef<Map<string, FilesPanelHandle>>(new Map());
  const dirtyFilesRef = useRef<Record<string, string[]>>({});
  const [unsavedPrompt, setUnsavedPrompt] = useState<{
    files: string[];
    sessionIds: string[];
    resolve: (proceed: boolean) => void;
  } | null>(null);
  const [savingUnsaved, setSavingUnsaved] = useState(false);

  const registerFilesPanel = useCallback((sessionId: string, handle: FilesPanelHandle | null) => {
    if (handle) filesPanelsRef.current.set(sessionId, handle);
    else filesPanelsRef.current.delete(sessionId);
  }, []);

  const handleFilesDirtyChange = useCallback((sessionId: string, dirtyPaths: string[]) => {
    if (dirtyPaths.length > 0) dirtyFilesRef.current[sessionId] = dirtyPaths;
    else delete dirtyFilesRef.current[sessionId];
  }, []);

  /** Resolves true when it's OK to close (nothing unsaved, saved, or discarded). */
  const confirmUnsaved = useCallback(
    (sessionIds?: string[]) =>
      new Promise<boolean>((resolve) => {
        const ids = (sessionIds ?? Object.keys(dirtyFilesRef.current)).filter(
          (id) => (dirtyFilesRef.current[id]?.length ?? 0) > 0
        );
        if (ids.length === 0) {
          resolve(true);
          return;
        }
        setUnsavedPrompt({ files: ids.flatMap((id) => dirtyFilesRef.current[id]), sessionIds: ids, resolve });
      }),
    []
  );

  const { updater, installUpdate, appVersion } = useAppUpdater(() => confirmUnsaved());

  const requestCloseWindow = useCallback(async () => {
    if (await confirmUnsaved()) await getCurrentWindow().destroy();
  }, [confirmUnsaved]);

  // Alt+F4 / taskbar close: let it through when nothing is unsaved, otherwise ask first
  useEffect(() => {
    const unlisten = getCurrentWindow().onCloseRequested((event) => {
      if (Object.keys(dirtyFilesRef.current).length === 0) return;
      event.preventDefault();
      confirmUnsaved().then((ok) => {
        if (ok) getCurrentWindow().destroy();
      });
    });
    return () => {
      unlisten.then((fn) => fn()).catch(() => {});
    };
  }, [confirmUnsaved]);

  // Navigation & Multi-Tab State
  const [activeSection, setActiveSection] = useState<NavSection>("hosts");
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false);
  const [tabs, setTabs] = useState<WorkspaceTab[]>([]);
  const [activeTabId, setActiveTabId] = useState<string | null>(null);
  const [sftpTargetHostId, setSftpTargetHostId] = useState<string | null>(null);

  // Vault Entities
  const [groups, setGroups] = useState<HostGroup[]>([]);
  const [hosts, setHosts] = useState<HostConfig[]>([]);
  const [sshConfigHosts, setSshConfigHosts] = useState<SshConfigHost[]>([]);
  const [sshKeys, setSshKeys] = useState<SshKeyRecord[]>([]);
  const [portForwards, setPortForwards] = useState<PortForwardRule[]>([]);
  const [forwardStatuses, setForwardStatuses] = useState<PortForwardStatus[]>(
    []
  );
  const [snippets, setSnippets] = useState<SnippetRecord[]>([]);
  const [projects, setProjects] = useState<ProjectRecord[]>([]);
  const [projectDialog, setProjectDialog] = useState<{
    title: string;
    initial: ProjectInput;
  } | null>(null);
  // Latest folder reported by each local tab's prompt (OSC 9;9). State, because the
  // Files panel follows it live; updated only when the folder actually changes.
  const [tabCwds, setTabCwds] = useState<Record<string, string>>({});
  const [vaultTransfer, setVaultTransfer] = useState<"export" | "import" | null>(null);
  const [bannerError, setBannerError] = useState<string | null>(null);

  const refreshVault = useCallback(async () => {
    try {
      const [g, h, cfgH, k, pf, st, sn, pr] = await Promise.all([
        tauriApi.listGroups(),
        tauriApi.listHosts(),
        tauriApi.listSshConfigHosts().catch(() => []),
        tauriApi.listSshKeys(),
        tauriApi.listPortForwards(),
        tauriApi.listPortForwardStatuses(),
        tauriApi.listSnippets(),
        tauriApi.listProjects(),
      ]);
      setGroups(g);
      setHosts(h);
      setSshConfigHosts(cfgH);
      setSshKeys(k);
      setPortForwards(pf);
      setForwardStatuses(st);
      setSnippets(sn);
      setProjects(pr);
    } catch (err) {
      setBannerError(`Failed to load Vault: ${String(err)}`);
    }
  }, []);

  useEffect(() => {
    let mounted = true;
    refreshVault().finally(() => {
      setTimeout(() => {
        if (mounted) setAppReady(true);
      }, 450);
    });

    const timer = setInterval(() => {
      tauriApi
        .listPortForwardStatuses()
        .then(setForwardStatuses)
        .catch(() => {});
    }, 3000);

    // Prevent WebView2 default browser context menu (Back / Refresh / Save as / Print)
    const handleGlobalContextMenu = (e: MouseEvent) => {
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" || target.tagName === "TEXTAREA") &&
        !target.classList.contains("xterm-helper-textarea")
      ) {
        return;
      }
      e.preventDefault();
    };

    // Prevent F5 / Ctrl+R from reloading the entire WebView2 page and killing active SSH/SFTP sessions
    const handleGlobalKeyDown = (e: KeyboardEvent) => {
      if (
        e.key === "F5" ||
        ((e.ctrlKey || e.metaKey) && (e.key === "r" || e.key === "R"))
      ) {
        e.preventDefault();
        refreshVault();
      }
    };

    window.addEventListener("contextmenu", handleGlobalContextMenu);
    window.addEventListener("keydown", handleGlobalKeyDown);

    return () => {
      mounted = false;
      clearInterval(timer);
      window.removeEventListener("contextmenu", handleGlobalContextMenu);
      window.removeEventListener("keydown", handleGlobalKeyDown);
    };
  }, [refreshVault]);

  // --- Terminal & Session Launchers ---
  const handleQuickLocalShell = async (shell: LocalShell = DEFAULT_SHELL) => {
    setBannerError(null);
    try {
      const sessionId = await tauriApi.spawnLocalShell(shell, 110, 32);
      const labelMap = {
        powershell: "PowerShell",
        cmd: "CMD Prompt",
        wsl: "WSL Linux",
        system: "Terminal",
      };
      const newTab: WorkspaceTab = {
        id: sessionId,
        title: labelMap[shell],
        subtitle: isWindows ? "Local ConPTY" : "Local shell",
        kind: "local",
        shellType: shell,
        connected: true,
        status: "connected",
      };
      setTabs((prev) => [...prev, newTab]);
      setActiveTabId(sessionId);
    } catch (err) {
      setBannerError(`Failed to spawn Local Shell (${shell}): ${String(err)}`);
    }
  };

  // --- Projects: one-click local terminal already inside the project folder ---
  const handleOpenProject = async (project: ProjectRecord) => {
    setBannerError(null);
    try {
      const sessionId = await tauriApi.openProject(project.id, 110, 32);
      const newTab: WorkspaceTab = {
        id: sessionId,
        title: project.name,
        subtitle: `${SHELL_LABELS[project.shell]} • ${project.path}`,
        kind: "local",
        shellType: project.shell,
        connected: true,
        status: "connected",
      };
      setTabs((prev) => [...prev, newTab]);
      setActiveTabId(sessionId);
    } catch (err) {
      setBannerError(`Failed to open project "${project.name}": ${String(err)}`);
    }
  };

  const handleAddTabToProject = async (tab: WorkspaceTab) => {
    // Windows tabs report their folder via OSC 9;9; on Linux ask the backend
    const context = tabCwds[tab.id]
      ? null
      : await tauriApi.filesContext({ session_id: tab.id, host_id: null }).catch(() => null);
    setProjectDialog({
      title: "Add to Project",
      initial: {
        id: null,
        name: tab.customTitle ?? tab.title,
        path: tabCwds[tab.id] ?? context?.cwd ?? "",
        shell: tab.shellType ?? DEFAULT_SHELL,
      },
    });
  };

  const handleNewProject = () => {
    setProjectDialog({
      title: "New Project",
      initial: { id: null, name: "", path: "", shell: DEFAULT_SHELL },
    });
  };

  const handleEditProject = (project: ProjectRecord) => {
    setProjectDialog({
      title: "Edit Project",
      initial: {
        id: project.id,
        name: project.name,
        path: project.path,
        shell: project.shell,
      },
    });
  };

  const handleSubmitProject = async (input: ProjectInput) => {
    await tauriApi.saveProject(input); // throws -> ProjectDialog shows the error
    setProjectDialog(null);
    setProjects(await tauriApi.listProjects());
  };

  const handleDeleteProject = async (id: string) => {
    await tauriApi.deleteProject(id);
    setProjects(await tauriApi.listProjects());
  };

  const handleTabCwd = useCallback((sessionId: string, cwd: string) => {
    setTabCwds((prev) => (prev[sessionId] === cwd ? prev : { ...prev, [sessionId]: cwd }));
  }, []);

  const handleConnectSshConfig = async (cfg: SshConfigHost) => {
    setBannerError(null);
    const tempId = `connecting-${Date.now()}-${Math.random()
      .toString(36)
      .slice(2, 7)}`;

    const initialLogs = [
      `[SSH Config] Loading Host '${cfg.alias}' from ${cfg.config_path}...`,
      `[SSH Config] Target: ${cfg.user ? `${cfg.user}@` : ""}${cfg.hostname}:${cfg.port}`,
    ];
    if (cfg.proxy_command) {
      initialLogs.push(`[ProxyCommand] ${cfg.proxy_command}`);
    }
    if (cfg.identity_file) {
      initialLogs.push(`[IdentityFile] ${cfg.identity_file}`);
    }

    const newTab: WorkspaceTab = {
      id: tempId,
      title: cfg.alias,
      subtitle: cfg.is_cloudflare
        ? `Cloudflare Tunnel • ${cfg.hostname}`
        : `${cfg.user ? `${cfg.user}@` : ""}${cfg.hostname}:${cfg.port}`,
      kind: "ssh",
      address: cfg.hostname,
      port: cfg.port,
      username: cfg.user ?? "root",
      connected: true,
      status: "connecting",
      progressPercent: 45,
      logs: initialLogs,
      errorMsg: null,
    };

    setTabs((prev) => [...prev, newTab]);
    setActiveTabId(tempId);

    try {
      const sessionId = await tauriApi.spawnSshConfigHost(cfg.alias, 110, 32);
      setTabs((prev) =>
        prev.map((t) =>
          t.id === tempId
            ? {
                ...t,
                id: sessionId,
                filesKey: t.filesKey ?? t.id,
                connected: true,
                status: "connected",
                progressPercent: 100,
                logs: [
                  ...(t.logs ?? []),
                  `[SSH Config] Connected to '${cfg.alias}'. Opening terminal...`,
                ],
              }
            : t
        )
      );
      setActiveTabId((curr) => (curr === tempId ? sessionId : curr));
    } catch (err) {
      setTabs((prev) =>
        prev.map((t) =>
          t.id === tempId
            ? {
                ...t,
                connected: false,
                status: "error",
                progressPercent: 100,
                errorMsg: String(err),
              }
            : t
        )
      );
    }
  };

  const startSshConnectionForTab = async (tabId: string, host: HostConfig) => {
    const stepTimer1 = setTimeout(() => {
      setTabs((prev) =>
        prev.map((t) =>
          t.id === tabId && t.status === "connecting"
            ? {
                ...t,
                progressPercent: 48,
                logs: [
                  ...(t.logs ?? []),
                  `[SSH] Negotiating SSH-2.0 key exchange with ${host.address}:${host.port}...`,
                ],
              }
            : t
        )
      );
    }, 220);

    const stepTimer2 = setTimeout(() => {
      setTabs((prev) =>
        prev.map((t) =>
          t.id === tabId && t.status === "connecting"
            ? {
                ...t,
                progressPercent: 76,
                logs: [
                  ...(t.logs ?? []),
                  `[SSH] Authenticating user '${host.username}' (${host.auth_method})...`,
                ],
              }
            : t
        )
      );
    }, 480);

    try {
      const sessionId = await tauriApi.connectSshSession(host.id, 110, 32);
      clearTimeout(stepTimer1);
      clearTimeout(stepTimer2);

      setTabs((prev) =>
        prev.map((t) =>
          t.id === tabId
            ? {
                ...t,
                id: sessionId,
                filesKey: t.filesKey ?? t.id,
                connected: true,
                status: "connected",
                progressPercent: 100,
                logs: [
                  ...(t.logs ?? []),
                  `[SSH] Authenticated successfully. Opening xterm-256color PTY shell...`,
                ],
              }
            : t
        )
      );
      setActiveTabId((curr) => (curr === tabId ? sessionId : curr));

      await refreshVault();
    } catch (err) {
      clearTimeout(stepTimer1);
      clearTimeout(stepTimer2);
      setTabs((prev) =>
        prev.map((t) =>
          t.id === tabId
            ? {
                ...t,
                connected: false,
                status: "error",
                progressPercent: 100,
                errorMsg: String(err),
              }
            : t
        )
      );
    }
  };

  const handleConnectSsh = async (host: HostConfig) => {
    setBannerError(null);
    const tempId = `connecting-${Date.now()}-${Math.random()
      .toString(36)
      .slice(2, 7)}`;

    const newTab: WorkspaceTab = {
      id: tempId,
      title: host.label,
      subtitle: `${host.username}@${host.address}:${host.port}`,
      kind: "ssh",
      hostId: host.id,
      address: host.address,
      port: host.port,
      username: host.username,
      connected: true,
      status: "connecting",
      progressPercent: 20,
      logs: [
        `[SSH] Connecting to ${host.label} (${host.address}:${host.port}) as '${host.username}'...`,
        `[SSH] Establishing TCP socket to ${host.address}:${host.port}...`,
      ],
      errorMsg: null,
    };

    setTabs((prev) => [...prev, newTab]);
    setActiveTabId(tempId);

    await startSshConnectionForTab(tempId, host);
  };

  const handleRetryConnectSsh = async (tab: WorkspaceTab) => {
    const host = hosts.find((h) => h.id === tab.hostId);
    if (!host) {
      const cfg = sshConfigHosts.find((c) => c.alias === tab.title);
      if (cfg) {
        await closeTabById(tab.id);
        await handleConnectSshConfig(cfg);
      }
      return;
    }
    setTabs((prev) =>
      prev.map((t) =>
        t.id === tab.id
          ? {
              ...t,
              status: "connecting",
              progressPercent: 20,
              errorMsg: null,
              logs: [
                `[SSH] Retrying connection to ${host.label} (${host.address}:${host.port})...`,
                `[SSH] Establishing TCP socket to ${host.address}:${host.port}...`,
              ],
            }
          : t
      )
    );
    await startSshConnectionForTab(tab.id, host);
  };

  const handleOpenSftpFromHost = (host: HostConfig) => {
    setSftpTargetHostId(host.id);
    setActiveTabId(null);
    setActiveSection("sftp");
  };

  const closeTabById = async (tabId: string) => {
    const closing = tabs.find((t) => t.id === tabId);
    if (!(await confirmUnsaved([closing?.filesKey ?? tabId]))) return;
    if (!tabId.startsWith("connecting-")) {
      await tauriApi.closeTerminalSession(tabId).catch(() => {});
    }
    setTabCwds((prev) => {
      if (!(tabId in prev)) return prev;
      const { [tabId]: _closed, ...rest } = prev;
      return rest;
    });
    setTabs((prev) => {
      const remaining = prev.filter((t) => t.id !== tabId);
      if (activeTabId === tabId) {
        setActiveTabId(remaining[remaining.length - 1]?.id ?? null);
      }
      return remaining;
    });
  };

  const handleCloseTab = async (tabId: string, e: React.MouseEvent) => {
    e.stopPropagation();
    await closeTabById(tabId);
  };

  const handleRenameTab = (tabId: string, customTitle: string) => {
    setTabs((prev) =>
      prev.map((t) =>
        t.id === tabId
          ? { ...t, customTitle: customTitle || undefined }
          : t
      )
    );
  };

  const handleTabDisconnected = useCallback((sessionId: string) => {
    setTabs((prev) =>
      prev.map((t) =>
        t.id === sessionId
          ? { ...t, connected: false, status: "disconnected" }
          : t
      )
    );
  }, []);

  // --- Vault CRUD Handlers ---
  const handleSaveHost = async (input: HostInput) => {
    const saved = await tauriApi.saveHost(input);
    await refreshVault();
    return saved;
  };

  const handleDeleteHost = async (id: string) => {
    await tauriApi.deleteHost(id);
    await refreshVault();
  };

  const handleSaveGroup = async (payload: {
    id?: string | null;
    name: string;
    icon: string;
    color: string;
  }) => {
    await tauriApi.saveGroup(payload);
    await refreshVault();
  };

  const handleDeleteGroup = async (id: string) => {
    await tauriApi.deleteGroup(id);
    await refreshVault();
  };

  const handleGenerateKey = async (
    label: string,
    algorithm: string,
    comment: string
  ) => {
    await tauriApi.generateSshKey(label, algorithm, comment);
    await refreshVault();
  };

  const handleImportKey = async (
    label: string,
    privateKeyPem: string,
    passphrase?: string | null
  ) => {
    await tauriApi.importSshKey(label, privateKeyPem, passphrase);
    await refreshVault();
  };

  const handleDeleteKey = async (id: string) => {
    await tauriApi.deleteSshKey(id);
    await refreshVault();
  };

  const handleSavePortForward = async (input: {
    id?: string | null;
    label: string;
    host_id: string;
    forward_type: string;
    bind_address: string;
    bind_port: number;
    target_address: string;
    target_port: number;
  }) => {
    await tauriApi.savePortForward(input);
    await refreshVault();
  };

  const handleDeletePortForward = async (id: string) => {
    await tauriApi.deletePortForward(id);
    await refreshVault();
  };

  const handleStartPortForward = async (ruleId: string) => {
    await tauriApi.startPortForward(ruleId);
    const st = await tauriApi.listPortForwardStatuses();
    setForwardStatuses(st);
  };

  const handleStopPortForward = async (ruleId: string) => {
    await tauriApi.stopPortForward(ruleId);
    const st = await tauriApi.listPortForwardStatuses();
    setForwardStatuses(st);
  };

  const handleSaveSnippet = async (payload: {
    id?: string | null;
    label: string;
    command: string;
    category: string;
  }) => {
    await tauriApi.saveSnippet(payload);
    await refreshVault();
  };

  const handleDeleteSnippet = async (id: string) => {
    await tauriApi.deleteSnippet(id);
    await refreshVault();
  };

  const handleRunSnippetInLastTerminal = (command: string) => {
    const targetTab = tabs[tabs.length - 1];
    if (!targetTab) return;
    setActiveTabId(targetTab.id);
    tauriApi
      .writeTerminalSession(targetTab.id, `${command}\n`)
      .catch(() => {});
  };

  const activeTunnelCount = forwardStatuses.filter((s) => s.active).length;

  return (
    <div className="h-screen w-screen overflow-hidden flex flex-col bg-chrome text-fg border border-line-subtle relative">
      {/* Startup loading overlay: same markup & .splash-* classes as index.html,
          so the native splash hands off to React without a visual jump */}
      {!appReady && (
        <div className="splash-screen" style={{ animation: "none" }}>
          <div className="splash-logo">
            <svg width="38" height="38" viewBox="0 0 64 64" fill="none">
              <path
                d="M20 46H46C52.0751 46 57 41.0751 57 35C57 29.3622 52.7556 24.7155 47.2836 24.075C45.3679 16.5646 38.5621 11 30.5 11C20.835 11 13 18.835 13 28.5C13 29.1855 13.0394 29.8617 13.1161 30.526C9.57595 31.9598 7 35.4369 7 39.5C7 44.8647 11.4772 46 20 46Z"
                fill="#D97757"
              />
              <path
                d="M24 27L30 32.5L24 38"
                stroke="#30302e"
                strokeWidth="3.6"
                strokeLinecap="round"
                strokeLinejoin="round"
              />
              <line
                x1="33"
                y1="38"
                x2="41"
                y2="38"
                stroke="#30302e"
                strokeWidth="3.6"
                strokeLinecap="round"
              />
            </svg>
          </div>
          <div className="splash-title">Terminux</div>
          <div className="splash-subtitle">
            Loading encrypted vault &amp; SSH workspace…
          </div>
          <div className="splash-bar-track">
            <div className="splash-bar-fill" />
          </div>
        </div>
      )}

      {unsavedPrompt && (
        <UnsavedChangesDialog
          files={unsavedPrompt.files}
          saving={savingUnsaved}
          onSave={async () => {
            const prompt = unsavedPrompt;
            setSavingUnsaved(true);
            const results = await Promise.all(
              prompt.sessionIds.map(
                (id) => filesPanelsRef.current.get(id)?.saveAll() ?? Promise.resolve(true)
              )
            );
            setSavingUnsaved(false);
            // The user may have cancelled while saving; don't close a newer prompt
            setUnsavedPrompt((cur) => (cur === prompt ? null : cur));
            prompt.resolve(results.every(Boolean));
          }}
          onDiscard={() => {
            setUnsavedPrompt(null);
            unsavedPrompt.resolve(true);
          }}
          onCancel={() => {
            setSavingUnsaved(false);
            setUnsavedPrompt(null);
            unsavedPrompt.resolve(false);
          }}
        />
      )}

      {vaultTransfer && (
        <VaultTransferDialog
          mode={vaultTransfer}
          onImported={refreshVault}
          onClose={() => setVaultTransfer(null)}
        />
      )}

      {projectDialog && (
        <ProjectDialog
          title={projectDialog.title}
          initial={projectDialog.initial}
          onSubmit={handleSubmitProject}
          onClose={() => setProjectDialog(null)}
        />
      )}

      {/* 1. Unified Full-Width Frameless Titlebar + Tab Bar */}
      <TopTabBar
        tabs={tabs}
        activeTabId={activeTabId}
        activeSection={activeSection}
        onSelectVaults={() => {
          setActiveTabId(null);
          if (activeSection === "sftp") {
            setActiveSection("hosts");
          }
        }}
        onSelectSftp={() => {
          setActiveTabId(null);
          setActiveSection("sftp");
        }}
        onSelectTab={(tabId) => setActiveTabId(tabId)}
        onCloseTab={handleCloseTab}
        onRenameTab={handleRenameTab}
        onAddTabToProject={handleAddTabToProject}
        onNewLocalTerminal={() => handleQuickLocalShell()}
        onExportVault={() => setVaultTransfer("export")}
        onImportVault={() => setVaultTransfer("import")}
        onToggleSidebar={() => setSidebarCollapsed((c) => !c)}
        onRequestClose={requestCloseWindow}
      />

      {/* 2. Body: Left Sidebar + Right Main Content */}
      <div className="flex-1 flex overflow-hidden">
        <Sidebar
          activeSection={activeSection}
          onSelectSection={(sec) => {
            setActiveSection(sec);
            setActiveTabId(null);
          }}
          activeTunnelCount={activeTunnelCount}
          appVersion={appVersion}
          updater={updater}
          onInstallUpdate={installUpdate}
          collapsed={activeTabId !== null ? !sidebarCollapsed : sidebarCollapsed}
        />

        <div className="flex-1 flex flex-col h-full overflow-hidden bg-canvas">
          {bannerError && (
            <div className="px-5 py-2 bg-danger/15 border-b border-danger/30 text-xs text-danger-soft flex items-center justify-between">
              <span>{bannerError}</span>
              <button
                onClick={() => setBannerError(null)}
                className="underline cursor-pointer"
              >
                Dismiss
              </button>
            </div>
          )}

          {/* Persistent Multi-Tab Xterm.js & SSH Connection Progress Workspace */}
          <TerminalWorkspace
            tabs={tabs}
            activeTabId={activeTabId}
            snippets={snippets}
            onTabDisconnected={handleTabDisconnected}
            onCloseTabById={closeTabById}
            onRetryConnectSsh={handleRetryConnectSsh}
            onTabCwd={handleTabCwd}
            tabCwds={tabCwds}
            onFilesDirtyChange={handleFilesDirtyChange}
            registerFilesPanel={registerFilesPanel}
          />

          {/* Persistent SFTP Dual-Pane Workspace (stays connected when switching tabs) */}
          <div
            className="flex-1 flex flex-col overflow-hidden"
            style={{
              display:
                activeTabId === null && activeSection === "sftp"
                  ? "flex"
                  : "none",
            }}
          >
            <SftpDualPane
              hosts={[
                ...hosts,
                ...sshConfigHosts.map(
                  (c): HostConfig => ({
                    id: `sshcfg:${c.alias}`,
                    label: `${c.alias} (~/.ssh/config)`,
                    address: c.hostname,
                    port: c.port,
                    username: c.user ?? "root",
                    auth_method: "key",
                    password: null,
                    ssh_key_id: null,
                    jump_host_id: null,
                    group_id: null,
                    tags: c.is_cloudflare
                      ? ["ssh-config", "cloudflare"]
                      : ["ssh-config"],
                    startup_command: null,
                    created_at: "",
                    last_connected_at: null,
                  })
                ),
              ]}
              initialHostId={sftpTargetHostId}
            />
          </div>

          {/* Vault Views when no terminal tab is focused */}
          {activeTabId === null && activeSection !== "sftp" && (
            <main className="flex-1 flex flex-col overflow-hidden">
              {activeSection === "hosts" && (
                <HostsView
                  hosts={hosts}
                  sshConfigHosts={sshConfigHosts}
                  groups={groups}
                  sshKeys={sshKeys}
                  onConnectSsh={handleConnectSsh}
                  onConnectSshConfig={handleConnectSshConfig}
                  onOpenSftp={handleOpenSftpFromHost}
                  onQuickLocalShell={handleQuickLocalShell}
                  onSaveHost={handleSaveHost}
                  onDeleteHost={handleDeleteHost}
                  onSaveGroup={handleSaveGroup}
                  onDeleteGroup={handleDeleteGroup}
                />
              )}

              {activeSection === "projects" && (
                <ProjectsView
                  projects={projects}
                  onOpenProject={handleOpenProject}
                  onNewProject={handleNewProject}
                  onEditProject={handleEditProject}
                  onDeleteProject={handleDeleteProject}
                />
              )}

              {activeSection === "keychain" && (
                <KeychainView
                  keys={sshKeys}
                  onGenerateKey={handleGenerateKey}
                  onImportKey={handleImportKey}
                  onDeleteKey={handleDeleteKey}
                />
              )}

              {activeSection === "port-forwarding" && (
                <PortForwardView
                  rules={portForwards}
                  statuses={forwardStatuses}
                  hosts={hosts}
                  onSaveRule={handleSavePortForward}
                  onDeleteRule={handleDeletePortForward}
                  onStartTunnel={handleStartPortForward}
                  onStopTunnel={handleStopPortForward}
                />
              )}

              {activeSection === "snippets" && (
                <SnippetsView
                  snippets={snippets}
                  onSaveSnippet={handleSaveSnippet}
                  onDeleteSnippet={handleDeleteSnippet}
                  onRunInActiveTerminal={handleRunSnippetInLastTerminal}
                  hasActiveTerminal={tabs.length > 0}
                />
              )}

              {activeSection === "known-hosts" && (
                <div className="flex-1 overflow-y-auto p-6 bg-canvas">
                  <div className="mb-4">
                    <h1 className="text-base font-semibold text-fg flex items-center gap-2">
                      <Fingerprint className="w-4 h-4 text-accent-soft" />
                      Known Hosts
                    </h1>
                    <p className="text-xs text-muted mt-0.5">
                      Verified SSH server public key fingerprints stored in your
                      Terminux Vault.
                    </p>
                  </div>
                  <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-3">
                    {hosts.map((h) => (
                      <div
                        key={h.id}
                        className="rounded-xl bg-surface border border-line p-3.5 flex items-center justify-between"
                      >
                        <div className="flex items-center gap-3 min-w-0">
                          <div className="w-9 h-9 rounded-xl bg-ok/15 border border-ok/30 flex items-center justify-center shrink-0">
                            <ShieldCheck className="w-4 h-4 text-ok-soft" />
                          </div>
                          <div className="min-w-0">
                            <div className="text-xs font-semibold text-fg truncate">
                              {h.address}:{h.port}
                            </div>
                            <div className="text-[11px] text-muted font-mono truncate">
                              ssh-ed25519 ({h.label})
                            </div>
                          </div>
                        </div>
                      </div>
                    ))}
                  </div>
                </div>
              )}

              {activeSection === "logs" && (
                <div className="flex-1 overflow-y-auto p-6 bg-canvas">
                  <div className="mb-4">
                    <h1 className="text-base font-semibold text-fg flex items-center gap-2">
                      <Clock className="w-4 h-4 text-accent-soft" />
                      Connection & Session Logs
                    </h1>
                    <p className="text-xs text-muted mt-0.5">
                      Recent SSH, SFTP, and Local Terminal activity history.
                    </p>
                  </div>
                  <div className="space-y-2">
                    {hosts.map((h) => (
                      <div
                        key={h.id}
                        className="rounded-xl bg-surface border border-line px-4 py-3 flex items-center justify-between text-xs"
                      >
                        <div className="flex items-center gap-3">
                          <Server className="w-4 h-4 text-ubuntu" />
                          <div>
                            <span className="font-semibold text-fg">
                              {h.label}
                            </span>
                            <span className="text-muted ml-2 font-mono">
                              {h.username}@{h.address}:{h.port}
                            </span>
                          </div>
                        </div>
                        <span className="text-[11px] text-muted">
                          {h.last_connected_at
                            ? `Last connected: ${new Date(
                                h.last_connected_at
                              ).toLocaleString()}`
                            : "Ready to connect"}
                        </span>
                      </div>
                    ))}
                  </div>
                </div>
              )}
            </main>
          )}
        </div>
      </div>
    </div>
  );
};

export default App;
