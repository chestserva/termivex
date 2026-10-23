import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  FolderSync,
  Folder,
  FolderOpen,
  File,
  ArrowUp,
  RefreshCw,
  Upload,
  Download,
  FolderPlus,
  Trash2,
  Server,
  HardDrive,
  CheckCircle2,
  AlertCircle,
  ChevronDown,
  Check,
  Search,
  GripVertical,
  ArrowLeftRight,
  Edit3,
  Copy,
} from "lucide-react";
import { tauriApi } from "../services/tauriApi";
import type { HostConfig, SftpEntry } from "../types/models";

interface SftpDualPaneProps {
  hosts: HostConfig[];
  initialHostId?: string | null;
}

function formatBytes(bytes: number): string {
  if (bytes === 0) return "0 B";
  const k = 1024;
  const sizes = ["B", "KB", "MB", "GB", "TB"];
  const i = Math.floor(Math.log(bytes) / Math.log(k));
  return `${parseFloat((bytes / Math.pow(k, i)).toFixed(1))} ${sizes[i]}`;
}

const UbuntuBadgeSmall: React.FC = () => (
  <svg
    viewBox="0 0 24 24"
    fill="none"
    xmlns="http://www.w3.org/2000/svg"
    className="w-4 h-4"
  >
    <circle
      cx="12"
      cy="12"
      r="6.1"
      stroke="white"
      strokeWidth="2.1"
      strokeDasharray="9.2 3.6"
    />
    <circle cx="19.3" cy="12" r="2.1" fill="white" />
    <circle cx="8.3" cy="5.7" r="2.1" fill="white" />
    <circle cx="8.3" cy="18.3" r="2.1" fill="white" />
  </svg>
);

interface DragPayload {
  side: "local" | "remote";
  entry: SftpEntry;
}

interface ContextMenuState {
  x: number;
  y: number;
  side: "local" | "remote";
  entry: SftpEntry | null;
}

export const SftpDualPane: React.FC<SftpDualPaneProps> = ({
  hosts,
  initialHostId,
}) => {
  // Local Pane State
  const [localPath, setLocalPath] = useState<string>("");
  const [selectedLocalDir, setSelectedLocalDir] = useState<string | null>(null);
  const [localEntries, setLocalEntries] = useState<SftpEntry[]>([]);
  const [localLoading, setLocalLoading] = useState(false);

  // Remote SFTP Pane State
  const [selectedHostId, setSelectedHostId] = useState<string>(
    initialHostId || hosts[0]?.id || ""
  );
  const [hostDropdownOpen, setHostDropdownOpen] = useState(false);
  const [hostSearch, setHostSearch] = useState("");
  const [sftpId, setSftpId] = useState<string | null>(null);
  const [remotePath, setRemotePath] = useState<string>("/");
  const [selectedRemoteDir, setSelectedRemoteDir] = useState<string | null>(
    null
  );
  const [remoteEntries, setRemoteEntries] = useState<SftpEntry[]>([]);
  const [remoteLoading, setRemoteLoading] = useState(false);

  // Drag & Drop State (Bi-directional Local <-> Remote via Pointer & HTML5)
  const [draggingItem, setDraggingItem] = useState<DragPayload | null>(null);
  const [dragCursor, setDragCursor] = useState<{ x: number; y: number } | null>(
    null
  );
  const [dragOverSide, setDragOverSide] = useState<"local" | "remote" | null>(
    null
  );
  const [dragOverFolderPath, setDragOverFolderPath] = useState<string | null>(
    null
  );
  const pointerPendingRef = useRef<{
    side: "local" | "remote";
    entry: SftpEntry;
    startX: number;
    startY: number;
  } | null>(null);

  // Custom SFTP Right-Click Context Menu State
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null);

  // Modals for New Folder & Rename (supports both Local & Remote)
  const [newFolderSide, setNewFolderSide] = useState<"local" | "remote" | null>(
    null
  );
  const [newFolderName, setNewFolderName] = useState("");

  const [renameTarget, setRenameTarget] = useState<{
    side: "local" | "remote";
    entry: SftpEntry;
  } | null>(null);
  const [renameValue, setRenameValue] = useState("");

  // Highlight recently downloaded/uploaded item
  const [highlightedPath, setHighlightedPath] = useState<string | null>(null);
  const rowRefs = useRef<Map<string, HTMLDivElement>>(new Map());

  // Status & Notification
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  const selectedHost = useMemo(
    () => hosts.find((h) => h.id === selectedHostId) ?? null,
    [hosts, selectedHostId]
  );

  const filteredHosts = useMemo(() => {
    const q = hostSearch.trim().toLowerCase();
    if (!q) return hosts;
    return hosts.filter(
      (h) =>
        h.label.toLowerCase().includes(q) ||
        h.address.toLowerCase().includes(q) ||
        h.username.toLowerCase().includes(q)
    );
  }, [hosts, hostSearch]);

  const activeLocalDownloadDir = selectedLocalDir || localPath;
  const activeRemoteUploadDir = selectedRemoteDir || remotePath;

  const loadLocalDirectory = async (
    targetPath?: string | null,
    keepSelectedSubdir = false
  ) => {
    setLocalLoading(true);
    try {
      const res = await tauriApi.listLocalDir(targetPath);
      setLocalPath(res.current_path);
      setLocalEntries(res.entries);
      if (!keepSelectedSubdir) {
        setSelectedLocalDir(null);
      }
    } catch (err) {
      setErrorMessage(`Local FS Error: ${String(err)}`);
    } finally {
      setLocalLoading(false);
    }
  };

  const loadRemoteDirectory = async (
    activeSftpId: string,
    targetPath: string,
    keepSelectedSubdir = false
  ) => {
    setRemoteLoading(true);
    try {
      const res = await tauriApi.listRemoteDir(activeSftpId, targetPath);
      setRemotePath(res.current_path);
      setRemoteEntries(res.entries);
      if (!keepSelectedSubdir) {
        setSelectedRemoteDir(null);
      }
    } catch (err) {
      setErrorMessage(`Remote SFTP Error: ${String(err)}`);
    } finally {
      setRemoteLoading(false);
    }
  };

  useEffect(() => {
    loadLocalDirectory(null);
  }, []);

  useEffect(() => {
    if (initialHostId && initialHostId !== selectedHostId) {
      setSelectedHostId(initialHostId);
      handleConnectHost(initialHostId);
    }
  }, [initialHostId]);

  // Close custom context menu on click or Escape
  useEffect(() => {
    const closeMenu = () => setContextMenu(null);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setContextMenu(null);
    };
    window.addEventListener("click", closeMenu);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("click", closeMenu);
      window.removeEventListener("keydown", onKey);
    };
  }, []);

  const scrollToHighlighted = (pathKey: string) => {
    setHighlightedPath(pathKey);
    setTimeout(() => {
      const el = rowRefs.current.get(pathKey);
      if (el) {
        el.scrollIntoView({ behavior: "smooth", block: "center" });
      }
    }, 120);
    setTimeout(() => {
      setHighlightedPath((curr) => (curr === pathKey ? null : curr));
    }, 4500);
  };

  const handleConnectHost = async (hostIdToConnect?: string) => {
    const targetId = hostIdToConnect ?? selectedHostId;
    if (!targetId) return;

    setRemoteLoading(true);
    setErrorMessage(null);
    setStatusMessage("Opening encrypted SFTP session...");

    try {
      if (sftpId) {
        await tauriApi.closeSftp(sftpId).catch(() => {});
      }
      const res = await tauriApi.connectSftp(targetId);
      setSftpId(res.sftp_id);
      await loadRemoteDirectory(res.sftp_id, res.remote_home);
      setStatusMessage(`Connected to SFTP (${res.remote_home})`);
    } catch (err) {
      setSftpId(null);
      setRemoteEntries([]);
      setErrorMessage(`Failed to connect SFTP: ${String(err)}`);
      setStatusMessage(null);
    } finally {
      setRemoteLoading(false);
    }
  };

  const navigateLocalUp = () => {
    if (!localPath) return;
    const normalized = localPath.replace(/\\/g, "/");
    const lastSlash = normalized.lastIndexOf("/");
    if (lastSlash > 0) {
      const parent = localPath.slice(0, lastSlash);
      loadLocalDirectory(parent.endsWith(":") ? `${parent}\\` : parent);
    }
  };

  const navigateRemoteUp = () => {
    if (!sftpId || !remotePath || remotePath === "/") return;
    const lastSlash = remotePath.lastIndexOf("/");
    const parent = lastSlash <= 0 ? "/" : remotePath.slice(0, lastSlash);
    loadRemoteDirectory(sftpId, parent);
  };

  const handleUploadFile = async (
    entry: SftpEntry,
    customTargetRemoteDir?: string
  ) => {
    if (!sftpId) {
      setErrorMessage("Please connect to an SFTP server first.");
      return;
    }
    if (entry.is_dir) {
      setErrorMessage("Please select a file inside the folder to upload.");
      return;
    }
    setErrorMessage(null);
    const destDir =
      customTargetRemoteDir || activeRemoteUploadDir || remotePath;
    const targetRemote = destDir.endsWith("/")
      ? `${destDir}${entry.name}`
      : `${destDir}/${entry.name}`;
    setStatusMessage(`Uploading ${entry.name} → ${targetRemote}...`);

    try {
      await tauriApi.sftpUploadFile(sftpId, entry.path, targetRemote);
      setStatusMessage(`✓ Uploaded ${entry.name} to ${targetRemote}`);
      await loadRemoteDirectory(sftpId, destDir, true);
      scrollToHighlighted(targetRemote);
    } catch (err) {
      setErrorMessage(`Failed to upload ${entry.name}: ${String(err)}`);
    }
  };

  const handleDownloadFile = async (
    entry: SftpEntry,
    customTargetLocalDir?: string
  ) => {
    if (!sftpId || entry.is_dir) return;
    setErrorMessage(null);
    const destDir = customTargetLocalDir || activeLocalDownloadDir || localPath;
    const sep = destDir.includes("\\") ? "\\" : "/";
    const targetLocal = destDir.endsWith(sep)
      ? `${destDir}${entry.name}`
      : `${destDir}${sep}${entry.name}`;
    setStatusMessage(`Downloading ${entry.name} → ${targetLocal}...`);

    try {
      await tauriApi.sftpDownloadFile(sftpId, entry.path, targetLocal);
      setStatusMessage(`✓ Saved to: ${targetLocal}`);
      await loadLocalDirectory(destDir);
      scrollToHighlighted(targetLocal);
    } catch (err) {
      setErrorMessage(`Failed to download ${entry.name}: ${String(err)}`);
    }
  };

  const handleDeleteLocalEntry = async (entry: SftpEntry) => {
    setErrorMessage(null);
    try {
      await tauriApi.localDeleteEntry(entry.path, entry.is_dir);
      setStatusMessage(`✓ Deleted from Local: ${entry.name}`);
      if (selectedLocalDir === entry.path) {
        setSelectedLocalDir(null);
      }
      await loadLocalDirectory(localPath, true);
    } catch (err) {
      setErrorMessage(`Failed to delete ${entry.name}: ${String(err)}`);
    }
  };

  const handleDeleteRemoteEntry = async (entry: SftpEntry) => {
    if (!sftpId) return;
    setErrorMessage(null);
    try {
      await tauriApi.sftpDeleteEntry(sftpId, entry.path, entry.is_dir);
      setStatusMessage(`✓ Deleted from Remote: ${entry.name}`);
      if (selectedRemoteDir === entry.path) {
        setSelectedRemoteDir(null);
      }
      await loadRemoteDirectory(sftpId, remotePath, true);
    } catch (err) {
      setErrorMessage(`Failed to delete ${entry.name}: ${String(err)}`);
    }
  };

  const handleCreateFolderSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = newFolderName.trim();
    if (!trimmed || !newFolderSide) return;
    setErrorMessage(null);

    try {
      if (newFolderSide === "local") {
        const sep = localPath.includes("\\") ? "\\" : "/";
        const target = localPath.endsWith(sep)
          ? `${localPath}${trimmed}`
          : `${localPath}${sep}${trimmed}`;
        await tauriApi.localCreateDir(target);
        setNewFolderName("");
        setNewFolderSide(null);
        await loadLocalDirectory(localPath, true);
        setStatusMessage(`✓ Created local folder '${trimmed}'.`);
      } else if (newFolderSide === "remote" && sftpId) {
        const target = remotePath.endsWith("/")
          ? `${remotePath}${trimmed}`
          : `${remotePath}/${trimmed}`;
        await tauriApi.sftpCreateDir(sftpId, target);
        setNewFolderName("");
        setNewFolderSide(null);
        await loadRemoteDirectory(sftpId, remotePath, true);
        setStatusMessage(`✓ Created remote folder '${trimmed}'.`);
      }
    } catch (err) {
      setErrorMessage(`Failed to create folder: ${String(err)}`);
    }
  };

  const handleRenameSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!renameTarget || !renameValue.trim()) return;
    const newName = renameValue.trim();
    const { side, entry } = renameTarget;
    setErrorMessage(null);

    try {
      if (side === "local") {
        const sep = entry.path.includes("\\") ? "\\" : "/";
        const lastIdx = entry.path.lastIndexOf(sep);
        const parentDir =
          lastIdx > 0 ? entry.path.slice(0, lastIdx) : localPath;
        const newPath = parentDir.endsWith(sep)
          ? `${parentDir}${newName}`
          : `${parentDir}${sep}${newName}`;
        await tauriApi.localRenameEntry(entry.path, newPath);
        setRenameTarget(null);
        await loadLocalDirectory(localPath, true);
        setStatusMessage(`✓ Renamed to '${newName}'`);
      } else if (side === "remote" && sftpId) {
        const lastIdx = entry.path.lastIndexOf("/");
        const parentDir =
          lastIdx > 0 ? entry.path.slice(0, lastIdx) : remotePath;
        const newPath = parentDir.endsWith("/")
          ? `${parentDir}${newName}`
          : `${parentDir}/${newName}`;
        await tauriApi.sftpRenameEntry(sftpId, entry.path, newPath);
        setRenameTarget(null);
        await loadRemoteDirectory(sftpId, remotePath, true);
        setStatusMessage(`✓ Renamed to '${newName}'`);
      }
    } catch (err) {
      setErrorMessage(`Failed to rename: ${String(err)}`);
    }
  };

  // --- Right-Click Context Menu Trigger ---
  const openContextMenu = (
    e: React.MouseEvent,
    side: "local" | "remote",
    entry: SftpEntry | null
  ) => {
    e.preventDefault();
    e.stopPropagation();
    const menuWidth = 220;
    const menuHeight = 250;
    const x = Math.min(e.clientX, window.innerWidth - menuWidth - 12);
    const y = Math.min(e.clientY, window.innerHeight - menuHeight - 12);
    setContextMenu({ x, y, side, entry });
  };

  // --- Drag & Drop Handlers (Pointer + HTML5) ---
  const startPointerDrag = (
    e: React.MouseEvent,
    side: "local" | "remote",
    entry: SftpEntry
  ) => {
    if (e.button !== 0 || entry.is_dir || !sftpId) return;
    if ((e.target as HTMLElement)?.closest("button")) return;
    pointerPendingRef.current = {
      side,
      entry,
      startX: e.clientX,
      startY: e.clientY,
    };
  };

  useEffect(() => {
    const onMouseMove = (e: MouseEvent) => {
      if (pointerPendingRef.current && !draggingItem) {
        const dx = e.clientX - pointerPendingRef.current.startX;
        const dy = e.clientY - pointerPendingRef.current.startY;
        if (Math.hypot(dx, dy) > 5) {
          setDraggingItem({
            side: pointerPendingRef.current.side,
            entry: pointerPendingRef.current.entry,
          });
          setDragCursor({ x: e.clientX, y: e.clientY });
        }
      } else if (draggingItem) {
        setDragCursor({ x: e.clientX, y: e.clientY });
      }
    };

    const onMouseUp = () => {
      pointerPendingRef.current = null;
      if (draggingItem) {
        const item = draggingItem.entry;
        const fromSide = draggingItem.side;
        const targetSide = dragOverSide;
        const targetFolder = dragOverFolderPath ?? undefined;

        setDraggingItem(null);
        setDragCursor(null);
        setDragOverSide(null);
        setDragOverFolderPath(null);

        if (fromSide === "local" && targetSide === "remote") {
          handleUploadFile(item, targetFolder);
        } else if (fromSide === "remote" && targetSide === "local") {
          handleDownloadFile(item, targetFolder);
        }
      }
    };

    window.addEventListener("mousemove", onMouseMove);
    window.addEventListener("mouseup", onMouseUp);
    return () => {
      window.removeEventListener("mousemove", onMouseMove);
      window.removeEventListener("mouseup", onMouseUp);
    };
  });

  const onDragStartItem = (
    e: React.DragEvent,
    side: "local" | "remote",
    entry: SftpEntry
  ) => {
    if (entry.is_dir) {
      e.preventDefault();
      return;
    }
    setDraggingItem({ side, entry });
    e.dataTransfer.effectAllowed = "copy";
    e.dataTransfer.setData(
      "text/plain",
      JSON.stringify({ side, path: entry.path, name: entry.name })
    );
  };

  const onDragEndItem = () => {
    setDraggingItem(null);
    setDragCursor(null);
    setDragOverSide(null);
    setDragOverFolderPath(null);
  };

  const handleDropOnLocalPane = async (
    e: React.DragEvent,
    targetFolder?: string
  ) => {
    e.preventDefault();
    e.stopPropagation();
    setDragOverSide(null);
    setDragOverFolderPath(null);

    if (draggingItem && draggingItem.side === "remote") {
      const item = draggingItem.entry;
      setDraggingItem(null);
      setDragCursor(null);
      await handleDownloadFile(item, targetFolder);
    }
  };

  const handleDropOnRemotePane = async (
    e: React.DragEvent,
    targetFolder?: string
  ) => {
    e.preventDefault();
    e.stopPropagation();
    setDragOverSide(null);
    setDragOverFolderPath(null);

    if (draggingItem && draggingItem.side === "local") {
      const item = draggingItem.entry;
      setDraggingItem(null);
      setDragCursor(null);
      await handleUploadFile(item, targetFolder);
    }
  };

  return (
    <div className="flex-1 flex flex-col h-full overflow-hidden bg-chrome relative">
      {/* Header & Custom Termius Dark Host Selector */}
      <div className="px-6 py-3 border-b border-line-subtle bg-canvas flex flex-wrap items-center justify-between gap-4">
        <div className="flex items-center gap-2.5">
          <div className="w-8 h-8 rounded-lg bg-warn/15 border border-warn/30 flex items-center justify-center">
            <FolderSync className="w-4 h-4 text-warn-soft" />
          </div>
          <div>
            <h1 className="text-sm font-semibold text-fg flex items-center gap-2">
              <span>Dual-Pane SFTP File Manager</span>
              <span className="px-2 py-0.5 rounded-full bg-surface border border-line text-[10px] text-muted font-normal inline-flex items-center gap-1">
                <ArrowLeftRight className="w-2.5 h-2.5 text-accent-soft" />
                Bi-Directional Drag &amp; Drop
              </span>
            </h1>
            <p className="text-[11px] text-muted">
              Right-click any file or folder to Upload, Download, Rename,
              Delete, or Refresh.
            </p>
          </div>
        </div>

        {/* Custom Sleek Termius Host Selector Dropdown */}
        <div className="flex items-center gap-2.5">
          <div className="relative">
            <button
              type="button"
              onClick={() => setHostDropdownOpen((v) => !v)}
              className="h-9 pl-2.5 pr-3 rounded-xl bg-surface hover:bg-raised border border-line hover:border-line-strong text-xs text-fg flex items-center justify-between gap-3 min-w-72 transition cursor-pointer shadow-xs"
            >
              {selectedHost ? (
                <div className="flex items-center gap-2.5 min-w-0">
                  <div className="w-6 h-6 rounded-lg bg-ubuntu flex items-center justify-center shrink-0">
                    <UbuntuBadgeSmall />
                  </div>
                  <div className="truncate text-left">
                    <span className="font-semibold text-fg">
                      {selectedHost.label}
                    </span>
                    <span className="text-muted ml-1.5 font-mono text-[11px]">
                      ({selectedHost.username}@{selectedHost.address}:
                      {selectedHost.port})
                    </span>
                  </div>
                </div>
              ) : (
                <span className="text-muted">
                  Select Target SSH Host...
                </span>
              )}
              <ChevronDown
                className={`w-4 h-4 text-muted shrink-0 transition-transform ${
                  hostDropdownOpen ? "rotate-180 text-fg" : ""
                }`}
              />
            </button>

            {hostDropdownOpen && (
              <div
                onClick={() => setHostDropdownOpen(false)}
                className="fixed inset-0 z-40"
              />
            )}

            {hostDropdownOpen && (
              <div className="absolute right-0 top-10.5 z-50 w-88 rounded-2xl bg-canvas border border-line shadow-2xl overflow-hidden animate-fade-in">
                <div className="p-2.5 border-b border-line bg-canvas">
                  <div className="flex items-center gap-2 px-2.5 py-1.5 rounded-lg bg-chrome border border-line">
                    <Search className="w-3.5 h-3.5 text-muted" />
                    <input
                      type="text"
                      value={hostSearch}
                      onChange={(e) => setHostSearch(e.target.value)}
                      placeholder="Find an SSH host..."
                      className="flex-1 bg-transparent text-xs text-fg placeholder-faint focus:outline-none"
                      autoFocus
                    />
                  </div>
                </div>

                <div className="max-h-68 overflow-y-auto p-1.5 space-y-1">
                  {filteredHosts.length === 0 ? (
                    <div className="py-6 text-center text-xs text-muted">
                      No matching SSH hosts found.
                    </div>
                  ) : (
                    filteredHosts.map((h) => {
                      const isSelected = h.id === selectedHostId;
                      return (
                        <button
                          key={h.id}
                          type="button"
                          onClick={() => {
                            setSelectedHostId(h.id);
                            setHostDropdownOpen(false);
                            handleConnectHost(h.id);
                          }}
                          className={`w-full px-3 py-2 rounded-xl flex items-center justify-between gap-2.5 text-left transition cursor-pointer ${
                            isSelected
                              ? "bg-raised text-fg border border-line-strong"
                              : "hover:bg-surface text-fg border border-transparent"
                          }`}
                        >
                          <div className="flex items-center gap-2.5 min-w-0">
                            <div className="w-7 h-7 rounded-lg bg-ubuntu flex items-center justify-center shrink-0">
                              <UbuntuBadgeSmall />
                            </div>
                            <div className="min-w-0">
                              <div className="text-xs font-semibold text-fg truncate">
                                {h.label}
                              </div>
                              <div className="text-[11px] text-muted font-mono truncate">
                                {h.username}@{h.address}:{h.port}
                              </div>
                            </div>
                          </div>
                          {isSelected && (
                            <Check className="w-4 h-4 text-ok-soft shrink-0" />
                          )}
                        </button>
                      );
                    })
                  )}
                </div>
              </div>
            )}
          </div>

          <button
            onClick={() => handleConnectHost()}
            disabled={!selectedHostId || remoteLoading}
            className="h-9 px-4 rounded-xl bg-accent-strong hover:bg-accent disabled:opacity-50 text-white text-xs font-semibold flex items-center gap-1.5 transition cursor-pointer shadow-xs"
          >
            <Server className="w-3.5 h-3.5" />
            {sftpId ? "Reconnect SFTP" : "Connect SFTP"}
          </button>
        </div>
      </div>

      {/* Status / Error Banner */}
      {(statusMessage || errorMessage) && (
        <div
          className={`px-6 py-2 border-b text-xs flex items-center justify-between ${
            errorMessage
              ? "bg-danger/15 border-danger/30 text-danger-soft"
              : "bg-ok/15 border-ok/30 text-ok-soft"
          }`}
        >
          <div className="flex items-center gap-2 font-medium">
            {errorMessage ? (
              <AlertCircle className="w-4 h-4 shrink-0 text-danger-soft" />
            ) : (
              <CheckCircle2 className="w-4 h-4 shrink-0 text-ok-soft" />
            )}
            <span>{errorMessage || statusMessage}</span>
          </div>
          <button
            onClick={() => {
              setErrorMessage(null);
              setStatusMessage(null);
            }}
            className="text-[11px] underline opacity-80 hover:opacity-100 cursor-pointer"
          >
            Dismiss
          </button>
        </div>
      )}

      {/* Dual-Pane Split Workspace */}
      <div className="flex-1 grid grid-cols-1 lg:grid-cols-2 divide-y lg:divide-y-0 lg:divide-x divide-line-subtle overflow-hidden">
        {/* LEFT PANE: LOCAL FILESYSTEM */}
        <div
          onContextMenu={(e) => openContextMenu(e, "local", null)}
          onMouseEnter={() => {
            if (draggingItem?.side === "remote") {
              setDragOverSide("local");
            }
          }}
          onMouseLeave={() => {
            if (dragOverSide === "local") {
              setDragOverSide(null);
              setDragOverFolderPath(null);
            }
          }}
          onDragOver={(e) => {
            if (draggingItem?.side === "remote") {
              e.preventDefault();
              e.dataTransfer.dropEffect = "copy";
              setDragOverSide("local");
            }
          }}
          onDragLeave={(e) => {
            if (e.currentTarget === e.target) {
              setDragOverSide(null);
            }
          }}
          onDrop={(e) => handleDropOnLocalPane(e)}
          className={`flex flex-col h-full overflow-hidden transition-colors relative ${
            dragOverSide === "local"
              ? "bg-ok/5 ring-2 ring-inset ring-ok/60"
              : ""
          }`}
        >
          <div className="p-3 bg-canvas border-b border-line-subtle space-y-2">
            <div className="flex items-center gap-2">
              <HardDrive className="w-4 h-4 text-accent-soft shrink-0" />
              <span className="text-xs font-semibold text-fg shrink-0">
                Local
              </span>
              <button
                onClick={navigateLocalUp}
                className="p-1.5 rounded-lg bg-surface hover:bg-raised text-soft transition cursor-pointer"
                title="Up 1 Level"
              >
                <ArrowUp className="w-3.5 h-3.5" />
              </button>
              <input
                type="text"
                value={localPath}
                onChange={(e) => setLocalPath(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") loadLocalDirectory(localPath);
                }}
                className="flex-1 px-2.5 py-1 rounded-lg bg-chrome border border-line text-xs font-mono text-fg focus:outline-none focus:border-accent"
              />
              <button
                onClick={() => {
                  setNewFolderName("");
                  setNewFolderSide("local");
                }}
                className="p-1.5 rounded-lg bg-surface hover:bg-raised text-soft transition cursor-pointer"
                title="New Folder"
              >
                <FolderPlus className="w-3.5 h-3.5" />
              </button>
              <button
                onClick={() => loadLocalDirectory(localPath, true)}
                className="p-1.5 rounded-lg bg-surface hover:bg-raised text-soft transition cursor-pointer"
                title="Refresh"
              >
                <RefreshCw
                  className={`w-3.5 h-3.5 ${
                    localLoading ? "animate-spin" : ""
                  }`}
                />
              </button>
            </div>

            {/* Active Target Download Folder Indicator Bar */}
            <div className="flex items-center justify-between gap-2 px-2.5 py-1 rounded-lg bg-chrome border border-line text-[11px]">
              <div className="flex items-center gap-1.5 min-w-0">
                <FolderOpen className="w-3.5 h-3.5 text-ok-soft shrink-0" />
                <span className="text-muted shrink-0">
                  Download Target:
                </span>
                <span className="font-mono text-ok-soft truncate font-medium">
                  {activeLocalDownloadDir}
                </span>
              </div>
              {selectedLocalDir && (
                <button
                  onClick={() => setSelectedLocalDir(null)}
                  className="text-[10px] px-1.5 py-0.5 rounded bg-surface hover:bg-raised-2 text-soft shrink-0 cursor-pointer"
                  title="Reset to current directory"
                >
                  Reset
                </button>
              )}
            </div>
          </div>

          <div className="flex-1 overflow-y-auto divide-y divide-line-subtle">
            {localEntries.map((entry) => {
              const isSelectedFolder =
                entry.is_dir && selectedLocalDir === entry.path;
              const isDropTargetFolder =
                entry.is_dir && dragOverFolderPath === entry.path;
              const isHighlighted = highlightedPath === entry.path;

              return (
                <div
                  key={entry.path}
                  ref={(el) => {
                    if (el) rowRefs.current.set(entry.path, el);
                    else rowRefs.current.delete(entry.path);
                  }}
                  onContextMenu={(e) => openContextMenu(e, "local", entry)}
                  onMouseDown={(e) => startPointerDrag(e, "local", entry)}
                  onMouseEnter={() => {
                    if (draggingItem?.side === "remote") {
                      setDragOverSide("local");
                      if (entry.is_dir) {
                        setDragOverFolderPath(entry.path);
                      } else {
                        setDragOverFolderPath(null);
                      }
                    }
                  }}
                  onMouseLeave={() => {
                    if (dragOverFolderPath === entry.path) {
                      setDragOverFolderPath(null);
                    }
                  }}
                  draggable={!entry.is_dir && Boolean(sftpId)}
                  onDragStart={(e) => onDragStartItem(e, "local", entry)}
                  onDragEnd={onDragEndItem}
                  onDragOver={(e) => {
                    if (draggingItem?.side === "remote" && entry.is_dir) {
                      e.preventDefault();
                      e.stopPropagation();
                      e.dataTransfer.dropEffect = "copy";
                      setDragOverFolderPath(entry.path);
                    }
                  }}
                  onDragLeave={() => {
                    if (dragOverFolderPath === entry.path) {
                      setDragOverFolderPath(null);
                    }
                  }}
                  onDrop={(e) => {
                    if (entry.is_dir) {
                      handleDropOnLocalPane(e, entry.path);
                    }
                  }}
                  onClick={() => {
                    if (entry.is_dir) {
                      setSelectedLocalDir((prev) =>
                        prev === entry.path ? null : entry.path
                      );
                    }
                  }}
                  onDoubleClick={() => {
                    if (entry.is_dir) {
                      loadLocalDirectory(entry.path);
                    }
                  }}
                  className={`px-4 py-2 flex items-center justify-between gap-2 text-xs transition select-none ${
                    isHighlighted
                      ? "bg-ok/20 border-l-2 border-l-ok-soft"
                      : isDropTargetFolder
                      ? "bg-ok/25 ring-1 ring-inset ring-ok-soft"
                      : isSelectedFolder
                      ? "bg-surface border-l-2 border-l-accent-soft"
                      : "hover:bg-canvas"
                  } ${
                    !entry.is_dir && sftpId
                      ? "cursor-grab active:cursor-grabbing"
                      : "cursor-pointer"
                  }`}
                >
                  <div className="flex items-center gap-2.5 min-w-0">
                    {!entry.is_dir && sftpId && (
                      <GripVertical className="w-3.5 h-3.5 text-faint shrink-0" />
                    )}
                    {entry.is_dir ? (
                      <Folder
                        className={`w-4 h-4 shrink-0 ${
                          isSelectedFolder
                            ? "text-ok-soft fill-ok-soft/20"
                            : "text-accent-soft"
                        }`}
                      />
                    ) : (
                      <File className="w-4 h-4 text-muted shrink-0" />
                    )}
                    <span
                      className={`truncate text-left ${
                        entry.is_dir
                          ? "text-fg font-medium"
                          : "text-soft"
                      }`}
                    >
                      {entry.name}
                    </span>
                    {isSelectedFolder && (
                      <span className="px-1.5 py-0.2 rounded bg-ok/20 border border-ok/40 text-ok-soft text-[10px] font-medium shrink-0">
                        ✓ Download Target
                      </span>
                    )}
                    {isHighlighted && (
                      <span className="px-1.5 py-0.2 rounded bg-ok/25 border border-ok-soft/50 text-ok-soft text-[10px] font-semibold shrink-0">
                        ✓ Downloaded
                      </span>
                    )}
                  </div>

                  <div
                    onClick={(e) => e.stopPropagation()}
                    className="flex items-center gap-2 shrink-0"
                  >
                    {entry.is_dir ? (
                      <button
                        onClick={() => loadLocalDirectory(entry.path)}
                        className="px-2 py-0.5 rounded bg-surface hover:bg-raised-2 text-muted hover:text-fg text-[10px] font-medium transition cursor-pointer"
                      >
                        Open
                      </button>
                    ) : (
                      <>
                        <span className="text-[11px] text-faint font-mono">
                          {formatBytes(entry.size)}
                        </span>
                        {sftpId && (
                          <button
                            onClick={() => handleUploadFile(entry)}
                            className="px-2.5 py-1 rounded-lg bg-accent-strong/20 hover:bg-accent-strong text-accent-soft hover:text-white border border-accent/30 text-[11px] font-medium flex items-center gap-1 transition cursor-pointer"
                            title={`Upload to ${activeRemoteUploadDir}`}
                          >
                            <Upload className="w-3 h-3" />
                            Upload
                          </button>
                        )}
                      </>
                    )}
                    <button
                      onClick={() => handleDeleteLocalEntry(entry)}
                      className="p-1 rounded hover:bg-danger/15 text-faint hover:text-danger-soft transition cursor-pointer"
                      title={`Delete ${entry.name}`}
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        </div>

        {/* RIGHT PANE: REMOTE SFTP FILESYSTEM */}
        <div
          onContextMenu={(e) => openContextMenu(e, "remote", null)}
          onMouseEnter={() => {
            if (draggingItem?.side === "local" && sftpId) {
              setDragOverSide("remote");
            }
          }}
          onMouseLeave={() => {
            if (dragOverSide === "remote") {
              setDragOverSide(null);
              setDragOverFolderPath(null);
            }
          }}
          onDragOver={(e) => {
            if (draggingItem?.side === "local" && sftpId) {
              e.preventDefault();
              e.dataTransfer.dropEffect = "copy";
              setDragOverSide("remote");
            }
          }}
          onDragLeave={(e) => {
            if (e.currentTarget === e.target) {
              setDragOverSide(null);
            }
          }}
          onDrop={(e) => handleDropOnRemotePane(e)}
          className={`flex flex-col h-full overflow-hidden transition-colors relative ${
            dragOverSide === "remote"
              ? "bg-accent/5 ring-2 ring-inset ring-accent/60"
              : ""
          }`}
        >
          <div className="p-3 bg-canvas border-b border-line-subtle space-y-2">
            <div className="flex items-center gap-2">
              <Server className="w-4 h-4 text-ok-soft shrink-0" />
              <span className="text-xs font-semibold text-fg shrink-0">
                Remote
              </span>
              <button
                onClick={navigateRemoteUp}
                disabled={!sftpId}
                className="p-1.5 rounded-lg bg-surface hover:bg-raised disabled:opacity-40 text-soft transition cursor-pointer"
                title="Up 1 Level"
              >
                <ArrowUp className="w-3.5 h-3.5" />
              </button>
              <input
                type="text"
                value={remotePath}
                disabled={!sftpId}
                onChange={(e) => setRemotePath(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && sftpId) {
                    loadRemoteDirectory(sftpId, remotePath);
                  }
                }}
                className="flex-1 px-2.5 py-1 rounded-lg bg-chrome border border-line text-xs font-mono text-fg focus:outline-none focus:border-accent disabled:opacity-50"
              />
              <button
                onClick={() => {
                  setNewFolderName("");
                  setNewFolderSide("remote");
                }}
                disabled={!sftpId}
                className="p-1.5 rounded-lg bg-surface hover:bg-raised disabled:opacity-40 text-soft transition cursor-pointer"
                title="New Folder"
              >
                <FolderPlus className="w-3.5 h-3.5" />
              </button>
              <button
                onClick={() =>
                  sftpId && loadRemoteDirectory(sftpId, remotePath, true)
                }
                disabled={!sftpId}
                className="p-1.5 rounded-lg bg-surface hover:bg-raised disabled:opacity-40 text-soft transition cursor-pointer"
                title="Refresh"
              >
                <RefreshCw
                  className={`w-3.5 h-3.5 ${
                    remoteLoading ? "animate-spin" : ""
                  }`}
                />
              </button>
            </div>

            {/* Active Target Upload Folder Indicator Bar */}
            <div className="flex items-center justify-between gap-2 px-2.5 py-1 rounded-lg bg-chrome border border-line text-[11px]">
              <div className="flex items-center gap-1.5 min-w-0">
                <FolderOpen className="w-3.5 h-3.5 text-accent-soft shrink-0" />
                <span className="text-muted shrink-0">
                  Upload Target:
                </span>
                <span className="font-mono text-accent-soft truncate font-medium">
                  {sftpId ? activeRemoteUploadDir : "Not connected"}
                </span>
              </div>
              {selectedRemoteDir && (
                <button
                  onClick={() => setSelectedRemoteDir(null)}
                  className="text-[10px] px-1.5 py-0.5 rounded bg-surface hover:bg-raised-2 text-soft shrink-0 cursor-pointer"
                >
                  Reset
                </button>
              )}
            </div>
          </div>

          {!sftpId ? (
            <div className="flex-1 flex flex-col items-center justify-center p-6 text-center">
              <FolderSync className="w-9 h-9 text-faint mb-2.5" />
              <p className="text-xs text-muted max-w-xs">
                Select an SSH Host from the top-right dropdown to browse and
                transfer files via SFTP.
              </p>
            </div>
          ) : (
            <div className="flex-1 overflow-y-auto divide-y divide-line-subtle">
              {remoteEntries.map((entry) => {
                const isSelectedFolder =
                  entry.is_dir && selectedRemoteDir === entry.path;
                const isDropTargetFolder =
                  entry.is_dir && dragOverFolderPath === entry.path;
                const isHighlighted = highlightedPath === entry.path;

                return (
                  <div
                    key={entry.path}
                    ref={(el) => {
                      if (el) rowRefs.current.set(entry.path, el);
                      else rowRefs.current.delete(entry.path);
                    }}
                    onContextMenu={(e) => openContextMenu(e, "remote", entry)}
                    onMouseDown={(e) => startPointerDrag(e, "remote", entry)}
                    onMouseEnter={() => {
                      if (draggingItem?.side === "local" && sftpId) {
                        setDragOverSide("remote");
                        if (entry.is_dir) {
                          setDragOverFolderPath(entry.path);
                        } else {
                          setDragOverFolderPath(null);
                        }
                      }
                    }}
                    onMouseLeave={() => {
                      if (dragOverFolderPath === entry.path) {
                        setDragOverFolderPath(null);
                      }
                    }}
                    draggable={!entry.is_dir}
                    onDragStart={(e) => onDragStartItem(e, "remote", entry)}
                    onDragEnd={onDragEndItem}
                    onDragOver={(e) => {
                      if (draggingItem?.side === "local" && entry.is_dir) {
                        e.preventDefault();
                        e.stopPropagation();
                        e.dataTransfer.dropEffect = "copy";
                        setDragOverFolderPath(entry.path);
                      }
                    }}
                    onDragLeave={() => {
                      if (dragOverFolderPath === entry.path) {
                        setDragOverFolderPath(null);
                      }
                    }}
                    onDrop={(e) => {
                      if (entry.is_dir) {
                        handleDropOnRemotePane(e, entry.path);
                      }
                    }}
                    onClick={() => {
                      if (entry.is_dir) {
                        setSelectedRemoteDir((prev) =>
                          prev === entry.path ? null : entry.path
                        );
                      }
                    }}
                    onDoubleClick={() => {
                      if (entry.is_dir) {
                        loadRemoteDirectory(sftpId, entry.path);
                      }
                    }}
                    className={`px-4 py-2 flex items-center justify-between gap-2 text-xs transition select-none ${
                      isHighlighted
                        ? "bg-accent/20 border-l-2 border-l-accent-soft"
                        : isDropTargetFolder
                        ? "bg-accent/25 ring-1 ring-inset ring-accent-soft"
                        : isSelectedFolder
                        ? "bg-surface border-l-2 border-l-accent-soft"
                        : "hover:bg-canvas"
                    } ${
                      !entry.is_dir
                        ? "cursor-grab active:cursor-grabbing"
                        : "cursor-pointer"
                    }`}
                  >
                    <div className="flex items-center gap-2.5 min-w-0">
                      {!entry.is_dir && (
                        <GripVertical className="w-3.5 h-3.5 text-faint shrink-0" />
                      )}
                      {entry.is_dir ? (
                        <Folder
                          className={`w-4 h-4 shrink-0 ${
                            isSelectedFolder
                              ? "text-accent-soft fill-accent-soft/20"
                              : "text-warn-soft"
                          }`}
                        />
                      ) : (
                        <File className="w-4 h-4 text-muted shrink-0" />
                      )}
                      <span
                        className={`truncate text-left ${
                          entry.is_dir
                            ? "text-fg font-medium"
                            : "text-soft"
                        }`}
                      >
                        {entry.name}
                      </span>
                      {isSelectedFolder && (
                        <span className="px-1.5 py-0.2 rounded bg-accent/20 border border-accent/40 text-accent-soft text-[10px] font-medium shrink-0">
                          ✓ Upload Target
                        </span>
                      )}
                      {isHighlighted && (
                        <span className="px-1.5 py-0.2 rounded bg-accent/25 border border-accent-soft/50 text-accent-soft text-[10px] font-semibold shrink-0">
                          ✓ Uploaded
                        </span>
                      )}
                    </div>

                    <div
                      onClick={(e) => e.stopPropagation()}
                      className="flex items-center gap-2 shrink-0"
                    >
                      {entry.permissions && (
                        <span className="text-[10px] font-mono text-faint hidden sm:inline">
                          {entry.permissions}
                        </span>
                      )}
                      {entry.is_dir ? (
                        <button
                          onClick={() => loadRemoteDirectory(sftpId, entry.path)}
                          className="px-2 py-0.5 rounded bg-surface hover:bg-raised-2 text-muted hover:text-fg text-[10px] font-medium transition cursor-pointer"
                        >
                          Open
                        </button>
                      ) : (
                        <>
                          <span className="text-[11px] text-faint font-mono">
                            {formatBytes(entry.size)}
                          </span>
                          <button
                            onClick={() => handleDownloadFile(entry)}
                            className="px-2.5 py-1 rounded-lg bg-ok-strong/20 hover:bg-ok-strong text-ok-soft hover:text-white border border-ok/30 text-[11px] font-medium flex items-center gap-1 transition cursor-pointer"
                            title={`Download to ${activeLocalDownloadDir}`}
                          >
                            <Download className="w-3 h-3" />
                            Download
                          </button>
                        </>
                      )}
                      <button
                        onClick={() => handleDeleteRemoteEntry(entry)}
                        className="p-1 rounded hover:bg-danger/15 text-faint hover:text-danger-soft transition cursor-pointer"
                        title={`Delete ${entry.name}`}
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>

      {/* Floating Pointer Drag Ghost Pill */}
      {draggingItem && dragCursor && (
        <div
          style={{ left: dragCursor.x + 14, top: dragCursor.y + 14 }}
          className="fixed z-50 pointer-events-none px-3 py-1.5 rounded-xl bg-canvas/95 border border-accent/50 shadow-2xl flex items-center gap-2 text-xs text-fg font-medium"
        >
          {draggingItem.side === "local" ? (
            <Upload className="w-3.5 h-3.5 text-accent-soft" />
          ) : (
            <Download className="w-3.5 h-3.5 text-ok-soft" />
          )}
          <span className="max-w-48 truncate">{draggingItem.entry.name}</span>
          <span className="text-[10px] text-muted">
            → {draggingItem.side === "local" ? "Remote SFTP" : "Local"}
          </span>
        </div>
      )}

      {/* Custom Native SFTP Right-Click Context Menu */}
      {contextMenu && (
        <div
          onClick={(e) => e.stopPropagation()}
          style={{ left: contextMenu.x, top: contextMenu.y }}
          className="fixed z-50 w-56 rounded-xl bg-canvas border border-line shadow-2xl py-1.5 text-xs select-none"
        >
          <div className="px-3 py-1 border-b border-line text-[10px] font-mono text-muted truncate">
            {contextMenu.entry
              ? `${contextMenu.side === "local" ? "Local" : "Remote"}: ${
                  contextMenu.entry.name
                }`
              : `${
                  contextMenu.side === "local"
                    ? "Local Directory"
                    : "Remote Directory"
                }`}
          </div>

          {/* 1. Primary Action on File or Folder */}
          {contextMenu.entry && !contextMenu.entry.is_dir && (
            <>
              {contextMenu.side === "local" && sftpId && (
                <button
                  onClick={() => {
                    const target = contextMenu.entry!;
                    setContextMenu(null);
                    handleUploadFile(target);
                  }}
                  className="w-full px-3 py-2 text-left text-accent-soft hover:bg-surface flex items-center gap-2.5 font-medium cursor-pointer"
                >
                  <Upload className="w-3.5 h-3.5 text-accent-soft" />
                  <span>Upload to Remote</span>
                </button>
              )}
              {contextMenu.side === "remote" && sftpId && (
                <button
                  onClick={() => {
                    const target = contextMenu.entry!;
                    setContextMenu(null);
                    handleDownloadFile(target);
                  }}
                  className="w-full px-3 py-2 text-left text-ok-soft hover:bg-surface flex items-center gap-2.5 font-medium cursor-pointer"
                >
                  <Download className="w-3.5 h-3.5 text-ok-soft" />
                  <span>Download to Local</span>
                </button>
              )}
            </>
          )}

          {contextMenu.entry && contextMenu.entry.is_dir && (
            <>
              <button
                onClick={() => {
                  const target = contextMenu.entry!;
                  const side = contextMenu.side;
                  setContextMenu(null);
                  if (side === "local") {
                    loadLocalDirectory(target.path);
                  } else if (sftpId) {
                    loadRemoteDirectory(sftpId, target.path);
                  }
                }}
                className="w-full px-3 py-2 text-left text-fg hover:bg-surface flex items-center gap-2.5 cursor-pointer"
              >
                <FolderOpen className="w-3.5 h-3.5 text-accent-soft" />
                <span>Open Folder</span>
              </button>
              <button
                onClick={() => {
                  const target = contextMenu.entry!;
                  const side = contextMenu.side;
                  setContextMenu(null);
                  if (side === "local") {
                    setSelectedLocalDir(target.path);
                  } else {
                    setSelectedRemoteDir(target.path);
                  }
                }}
                className="w-full px-3 py-2 text-left text-ok-soft hover:bg-surface flex items-center gap-2.5 cursor-pointer"
              >
                <CheckCircle2 className="w-3.5 h-3.5 text-ok-soft" />
                <span>Set as Target Folder</span>
              </button>
            </>
          )}

          {/* 2. Refresh Directory (Only refreshes SFTP/Local list, never reloads the app!) */}
          <button
            onClick={() => {
              const side = contextMenu.side;
              setContextMenu(null);
              if (side === "local") {
                loadLocalDirectory(localPath, true);
              } else if (sftpId) {
                loadRemoteDirectory(sftpId, remotePath, true);
              }
            }}
            className="w-full px-3 py-2 text-left text-fg hover:bg-surface flex items-center gap-2.5 cursor-pointer"
          >
            <RefreshCw className="w-3.5 h-3.5 text-accent-soft" />
            <span>Refresh</span>
          </button>

          {/* 3. Create New Folder */}
          {(contextMenu.side === "local" || sftpId) && (
            <button
              onClick={() => {
                const side = contextMenu.side;
                setContextMenu(null);
                setNewFolderName("");
                setNewFolderSide(side);
              }}
              className="w-full px-3 py-2 text-left text-fg hover:bg-surface flex items-center gap-2.5 cursor-pointer"
            >
              <FolderPlus className="w-3.5 h-3.5 text-warn-soft" />
              <span>New Folder...</span>
            </button>
          )}

          {/* 4. Rename & Copy Path & Delete (When an entry is clicked) */}
          {contextMenu.entry && (
            <>
              <div className="my-1 border-t border-line" />
              <button
                onClick={() => {
                  const target = contextMenu.entry!;
                  const side = contextMenu.side;
                  setContextMenu(null);
                  setRenameValue(target.name);
                  setRenameTarget({ side, entry: target });
                }}
                className="w-full px-3 py-2 text-left text-fg hover:bg-surface flex items-center gap-2.5 cursor-pointer"
              >
                <Edit3 className="w-3.5 h-3.5 text-muted" />
                <span>Rename...</span>
              </button>

              <button
                onClick={() => {
                  const target = contextMenu.entry!;
                  setContextMenu(null);
                  navigator.clipboard.writeText(target.path).catch(() => {});
                  setStatusMessage(`Copied path: ${target.path}`);
                }}
                className="w-full px-3 py-2 text-left text-fg hover:bg-surface flex items-center gap-2.5 cursor-pointer"
              >
                <Copy className="w-3.5 h-3.5 text-muted" />
                <span>Copy Full Path</span>
              </button>

              <button
                onClick={() => {
                  const target = contextMenu.entry!;
                  const side = contextMenu.side;
                  setContextMenu(null);
                  if (side === "local") {
                    handleDeleteLocalEntry(target);
                  } else {
                    handleDeleteRemoteEntry(target);
                  }
                }}
                className="w-full px-3 py-2 text-left text-danger-soft hover:bg-danger/15 flex items-center gap-2.5 font-medium cursor-pointer"
              >
                <Trash2 className="w-3.5 h-3.5 text-danger-soft" />
                <span>Delete {contextMenu.entry.is_dir ? "Folder" : "File"}</span>
              </button>
            </>
          )}
        </div>
      )}

      {/* Create New Folder Modal (Local or Remote) */}
      {newFolderSide && (
        <div className="fixed inset-0 z-50 bg-black/60 backdrop-blur-xs flex items-center justify-center p-4">
          <form
            onSubmit={handleCreateFolderSubmit}
            className="w-full max-w-sm rounded-xl bg-canvas border border-line p-5 space-y-3 shadow-2xl"
          >
            <h3 className="text-sm font-semibold text-fg">
              New Folder ({newFolderSide === "local" ? "Local" : "Remote SFTP"})
            </h3>
            <input
              type="text"
              required
              value={newFolderName}
              onChange={(e) => setNewFolderName(e.target.value)}
              placeholder="Folder name..."
              className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
              autoFocus
            />
            <div className="flex justify-end gap-2 pt-2">
              <button
                type="button"
                onClick={() => setNewFolderSide(null)}
                className="px-3 py-1.5 rounded-lg bg-surface text-soft text-xs cursor-pointer"
              >
                Cancel
              </button>
              <button
                type="submit"
                className="px-3.5 py-1.5 rounded-lg bg-accent-strong hover:bg-accent text-white text-xs font-medium cursor-pointer"
              >
                Create
              </button>
            </div>
          </form>
        </div>
      )}

      {/* Rename Modal (Local or Remote) */}
      {renameTarget && (
        <div className="fixed inset-0 z-50 bg-black/60 backdrop-blur-xs flex items-center justify-center p-4">
          <form
            onSubmit={handleRenameSubmit}
            className="w-full max-w-sm rounded-xl bg-canvas border border-line p-5 space-y-3 shadow-2xl"
          >
            <h3 className="text-sm font-semibold text-fg">
              Rename ({renameTarget.side === "local" ? "Local" : "Remote SFTP"})
            </h3>
            <input
              type="text"
              required
              value={renameValue}
              onChange={(e) => setRenameValue(e.target.value)}
              placeholder="New name..."
              className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
              autoFocus
            />
            <div className="flex justify-end gap-2 pt-2">
              <button
                type="button"
                onClick={() => setRenameTarget(null)}
                className="px-3 py-1.5 rounded-lg bg-surface text-soft text-xs cursor-pointer"
              >
                Cancel
              </button>
              <button
                type="submit"
                className="px-3.5 py-1.5 rounded-lg bg-accent-strong hover:bg-accent text-white text-xs font-medium cursor-pointer"
              >
                Save
              </button>
            </div>
          </form>
        </div>
      )}
    </div>
  );
};
