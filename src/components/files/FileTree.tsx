import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowUp,
  ChevronDown,
  ChevronRight,
  Copy,
  ExternalLink,
  File,
  FileCode,
  FilePlus,
  Folder,
  FolderOpen,
  FolderPlus,
  Pencil,
  RefreshCw,
  Trash2,
} from "lucide-react";
import { tauriApi } from "../../services/tauriApi";
import type { FileEntry, FilesTarget, PathStyle } from "../../types/models";
import { baseName, isHeavyFolder, joinPath, parentPath } from "../../files/paths";
import { languageForPath } from "../../files/language";
import { ConfirmDialog } from "./ConfirmDialog";
import { isWindows, TRASH_NAME } from "../../platform";

interface FileTreeProps {
  target: FilesTarget;
  style: PathStyle;
  root: string;
  /** Bumped by live sync: re-list the root and every expanded folder */
  refreshKey: number;
  selectedPath: string | null;
  deleteIsPermanent: boolean;
  canReveal: boolean;
  onNavigate: (path: string) => void;
  onOpenFile: (path: string) => void;
  onExpandedChange: (dirs: string[]) => void;
  onRenamed: (from: string, to: string) => void;
  onDeleted: (path: string) => void;
}

type Listing = FileEntry[] | "loading" | { error: string };

interface Pending {
  kind: "create-file" | "create-dir" | "rename";
  /** Folder the new item goes in (create) or the item itself (rename) */
  path: string;
}

function friendlyError(err: unknown): string {
  const msg = String(err);
  if (msg.startsWith("EXISTS")) return "A file or folder with that name already exists";
  return msg.replace(/^[A-Z_]+: /, "");
}

export const FileTree: React.FC<FileTreeProps> = ({
  target,
  style,
  root,
  refreshKey,
  selectedPath,
  deleteIsPermanent,
  canReveal,
  onNavigate,
  onOpenFile,
  onExpandedChange,
  onRenamed,
  onDeleted,
}) => {
  const [listings, setListings] = useState<Record<string, Listing>>({});
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [focusPath, setFocusPath] = useState<string | null>(null);
  const [pending, setPendingState] = useState<Pending | null>(null);
  // Mirror so Enter + the following blur can't both commit (double create -> EXISTS)
  const pendingRef = useRef<Pending | null>(null);
  const setPending = (p: Pending | null) => {
    pendingRef.current = p;
    setPendingState(p);
  };
  const [pendingName, setPendingName] = useState("");
  const [menu, setMenu] = useState<{ x: number; y: number; entry: FileEntry | null } | null>(null);
  const [confirmDelete, setConfirmDelete] = useState<FileEntry | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(
    async (dir: string, quiet = false) => {
      if (!quiet) setListings((prev) => ({ ...prev, [dir]: prev[dir] ?? "loading" }));
      try {
        const entries = await tauriApi.filesList(target, dir);
        setListings((prev) => ({ ...prev, [dir]: entries }));
      } catch (err) {
        setListings((prev) => ({ ...prev, [dir]: { error: friendlyError(err) } }));
      }
    },
    [target]
  );

  // New root: list it (expanded folders under it are kept)
  useEffect(() => {
    load(root);
  }, [root, load]);

  // Live sync asked for a refresh (read the expanded set at refresh time, via a ref)
  const expandedRef = useRef(expanded);
  expandedRef.current = expanded;
  useEffect(() => {
    if (refreshKey === 0) return;
    load(root, true);
    expandedRef.current.forEach((dir) => load(dir, true));
  }, [refreshKey, root, load]);

  useEffect(() => {
    onExpandedChange([root, ...Array.from(expanded).filter((d) => d.startsWith(root))]);
  }, [root, expanded, onExpandedChange]);

  const toggleDir = (entry: FileEntry) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(entry.path)) {
        next.delete(entry.path);
      } else {
        next.add(entry.path);
        load(entry.path);
      }
      return next;
    });
  };

  const startPending = (kind: Pending["kind"], path: string, initialName = "") => {
    setMenu(null);
    setError(null);
    setPending({ kind, path });
    setPendingName(initialName);
    if (kind !== "rename" && path !== root) {
      setExpanded((prev) => new Set(prev).add(path));
      load(path);
    }
  };

  const commitPending = async () => {
    const p = pendingRef.current;
    const name = pendingName.trim();
    setPending(null);
    if (!p || !name) return;
    try {
      if (p.kind === "rename") {
        const parent = parentPath(style, p.path) ?? root;
        const to = joinPath(style, parent, name);
        if (to === p.path) return;
        await tauriApi.filesRename(target, p.path, to);
        onRenamed(p.path, to);
        await load(parent, true);
      } else {
        const newPath = joinPath(style, p.path, name);
        await tauriApi.filesCreate(target, newPath, p.kind === "create-dir");
        await load(p.path, true);
        if (p.kind === "create-file") {
          setFocusPath(newPath);
          onOpenFile(newPath);
        }
      }
    } catch (err) {
      setError(friendlyError(err));
    }
  };

  const doDelete = async (entry: FileEntry) => {
    setConfirmDelete(null);
    try {
      await tauriApi.filesDelete(target, entry.path, entry.is_dir);
      onDeleted(entry.path);
      await load(parentPath(style, entry.path) ?? root, true);
    } catch (err) {
      setError(friendlyError(err));
    }
  };

  const findEntry = (path: string | null): FileEntry | null => {
    if (!path) return null;
    for (const listing of Object.values(listings)) {
      if (Array.isArray(listing)) {
        const hit = listing.find((e) => e.path === path);
        if (hit) return hit;
      }
    }
    return null;
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (pending) return;
    const entry = findEntry(focusPath);
    if (!entry) return;
    if (e.key === "F2") {
      e.preventDefault();
      startPending("rename", entry.path, entry.name);
    } else if (e.key === "Delete") {
      e.preventDefault();
      setConfirmDelete(entry);
    }
  };

  const crumbs = useMemo(() => {
    const parts: { label: string; path: string }[] = [];
    let p: string | null = root;
    while (p) {
      parts.unshift({ label: baseName(style, p) || p, path: p });
      p = parentPath(style, p);
    }
    return parts;
  }, [root, style]);

  const pendingInput = (depth: number, isDir: boolean) => (
    <div className="flex items-center gap-1.5 py-0.5 pr-2" style={{ paddingLeft: 10 + depth * 14 }}>
      <span className="w-3" />
      {isDir ? (
        <Folder className="w-3.5 h-3.5 text-warn shrink-0" />
      ) : (
        <File className="w-3.5 h-3.5 text-muted shrink-0" />
      )}
      <input
        autoFocus
        value={pendingName}
        onChange={(e) => setPendingName(e.target.value)}
        onFocus={(e) => {
          // Select the name without its extension when renaming
          const dot = e.target.value.lastIndexOf(".");
          e.target.setSelectionRange(0, dot > 0 ? dot : e.target.value.length);
        }}
        onBlur={commitPending}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.key === "Enter") commitPending();
          else if (e.key === "Escape") setPending(null);
        }}
        className="min-w-0 flex-1 bg-chrome border border-accent rounded px-1.5 py-0.5 text-xs text-fg outline-none"
      />
    </div>
  );

  const renderDir = (dir: string, depth: number): React.ReactNode => {
    const listing = listings[dir];
    const creatingHere = pending && pending.kind !== "rename" && pending.path === dir;
    if (listing === undefined || listing === "loading") {
      return (
        <div className="text-[11px] text-faint py-1" style={{ paddingLeft: 24 + depth * 14 }}>
          Loading…
        </div>
      );
    }
    if (!Array.isArray(listing)) {
      return (
        <div className="text-[11px] text-danger-soft py-1 pr-2" style={{ paddingLeft: 24 + depth * 14 }}>
          {listing.error}
        </div>
      );
    }
    return (
      <>
        {creatingHere && pendingInput(depth, pending.kind === "create-dir")}
        {listing.map((entry) => {
          const isOpen = expanded.has(entry.path);
          if (pending?.kind === "rename" && pending.path === entry.path) {
            return <React.Fragment key={entry.path}>{pendingInput(depth, entry.is_dir)}</React.Fragment>;
          }
          const isSelected = entry.path === selectedPath;
          const isFocused = entry.path === focusPath;
          const lang = entry.is_dir ? null : languageForPath(entry.name).id;
          return (
            <React.Fragment key={entry.path}>
              <div
                onClick={() => {
                  setFocusPath(entry.path);
                  if (entry.is_dir) toggleDir(entry);
                  else onOpenFile(entry.path);
                }}
                onContextMenu={(e) => {
                  e.preventDefault();
                  e.stopPropagation();
                  setFocusPath(entry.path);
                  setMenu({ x: e.clientX, y: e.clientY, entry });
                }}
                title={entry.path}
                className={`group flex items-center gap-1.5 py-[3px] pr-2 text-xs cursor-pointer select-none truncate ${
                  isSelected
                    ? "bg-surface text-fg shadow-[inset_2px_0_0_var(--color-accent)]"
                    : isFocused
                    ? "bg-surface/60 text-fg"
                    : "text-soft hover:bg-surface/60 hover:text-fg"
                }`}
                style={{ paddingLeft: 10 + depth * 14 }}
              >
                {entry.is_dir ? (
                  <>
                    {isOpen ? (
                      <ChevronDown className="w-3 h-3 text-faint shrink-0" />
                    ) : (
                      <ChevronRight className="w-3 h-3 text-faint shrink-0" />
                    )}
                    {isOpen ? (
                      <FolderOpen className="w-3.5 h-3.5 text-warn shrink-0" />
                    ) : (
                      <Folder
                        className={`w-3.5 h-3.5 shrink-0 ${
                          isHeavyFolder(entry.name) ? "text-faint" : "text-warn"
                        }`}
                      />
                    )}
                  </>
                ) : (
                  <>
                    <span className="w-3 shrink-0" />
                    {lang === "plain" ? (
                      <File className="w-3.5 h-3.5 text-muted shrink-0" />
                    ) : (
                      <FileCode className="w-3.5 h-3.5 text-info shrink-0" />
                    )}
                  </>
                )}
                <span className={`truncate ${isHeavyFolder(entry.name) ? "text-muted" : ""}`}>
                  {entry.name}
                </span>
              </div>
              {entry.is_dir && isOpen && renderDir(entry.path, depth + 1)}
            </React.Fragment>
          );
        })}
      </>
    );
  };

  const menuItem = (
    icon: React.ReactNode,
    label: string,
    onClick: () => void,
    opts: { danger?: boolean; hint?: string } = {}
  ) => (
    <button
      onClick={onClick}
      className={`w-full px-2.5 py-1.5 rounded-md flex items-center gap-2 text-xs transition cursor-pointer ${
        opts.danger
          ? "text-soft hover:text-danger-soft hover:bg-danger/15"
          : "text-soft hover:text-fg hover:bg-surface"
      }`}
    >
      {icon}
      {label}
      {opts.hint && <span className="ml-auto text-[10px] text-faint">{opts.hint}</span>}
    </button>
  );

  // UNC paths (network shares) have no Recycle Bin even in a local tab
  const permanentDelete = deleteIsPermanent || (confirmDelete?.path.startsWith("\\\\") ?? false);
  const menuTarget = menu?.entry ?? null;
  const menuFolder = menuTarget ? (menuTarget.is_dir ? menuTarget.path : parentPath(style, menuTarget.path) ?? root) : root;

  return (
    <div className="h-full flex flex-col bg-chrome min-h-0" tabIndex={0} onKeyDown={onKeyDown}>
      {/* Header: Explorer actions */}
      <div className="h-8 px-2.5 flex items-center gap-1 border-b border-line-subtle shrink-0">
        <span className="text-[10px] font-semibold uppercase tracking-wider text-faint flex-1">
          Explorer
        </span>
        <button
          onClick={() => startPending("create-file", root)}
          title="New File"
          className="p-1 rounded text-muted hover:text-fg hover:bg-surface cursor-pointer"
        >
          <FilePlus className="w-3.5 h-3.5" />
        </button>
        <button
          onClick={() => startPending("create-dir", root)}
          title="New Folder"
          className="p-1 rounded text-muted hover:text-fg hover:bg-surface cursor-pointer"
        >
          <FolderPlus className="w-3.5 h-3.5" />
        </button>
        <button
          onClick={() => {
            load(root, true);
            expanded.forEach((d) => load(d, true));
          }}
          title="Refresh"
          className="p-1 rounded text-muted hover:text-fg hover:bg-surface cursor-pointer"
        >
          <RefreshCw className="w-3.5 h-3.5" />
        </button>
      </div>

      {/* Breadcrumb: browse without moving the terminal */}
      <div className="px-2 py-1.5 flex items-center gap-1 border-b border-line-subtle shrink-0 min-w-0">
        <button
          onClick={() => {
            const up = parentPath(style, root);
            if (up) onNavigate(up);
          }}
          disabled={!parentPath(style, root)}
          title="Parent folder"
          className="p-0.5 rounded text-muted hover:text-fg hover:bg-surface cursor-pointer disabled:opacity-30 disabled:cursor-default shrink-0"
        >
          <ArrowUp className="w-3 h-3" />
        </button>
        <div className="flex items-center gap-0.5 text-[11px] font-mono min-w-0 overflow-hidden">
          {crumbs.map((c, i) => (
            <React.Fragment key={c.path}>
              {i > 0 && <span className="text-faint">{style === "windows" ? "\\" : "/"}</span>}
              <button
                onClick={() => onNavigate(c.path)}
                className={`truncate cursor-pointer hover:underline ${
                  i === crumbs.length - 1 ? "text-accent-soft" : "text-muted"
                }`}
              >
                {c.label}
              </button>
            </React.Fragment>
          ))}
        </div>
      </div>

      {error && (
        <div className="mx-2 mt-2 px-2.5 py-1.5 rounded-md bg-danger/15 border border-danger/30 text-[11px] text-danger-soft flex items-start gap-2 shrink-0">
          <span className="flex-1">{error}</span>
          <button onClick={() => setError(null)} className="cursor-pointer hover:text-fg">
            ✕
          </button>
        </div>
      )}

      <div
        className="flex-1 overflow-auto py-1 min-h-0"
        onContextMenu={(e) => {
          e.preventDefault();
          setMenu({ x: e.clientX, y: e.clientY, entry: null });
        }}
      >
        {renderDir(root, 0)}
      </div>

      {menu && (
        <>
          <div className="fixed inset-0 z-40" onClick={() => setMenu(null)} onContextMenu={(e) => { e.preventDefault(); setMenu(null); }} />
          <div
            style={{ left: Math.min(menu.x, window.innerWidth - 220), top: Math.min(menu.y, window.innerHeight - 260) }}
            className="fixed z-50 w-52 rounded-xl bg-canvas border border-line shadow-2xl p-1.5"
          >
            {menuItem(<FilePlus className="w-3.5 h-3.5 text-muted" />, "New File", () => startPending("create-file", menuFolder))}
            {menuItem(<FolderPlus className="w-3.5 h-3.5 text-muted" />, "New Folder", () => startPending("create-dir", menuFolder))}
            {menuTarget && (
              <>
                <div className="h-px bg-line-subtle my-1 mx-1" />
                {menuItem(<Pencil className="w-3.5 h-3.5 text-muted" />, "Rename", () => startPending("rename", menuTarget.path, menuTarget.name), { hint: "F2" })}
                {menuItem(<Copy className="w-3.5 h-3.5 text-muted" />, "Copy Path", () => {
                  navigator.clipboard.writeText(menuTarget.path).catch(() => {});
                  setMenu(null);
                })}
                {canReveal &&
                  menuItem(<ExternalLink className="w-3.5 h-3.5 text-muted" />, isWindows ? "Reveal in Explorer" : "Show in File Manager", () => {
                    tauriApi.filesReveal(target, menuTarget.path).catch((err) => setError(friendlyError(err)));
                    setMenu(null);
                  })}
                <div className="h-px bg-line-subtle my-1 mx-1" />
                {menuItem(<Trash2 className="w-3.5 h-3.5" />, "Delete", () => {
                  setMenu(null);
                  setConfirmDelete(menuTarget);
                }, { danger: true, hint: "Del" })}
              </>
            )}
          </div>
        </>
      )}

      {confirmDelete && (
        <ConfirmDialog
          title={permanentDelete ? "Delete permanently?" : `Move to ${TRASH_NAME}?`}
          danger
          confirmLabel={permanentDelete ? "Delete" : `Move to ${TRASH_NAME}`}
          message={
            <>
              <span className="font-mono text-soft break-all">{confirmDelete.name}</span>
              {confirmDelete.is_dir && " and everything inside it"}
              {permanentDelete ? (
                <span className="block mt-2 text-danger-soft">This can't be undone.</span>
              ) : (
                <span className="block mt-2">You can restore it from the {TRASH_NAME}.</span>
              )}
            </>
          }
          onConfirm={() => doDelete(confirmDelete)}
          onCancel={() => setConfirmDelete(null)}
        />
      )}
    </div>
  );
};
