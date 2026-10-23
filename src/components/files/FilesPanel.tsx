import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useReducer,
  useRef,
  useState,
} from "react";
import { AlertTriangle, FileCode, FolderTree, Trash2, X } from "lucide-react";
import { tauriApi } from "../../services/tauriApi";
import type { FilesContext, WorkspaceTab } from "../../types/models";
import { isDirty, openFilesReducer, saveBlockedReason, type OpenFile } from "../../files/openFiles";
import { baseName } from "../../files/paths";
import { languageForPath } from "../../files/language";
import { useFileSync } from "../../files/useFileSync";
import { CodeEditor } from "./CodeEditor";
import { ConfirmDialog } from "./ConfirmDialog";
import { FileTree } from "./FileTree";

export interface FilesPanelHandle {
  /** Save every dirty file; true only if all of them saved. */
  saveAll: () => Promise<boolean>;
}

interface FilesPanelProps {
  tab: WorkspaceTab;
  context: FilesContext | null;
  visible: boolean;
  /** Stable per-tab key (survives an SSH reconnect changing tab.id) */
  panelKey: string;
  onDirtyChange: (panelKey: string, dirtyPaths: string[]) => void;
}

function errorText(err: unknown): string {
  return String(err).replace(/^[A-Z_]+: /, "");
}

export const FilesPanel = forwardRef<FilesPanelHandle, FilesPanelProps>(
  ({ tab, panelKey, context: liveContext, visible, onDirtyChange }, ref) => {
    // Hidden panels get no context updates; keep the last one so the tree and editors
    // stay mounted (and keep their state) across tab switches.
    const lastContextRef = useRef<FilesContext | null>(null);
    if (liveContext) lastContextRef.current = liveContext;
    const context = liveContext ?? lastContextRef.current;
    const target = useMemo(
      () => ({ session_id: tab.id, host_id: tab.hostId ?? null }),
      [tab.id, tab.hostId]
    );
    const [openFiles, dispatch] = useReducer(openFilesReducer, [] as OpenFile[]);
    const openRef = useRef(openFiles);
    openRef.current = openFiles;
    const [activePath, setActivePath] = useState<string | null>(null);
    const [root, setRoot] = useState<string | null>(null);
    const [expandedDirs, setExpandedDirs] = useState<string[]>([]);
    const [treeRefreshKey, setTreeRefreshKey] = useState(0);
    const [cursor, setCursor] = useState<{ line: number; col: number }>({ line: 1, col: 1 });
    const [notice, setNotice] = useState<string | null>(null);
    const [confirmClose, setConfirmClose] = useState<string | null>(null);

    const kind = context?.kind;
    const style = context?.path_style ?? "windows";
    const treeAvailable = kind === "local" || kind === "wsl" || kind === "ssh";

    // The tree follows the terminal: every new folder report becomes the root.
    // Browsing (breadcrumb / ↑) changes the root only until the shell moves again.
    const cwd = context?.cwd ?? null;
    useEffect(() => {
      if (cwd) setRoot(cwd);
    }, [cwd]);

    const bumpTree = useCallback(() => setTreeRefreshKey((k) => k + 1), []);
    useFileSync({ target, kind, visible, openFiles, expandedDirs, dispatch, bumpTree });

    // Report unsaved files to App (close / quit / update guard)
    const dirtyKey = openFiles.filter(isDirty).map((f) => f.path).join("\n");
    useEffect(() => {
      onDirtyChange(panelKey, dirtyKey ? dirtyKey.split("\n") : []);
    }, [dirtyKey, panelKey, onDirtyChange]);
    useEffect(() => () => onDirtyChange(panelKey, []), [panelKey, onDirtyChange]);

    const openFile = useCallback(
      async (path: string) => {
        setNotice(null);
        if (openRef.current.some((f) => f.path === path)) {
          setActivePath(path);
          return;
        }
        try {
          const content = await tauriApi.filesRead(target, path);
          dispatch({ type: "opened", file: { ...content, path } });
          setActivePath(path);
        } catch (err) {
          setNotice(`${baseName(style, path)}: ${errorText(err)}`);
        }
      },
      [target, style]
    );

    const save = useCallback(
      async (path: string): Promise<boolean> => {
        const f = openRef.current.find((o) => o.path === path);
        if (!f) return true;
        const blocked = saveBlockedReason(f);
        if (blocked) {
          setActivePath(f.path);
          setNotice(blocked);
          return false;
        }
        const expected = f.overwriteOnSave || f.status === "deleted" ? null : f.mtimeMs;
        // Capture what is written: typing can continue while the save is in flight
        const text = f.draft;
        try {
          const stat = await tauriApi.filesWrite(target, f.path, text, f.lineEnding, expected);
          dispatch({ type: "saved", path: f.path, text, stat });
          return true;
        } catch (err) {
          if (String(err).startsWith("CONFLICT")) {
            // Someone else saved first: show the conflict bar instead of overwriting
            try {
              const content = await tauriApi.filesRead(target, f.path);
              dispatch({ type: "diskChanged", path: f.path, content });
            } catch {
              // ignore: the notice below still explains
            }
            setNotice(`${baseName(style, f.path)} changed on disk — choose Reload or Keep mine, then save.`);
          } else {
            setNotice(`Could not save ${baseName(style, f.path)}: ${errorText(err)}`);
          }
          return false;
        }
      },
      [target, style]
    );

    useImperativeHandle(
      ref,
      () => ({
        saveAll: async () => {
          let ok = true;
          for (const f of openRef.current.filter(isDirty)) {
            ok = (await save(f.path)) && ok;
          }
          return ok;
        },
      }),
      [save]
    );

    const closeFile = (path: string) => {
      setConfirmClose(null);
      const remaining = openRef.current.filter((f) => f.path !== path);
      dispatch({ type: "closed", path });
      if (activePath === path) setActivePath(remaining[remaining.length - 1]?.path ?? null);
    };

    const requestClose = (path: string) => {
      const f = openRef.current.find((o) => o.path === path);
      if (f && isDirty(f)) setConfirmClose(path);
      else closeFile(path);
    };

    const handleRenamed = (from: string, to: string) => {
      dispatch({ type: "renamed", from, to });
      if (activePath && (activePath === from || activePath.startsWith(from + "\\") || activePath.startsWith(from + "/"))) {
        setActivePath(to + activePath.slice(from.length));
      }
    };

    const handleDeleted = (path: string) => {
      for (const f of openRef.current) {
        if (f.path === path || f.path.startsWith(path + "\\") || f.path.startsWith(path + "/")) {
          dispatch({ type: "diskDeleted", path: f.path });
        }
      }
    };

    const reload = async (path: string) => {
      try {
        const content = await tauriApi.filesRead(target, path);
        dispatch({ type: "reload", path, content });
      } catch (err) {
        setNotice(errorText(err));
      }
    };

    const active = openFiles.find((f) => f.path === activePath) ?? null;
    const activeDirty = active ? isDirty(active) : false;

    if (!context) {
      return <div className="h-full flex items-center justify-center text-xs text-faint">Loading…</div>;
    }

    const unavailable = !treeAvailable && (
      <div className="h-full flex flex-col items-center justify-center gap-2 p-6 text-center">
        <FolderTree className="w-6 h-6 text-faint" />
        <p className="text-xs text-muted max-w-64 leading-relaxed">{context.reason}</p>
      </div>
    );

    if (!treeAvailable && openFiles.length === 0) return unavailable;

    return (
      <div className="h-full flex min-w-0 bg-canvas">
        {/* Tree */}
        <div className="w-60 shrink-0 border-r border-line-subtle min-h-0">
          {treeAvailable && root ? (
            <FileTree
              target={target}
              style={style}
              root={root}
              refreshKey={treeRefreshKey}
              selectedPath={activePath}
              deleteIsPermanent={kind !== "local"}
              canReveal={kind === "local"}
              onNavigate={setRoot}
              onOpenFile={openFile}
              onExpandedChange={setExpandedDirs}
              onRenamed={handleRenamed}
              onDeleted={handleDeleted}
            />
          ) : (
            unavailable || <div className="p-3 text-xs text-faint">Waiting for the shell…</div>
          )}
        </div>

        {/* Editor */}
        <div className="flex-1 min-w-0 flex flex-col">
          {openFiles.length > 0 && (
            <div className="flex bg-chrome border-b border-line-subtle overflow-x-auto shrink-0">
              {openFiles.map((f) => {
                const isActive = f.path === activePath;
                const dirty = isDirty(f);
                return (
                  <div
                    key={f.path}
                    onClick={() => setActivePath(f.path)}
                    onAuxClick={(e) => e.button === 1 && requestClose(f.path)}
                    title={f.path}
                    className={`group flex items-center gap-2 pl-3 pr-2 py-1.5 text-xs border-r border-line-subtle cursor-pointer whitespace-nowrap ${
                      isActive
                        ? "bg-canvas text-fg shadow-[inset_0_2px_0_var(--color-accent)]"
                        : "text-muted hover:text-fg"
                    }`}
                  >
                    <FileCode className="w-3.5 h-3.5 text-info shrink-0" />
                    <span className={f.status === "deleted" ? "line-through text-faint" : ""}>
                      {baseName(style, f.path)}
                    </span>
                    <button
                      onClick={(e) => {
                        e.stopPropagation();
                        requestClose(f.path);
                      }}
                      title="Close"
                      className="w-4 h-4 flex items-center justify-center rounded hover:bg-raised cursor-pointer"
                    >
                      {dirty ? (
                        <>
                          <span className="w-2 h-2 rounded-full bg-soft group-hover:hidden" />
                          <X className="w-3 h-3 hidden group-hover:block" />
                        </>
                      ) : (
                        <X className={`w-3 h-3 ${isActive ? "" : "opacity-0 group-hover:opacity-100"}`} />
                      )}
                    </button>
                  </div>
                );
              })}
            </div>
          )}

          {notice && (
            <div className="px-3 py-1.5 bg-danger/10 border-b border-danger/25 text-[11px] text-danger-soft flex items-center gap-2 shrink-0">
              <span className="flex-1">{notice}</span>
              <button onClick={() => setNotice(null)} className="cursor-pointer hover:text-fg">
                <X className="w-3 h-3" />
              </button>
            </div>
          )}

          {active?.status === "conflict" && (
            <div className="px-3 py-1.5 bg-warn/15 border-b border-warn/30 text-[11px] text-warn-soft flex items-center gap-2 shrink-0">
              <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
              <span className="flex-1">Changed on disk while you have unsaved edits.</span>
              <button
                onClick={() => reload(active.path)}
                className="px-2 py-0.5 rounded bg-surface hover:bg-raised text-fg cursor-pointer"
              >
                Reload
              </button>
              <button
                onClick={() => dispatch({ type: "keepMine", path: active.path })}
                className="px-2 py-0.5 rounded bg-accent-strong hover:bg-accent text-white cursor-pointer"
              >
                Keep mine
              </button>
            </div>
          )}

          {active?.status === "deleted" && (
            <div className="px-3 py-1.5 bg-danger/10 border-b border-danger/25 text-[11px] text-danger-soft flex items-center gap-2 shrink-0">
              <Trash2 className="w-3.5 h-3.5 shrink-0" />
              <span className="flex-1">
                Deleted on disk{activeDirty ? " — Save to recreate it." : "."}
              </span>
            </div>
          )}

          <div className="flex-1 min-h-0">
            {active ? (
              <CodeEditor
                path={active.path}
                value={active.draft}
                onChange={(draft) => dispatch({ type: "edited", path: active.path, draft })}
                onSave={() => save(active.path)}
                onCursor={(line, col) => setCursor({ line, col })}
              />
            ) : (
              <div className="h-full flex flex-col items-center justify-center gap-1.5 text-center px-6">
                <FileCode className="w-6 h-6 text-faint" />
                <p className="text-xs text-muted">Select a file to open it</p>
                <p className="text-[11px] text-faint">Ctrl+S save · Ctrl+F find · F2 rename · Del delete</p>
              </div>
            )}
          </div>

          {active && (
            <div className="h-6 px-3 flex items-center gap-4 bg-chrome border-t border-line-subtle text-[10.5px] text-faint shrink-0">
              <span>{languageForPath(active.path).label}</span>
              <span>
                Ln {cursor.line}, Col {cursor.col}
              </span>
              <span>UTF-8</span>
              <span>{active.lineEnding === "crlf" ? "CRLF" : "LF"}</span>
              {activeDirty && <span className="ml-auto text-accent-soft">● Unsaved · Ctrl+S</span>}
            </div>
          )}
        </div>

        {confirmClose && (
          <ConfirmDialog
            title="Save changes?"
            message={
              <>
                <span className="font-mono text-soft">{baseName(style, confirmClose)}</span> has
                unsaved changes.
              </>
            }
            confirmLabel="Save"
            secondaryLabel="Discard"
            onConfirm={async () => {
              const path = confirmClose;
              setConfirmClose(null);
              if (await save(path)) closeFile(path);
            }}
            onSecondary={() => closeFile(confirmClose)}
            onCancel={() => setConfirmClose(null)}
          />
        )}
      </div>
    );
  }
);

FilesPanel.displayName = "FilesPanel";
