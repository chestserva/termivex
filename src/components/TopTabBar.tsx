import React, { useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  Menu,
  Folder,
  Terminal,
  X,
  Plus,
  Bell,
  Cloud,
  ChevronDown,
  Minus,
  Square,
  Copy,
  Server,
  MoreHorizontal,
  FolderPlus,
  Pencil,
  Download,
  Upload,
} from "lucide-react";
import type { WorkspaceTab } from "../types/models";
import { tauriApi } from "../services/tauriApi";

interface TopTabBarProps {
  tabs: WorkspaceTab[];
  activeTabId: string | null;
  activeSection: string;
  onSelectVaults: () => void;
  onSelectSftp: () => void;
  onSelectTab: (tabId: string) => void;
  onCloseTab: (tabId: string, e: React.MouseEvent) => void;
  onRenameTab: (tabId: string, customTitle: string) => void;
  onAddTabToProject: (tab: WorkspaceTab) => void;
  onNewLocalTerminal: () => void;
  onToggleSidebar: () => void;
  onRequestClose?: () => void;
  onExportVault: () => void;
  onImportVault: () => void;
}

export const TopTabBar: React.FC<TopTabBarProps> = ({
  tabs,
  activeTabId,
  activeSection,
  onSelectVaults,
  onSelectSftp,
  onSelectTab,
  onCloseTab,
  onRenameTab,
  onAddTabToProject,
  onNewLocalTerminal,
  onToggleSidebar,
  onRequestClose,
  onExportVault,
  onImportVault,
}) => {
  // "⋯" tab menu, positioned from the clicked button so it can't be clipped by the tab strip
  const [tabMenu, setTabMenu] = useState<{ tabId: string; x: number; y: number } | null>(null);
  const menuTab = tabMenu ? tabs.find((t) => t.id === tabMenu.tabId) : undefined;
  const [isMaximized, setIsMaximized] = useState(false);
  const [vaultDropdownOpen, setVaultDropdownOpen] = useState(false);
  const dragOriginRef = React.useRef<{ x: number; y: number } | null>(null);

  // Inline tab rename (double-click a tab title)
  const [renamingTabId, setRenamingTabId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const renamingTabIdRef = React.useRef<string | null>(null);

  const startRename = (tab: WorkspaceTab) => {
    renamingTabIdRef.current = tab.id;
    setRenamingTabId(tab.id);
    setRenameDraft(tab.customTitle ?? tab.title);
  };

  const finishRename = (commit: boolean) => {
    const tabId = renamingTabIdRef.current;
    if (!tabId) return;
    renamingTabIdRef.current = null;
    setRenamingTabId(null);
    if (commit) {
      onRenameTab(tabId, renameDraft.trim());
    }
  };

  React.useEffect(() => {
    const win = getCurrentWindow();
    win
      .isMaximized()
      .then(setIsMaximized)
      .catch(() => {});
    const unlistenPromise = win.onResized(async () => {
      try {
        const max = await win.isMaximized();
        setIsMaximized(max);
      } catch {
        // ignore
      }
    });
    return () => {
      unlistenPromise.then((fn) => fn()).catch(() => {});
    };
  }, []);

  const handleMinimize = async () => {
    try {
      await getCurrentWindow().minimize();
    } catch {
      await tauriApi.windowMinimize().catch(() => {});
    }
  };

  const handleToggleMaximize = async () => {
    try {
      const win = getCurrentWindow();
      const currentlyMax = await win.isMaximized();
      if (currentlyMax) {
        await win.unmaximize();
        setIsMaximized(false);
      } else {
        await win.maximize();
        setIsMaximized(true);
      }
    } catch {
      await tauriApi.windowToggleMaximize().catch(() => {});
      setIsMaximized((v) => !v);
    }
  };

  const handleCloseWindow = async () => {
    // App decides (it may ask about unsaved files first)
    if (onRequestClose) {
      onRequestClose();
      return;
    }
    try {
      await getCurrentWindow().close();
    } catch {
      await tauriApi.windowClose().catch(() => {});
    }
  };

  const isInteractiveTarget = (target: EventTarget | null) => {
    if (!(target instanceof HTMLElement)) return false;
    return Boolean(
      target.closest("button") || target.closest("[data-no-drag]")
    );
  };

  const handleHeaderMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0 || isInteractiveTarget(e.target)) {
      dragOriginRef.current = null;
      return;
    }
    if (e.detail === 1) {
      dragOriginRef.current = { x: e.clientX, y: e.clientY };
    } else {
      dragOriginRef.current = null;
    }
  };

  const handleHeaderMouseMove = async (e: React.MouseEvent) => {
    if (!dragOriginRef.current) return;
    if ((e.buttons & 1) === 0) {
      dragOriginRef.current = null;
      return;
    }
    const dx = e.clientX - dragOriginRef.current.x;
    const dy = e.clientY - dragOriginRef.current.y;
    if (Math.hypot(dx, dy) > 3) {
      dragOriginRef.current = null;
      try {
        await getCurrentWindow().startDragging();
      } catch {
        // ignore fallback
      }
    }
  };

  const handleHeaderMouseUp = () => {
    dragOriginRef.current = null;
  };

  const handleHeaderDoubleClick = async (e: React.MouseEvent) => {
    dragOriginRef.current = null;
    if (isInteractiveTarget(e.target)) return;
    e.preventDefault();
    await handleToggleMaximize();
  };

  const isVaultsActive = activeTabId === null && activeSection !== "sftp";
  const isSftpActive = activeTabId === null && activeSection === "sftp";

  return (
    <header
      onMouseDown={handleHeaderMouseDown}
      onMouseMove={handleHeaderMouseMove}
      onMouseUp={handleHeaderMouseUp}
      onDoubleClick={handleHeaderDoubleClick}
      className="h-10.5 bg-chrome border-b border-line-subtle flex items-center justify-between pl-2.5 pr-0 select-none shrink-0 relative z-40"
    >
      {/* Left: Hamburger + Vaults Pill + SFTP Pill + Active Session Tabs */}
      <div className="flex items-center gap-1.5 overflow-visible flex-1 min-w-0 mr-4">
        <button
          onClick={onToggleSidebar}
          className="h-7 w-7 rounded-md flex items-center justify-center text-muted hover:text-fg hover:bg-surface transition cursor-pointer shrink-0"
          title="Toggle Sidebar"
        >
          <Menu className="w-4 h-4" />
        </button>

        {/* Termius-style "Vaults" Selector Pill with Custom Dropdown */}
        <div className="relative shrink-0" data-no-drag>
          <div
            className={`h-7.5 rounded-lg flex items-center text-xs font-medium transition ${
              isVaultsActive
                ? "bg-surface text-fg border border-line shadow-xs"
                : "text-muted hover:text-fg hover:bg-surface border border-transparent"
            }`}
          >
            <button
              onClick={() => {
                setVaultDropdownOpen(false);
                onSelectVaults();
              }}
              className="h-full pl-3 pr-2 flex items-center gap-2 cursor-pointer"
            >
              <Server className="w-3.5 h-3.5 text-muted" />
              <span>Vaults</span>
              <Cloud className="w-3.5 h-3.5 text-ok-soft" />
            </button>
            <div className="w-[1px] h-3.5 bg-raised-2" />
            <button
              onClick={() => setVaultDropdownOpen((v) => !v)}
              className="h-full px-2 flex items-center justify-center text-muted hover:text-fg cursor-pointer"
              title="Switch Vault"
            >
              <ChevronDown className="w-3 h-3" />
            </button>
          </div>

          {vaultDropdownOpen && (
            <div
              onClick={() => setVaultDropdownOpen(false)}
              className="fixed inset-0 z-40"
            />
          )}
          {vaultDropdownOpen && (
            <div className="absolute left-0 top-9 z-50 w-64 rounded-xl bg-canvas border border-line shadow-2xl p-2 text-xs">
              <div className="px-2.5 py-1.5 text-[10px] font-semibold uppercase tracking-wider text-muted">
                Active Vault
              </div>
              <button
                onClick={() => {
                  setVaultDropdownOpen(false);
                  onSelectVaults();
                }}
                className="w-full px-2.5 py-2 rounded-lg bg-surface border border-line-strong flex items-center justify-between text-left cursor-pointer"
              >
                <div className="flex items-center gap-2.5">
                  <div className="w-6 h-6 rounded-md bg-accent text-white font-bold text-[11px] flex items-center justify-center">
                    Q
                  </div>
                  <div>
                    <div className="text-fg font-semibold text-xs">
                      Personal Vault
                    </div>
                    <div className="text-[10px] text-ok-soft">
                      ChaCha20-Poly1305 • ~/.ssh/config synced
                    </div>
                  </div>
                </div>
                <span className="w-2 h-2 rounded-full bg-ok-soft" />
              </button>
              <div className="h-px bg-line-subtle my-1.5 mx-1" />
              <button
                onClick={() => {
                  setVaultDropdownOpen(false);
                  onExportVault();
                }}
                className="w-full px-2.5 py-2 rounded-lg flex items-center gap-2.5 text-soft hover:text-fg hover:bg-surface transition cursor-pointer"
              >
                <Download className="w-3.5 h-3.5 text-accent-soft" />
                Export Vault…
              </button>
              <button
                onClick={() => {
                  setVaultDropdownOpen(false);
                  onImportVault();
                }}
                className="w-full px-2.5 py-2 rounded-lg flex items-center gap-2.5 text-soft hover:text-fg hover:bg-surface transition cursor-pointer"
              >
                <Upload className="w-3.5 h-3.5 text-accent-soft" />
                Import Vault…
              </button>
            </div>
          )}
        </div>

        {/* Termius-style "SFTP" Top Bar Tab */}
        <button
          onClick={onSelectSftp}
          className={`h-7.5 px-3 rounded-lg flex items-center gap-2 text-xs font-medium transition cursor-pointer shrink-0 ${
            isSftpActive
              ? "bg-surface text-fg border border-line shadow-xs"
              : "text-soft hover:text-fg hover:bg-surface border border-transparent"
          }`}
        >
          <Folder className="w-3.5 h-3.5 text-fg fill-fg/80" />
          <span>SFTP</span>
        </button>

        <div className="h-4 w-[1px] bg-line mx-0.5 shrink-0" />

        {/* Open SSH / Local Terminal Session Tabs (double-click title to rename).
            Scrolls sideways when crowded so the window controls never get pushed off. */}
        <div
          className="flex items-center gap-1.5 min-w-0 overflow-x-auto [scrollbar-width:none]"
          onWheel={(e) => {
            if (e.deltaY !== 0) e.currentTarget.scrollLeft += e.deltaY;
          }}
        >
        {tabs.map((tab) => {
          const isSelected = activeTabId === tab.id;
          const isError = tab.status === "error";
          const isRenaming = renamingTabId === tab.id;
          const statusDot =
            tab.status === "connecting"
              ? "bg-warn animate-pulse"
              : tab.status === "disconnected"
              ? "bg-faint"
              : "bg-ok";
          return (
            <div
              key={tab.id}
              data-no-drag
              onClick={() => onSelectTab(tab.id)}
              onDoubleClick={(e) => {
                e.stopPropagation();
                if (!isRenaming) startRename(tab);
              }}
              title={isRenaming ? undefined : "Double-click to rename"}
              className={`group h-7.5 px-3 rounded-lg flex items-center gap-2 text-xs font-medium transition shrink-0 min-w-36 max-w-56 cursor-pointer ${
                isRenaming
                  ? "bg-canvas text-fg border border-accent"
                  : isError
                  ? "bg-danger/15 text-danger-soft border border-danger/40"
                  : isSelected
                  ? "bg-surface text-fg border border-line shadow-xs"
                  : "text-muted hover:text-fg hover:bg-surface border border-transparent"
              }`}
            >
              <button
                onClick={(e) => onCloseTab(tab.id, e)}
                onDoubleClick={(e) => e.stopPropagation()}
                className="p-0.5 rounded hover:bg-black/25 text-current opacity-80 hover:opacity-100 transition cursor-pointer shrink-0"
                title="Close Tab"
              >
                <X className="w-3.5 h-3.5" />
              </button>
              {!isError && (
                <span className={`w-1.5 h-1.5 rounded-full shrink-0 ${statusDot}`} />
              )}
              {tab.kind === "local" && (
                <Terminal className="w-3.5 h-3.5 shrink-0 opacity-80" />
              )}
              {!isRenaming && (
                <button
                  onClick={(e) => {
                    e.stopPropagation();
                    const rect = e.currentTarget.getBoundingClientRect();
                    setTabMenu((curr) =>
                      curr?.tabId === tab.id
                        ? null
                        : { tabId: tab.id, x: rect.left, y: rect.bottom + 6 }
                    );
                  }}
                  onDoubleClick={(e) => e.stopPropagation()}
                  className={`order-last ml-auto p-0.5 rounded hover:bg-raised-2 text-current transition cursor-pointer shrink-0 ${
                    isSelected || tabMenu?.tabId === tab.id
                      ? "opacity-80 hover:opacity-100"
                      : "opacity-0 group-hover:opacity-80"
                  }`}
                  title="Tab menu"
                >
                  <MoreHorizontal className="w-3.5 h-3.5" />
                </button>
              )}
              {isRenaming ? (
                <input
                  autoFocus
                  value={renameDraft}
                  maxLength={60}
                  placeholder={tab.title}
                  onChange={(e) => setRenameDraft(e.target.value)}
                  onFocus={(e) => e.target.select()}
                  onBlur={() => finishRename(true)}
                  onKeyDown={(e) => {
                    e.stopPropagation();
                    if (e.key === "Enter") finishRename(true);
                    else if (e.key === "Escape") finishRename(false);
                  }}
                  onClick={(e) => e.stopPropagation()}
                  onMouseDown={(e) => e.stopPropagation()}
                  className="min-w-0 flex-1 bg-transparent text-[12px] font-medium text-fg placeholder-faint outline-none"
                />
              ) : (
                <span className="truncate text-[12px] font-medium">
                  {tab.customTitle ?? tab.title}
                </span>
              )}
            </div>
          );
        })}
        </div>

        {tabMenu && menuTab && (
          <>
            <div
              data-no-drag
              onClick={() => setTabMenu(null)}
              onContextMenu={(e) => {
                e.preventDefault();
                setTabMenu(null);
              }}
              className="fixed inset-0 z-40"
            />
            <div
              data-no-drag
              style={{ left: tabMenu.x, top: tabMenu.y }}
              className="fixed z-50 w-52 rounded-xl bg-canvas border border-line shadow-2xl p-1.5 text-xs"
            >
              {menuTab.kind === "local" && (
                <button
                  onClick={() => {
                    setTabMenu(null);
                    onAddTabToProject(menuTab);
                  }}
                  className="w-full px-2.5 py-2 rounded-lg flex items-center gap-2.5 text-soft hover:text-fg hover:bg-surface transition cursor-pointer"
                >
                  <FolderPlus className="w-3.5 h-3.5 text-accent-soft" />
                  Add to Project
                </button>
              )}
              <button
                onClick={() => {
                  setTabMenu(null);
                  startRename(menuTab);
                }}
                className="w-full px-2.5 py-2 rounded-lg flex items-center gap-2.5 text-soft hover:text-fg hover:bg-surface transition cursor-pointer"
              >
                <Pencil className="w-3.5 h-3.5 text-muted" />
                Rename tab
                <span className="ml-auto text-[10px] text-faint">
                  Double-click
                </span>
              </button>
              <div className="h-px bg-line-subtle my-1 mx-1" />
              <button
                onClick={(e) => {
                  setTabMenu(null);
                  onCloseTab(menuTab.id, e);
                }}
                className="w-full px-2.5 py-2 rounded-lg flex items-center gap-2.5 text-soft hover:text-danger-soft hover:bg-danger/15 transition cursor-pointer"
              >
                <X className="w-3.5 h-3.5" />
                Close tab
              </button>
            </div>
          </>
        )}

        {/* Quick "+" New Terminal Tab Button */}
        <button
          onClick={onNewLocalTerminal}
          className="h-7 w-7 rounded-lg flex items-center justify-center text-muted hover:text-fg hover:bg-surface transition shrink-0 cursor-pointer"
          title="Open New Local Terminal Tab"
        >
          <Plus className="w-4 h-4" />
        </button>
      </div>

      {/* Right: Notification Bell & Custom Frameless Window Controls */}
      <div className="flex items-center h-full shrink-0">
        <button
          onClick={onSelectVaults}
          className="h-full px-3 flex items-center justify-center text-muted hover:text-fg hover:bg-surface transition cursor-pointer"
          title="Notifications"
        >
          <Bell className="w-3.5 h-3.5" />
        </button>

        <button
          onClick={handleMinimize}
          className="h-full w-11 flex items-center justify-center text-muted hover:text-fg hover:bg-surface transition cursor-pointer"
          title="Minimize"
        >
          <Minus className="w-3.5 h-3.5" />
        </button>

        <button
          onClick={handleToggleMaximize}
          className="h-full w-11 flex items-center justify-center text-muted hover:text-fg hover:bg-surface transition cursor-pointer"
          title={isMaximized ? "Restore" : "Maximize"}
        >
          {isMaximized ? (
            <Copy className="w-3 h-3" />
          ) : (
            <Square className="w-3 h-3" />
          )}
        </button>

        <button
          onClick={handleCloseWindow}
          className="h-full w-11 flex items-center justify-center text-muted hover:bg-danger-strong hover:text-white transition cursor-pointer"
          title="Close Terminux"
        >
          <X className="w-4 h-4" />
        </button>
      </div>
    </header>
  );
};
