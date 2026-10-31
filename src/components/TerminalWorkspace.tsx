import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon } from "@xterm/addon-search";
import "@xterm/xterm/css/xterm.css";
import {
  Search,
  Code2,
  Trash2,
  Copy,
  ClipboardPaste,
  Play,
  Terminal as TerminalIcon,
  X,
  KeyRound,
  RotateCw,
  ImagePlus,
  FolderTree,
} from "lucide-react";
import { tauriApi } from "../services/tauriApi";
import { isShiftEnter, SHIFT_ENTER_SEQUENCE } from "../terminalKeys";
import type { SnippetRecord, WorkspaceTab } from "../types/models";
import { FilesPanel, type FilesPanelHandle } from "./files/FilesPanel";
import { useFilesContext } from "../files/useFilesContext";

const noopDirty = () => {};

const FILES_WIDTH_KEY = "terminux.filesPanelWidth";
const FILES_WIDTH_DEFAULT = 560;
const FILES_WIDTH_MIN = 320;

function readStoredWidth(): number {
  try {
    const v = Number(localStorage.getItem(FILES_WIDTH_KEY));
    return Number.isFinite(v) && v >= FILES_WIDTH_MIN ? v : FILES_WIDTH_DEFAULT;
  } catch {
    return FILES_WIDTH_DEFAULT;
  }
}

interface TerminalWorkspaceProps {
  tabs: WorkspaceTab[];
  activeTabId: string | null;
  snippets: SnippetRecord[];
  onTabDisconnected: (sessionId: string, reason: string) => void;
  onCloseTabById: (tabId: string) => void;
  onRetryConnectSsh?: (tab: WorkspaceTab) => void;
  onTabCwd?: (sessionId: string, cwd: string) => void;
  /** Latest OSC 9;9 folder per local tab */
  tabCwds?: Record<string, string>;
  onFilesDirtyChange?: (sessionId: string, dirtyPaths: string[]) => void;
  registerFilesPanel?: (sessionId: string, handle: FilesPanelHandle | null) => void;
}

interface XtermInstance {
  term: Terminal;
  fitAddon: FitAddon;
  searchAddon: SearchAddon;
  wrapperEl: HTMLDivElement;
}

function formatDroppedPathsForTerminal(paths: string[]): string {
  return paths
    .map((raw) => {
      const clean = raw.replace(/^\\\\\?\\/, "").trim();
      if (clean.includes(" ") && !clean.startsWith('"')) {
        return `"${clean}"`;
      }
      return clean;
    })
    .join(" ");
}

const UbuntuBadgeSvg: React.FC = () => (
  <svg
    viewBox="0 0 24 24"
    fill="none"
    xmlns="http://www.w3.org/2000/svg"
    className="w-5 h-5"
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

export const TerminalWorkspace: React.FC<TerminalWorkspaceProps> = ({
  tabs,
  activeTabId,
  snippets,
  onTabDisconnected,
  onCloseTabById,
  onRetryConnectSsh,
  onTabCwd,
  tabCwds,
  onFilesDirtyChange,
  registerFilesPanel,
}) => {
  const onTabCwdRef = useRef(onTabCwd);
  onTabCwdRef.current = onTabCwd;
  const hostContainerRef = useRef<HTMLDivElement | null>(null);
  const instancesRef = useRef<Map<string, XtermInstance>>(new Map());
  const pendingOutputRef = useRef<Map<string, string[]>>(new Map());
  const pendingExitRef = useRef<Map<string, string>>(new Map());
  const lastSentSizeRef = useRef<Map<string, string>>(new Map());
  const activeTabIdRef = useRef<string | null>(activeTabId);
  activeTabIdRef.current = activeTabId;

  // Only forward real size changes. ConPTY repaints the whole screen on every
  // resize call (even to the same size), which garbles TUIs like Claude Code
  // mid-render — so redundant resizes must never reach the backend.
  const syncSessionSize = useCallback(
    (sessionId: string, cols: number, rows: number) => {
      const size = `${cols}x${rows}`;
      if (lastSentSizeRef.current.get(sessionId) === size) return;
      lastSentSizeRef.current.set(sessionId, size);
      tauriApi.resizeTerminalSession(sessionId, cols, rows).catch(() => {});
    },
    []
  );

  const [searchOpen, setSearchOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [snippetsOpen, setSnippetsOpen] = useState(false);
  const [showLogsMap, setShowLogsMap] = useState<Record<string, boolean>>({});
  const [toastText, setToastText] = useState<string | null>(null);
  const [isDragOver, setIsDragOver] = useState(false);
  const toastTimerRef = useRef<number | null>(null);
  const lastDropTimestampRef = useRef<number>(0);

  const showToast = useCallback((msg: string, durationMs = 1800) => {
    setToastText(msg);
    if (toastTimerRef.current) {
      window.clearTimeout(toastTimerRef.current);
    }
    toastTimerRef.current = window.setTimeout(() => {
      setToastText(null);
    }, durationMs);
  }, []);

  /**
   * Smart Clipboard Paste for Terminal & Claude Code TUI:
   * - Reads native Windows Clipboard via Rust (`arboard`):
   *   1. Copied files (`CF_HDROP`, e.g. from Greenshot or Explorer) -> pastes formatted path(s)
   *   2. Screenshot bitmap (`CF_DIB` from Greenshot "Auto copy to clipboard" / Snipping Tool) ->
   *      saves to `%TEMP%\terminux_screenshots\greenshot_<hash>.png` and pastes path into Claude TUI
   *   3. Plain text -> pastes text as usual
   */
  const smartPasteIntoTerminal = useCallback(
    async (term: Terminal) => {
      try {
        const payload = await tauriApi.readClipboardForTerminal();
        if (payload.content) {
          term.paste(payload.content);
          term.focus();
          if (payload.kind === "image") {
            showToast("✓ Screenshot pasted from clipboard");
          } else if (payload.kind === "files") {
            showToast("✓ File path pasted");
          }
          return;
        }
      } catch {
        // Fallback to browser clipboard API if native call fails
      }

      try {
        const clipText = await navigator.clipboard.readText();
        if (clipText) {
          term.paste(clipText);
          term.focus();
        }
      } catch {
        // ignore clipboard permission errors
      }
    },
    [showToast]
  );

  // Memoized so unrelated App re-renders (e.g. the 3s port-forward status poll)
  // don't re-run the xterm effect below, which would steal focus from inputs.
  const terminalTabs = useMemo(
    () => tabs.filter((t) => t.kind === "ssh" || t.kind === "local"),
    [tabs]
  );
  const activeTerminalTab = terminalTabs.find((t) => t.id === activeTabId);
  const isVisible = Boolean(activeTerminalTab);
  const isConnectingOrError =
    activeTerminalTab?.status === "connecting" ||
    activeTerminalTab?.status === "error";

  // --- Files panel (one per tab, kept mounted so open files survive tab switches) ---
  // Keyed by the tab's stable filesKey (its id changes when a dropped SSH tab reconnects).
  // A panel stays mounted once opened — closing it only hides it — so open editors and
  // their unsaved drafts are never thrown away by the Files button.
  const [filesOpen, setFilesOpen] = useState<Record<string, boolean>>({});
  const [filesMounted, setFilesMounted] = useState<Record<string, boolean>>({});
  const activeFilesKey = activeTerminalTab ? activeTerminalTab.filesKey ?? activeTerminalTab.id : null;
  const [filesWidth, setFilesWidth] = useState<number>(readStoredWidth);
  const filesRowRef = useRef<HTMLDivElement | null>(null);
  const activeFilesOpen = Boolean(activeFilesKey && filesOpen[activeFilesKey]);
  const activeTarget = useMemo(
    () =>
      activeTerminalTab && activeTerminalTab.status === "connected"
        ? { session_id: activeTerminalTab.id, host_id: activeTerminalTab.hostId ?? null }
        : null,
    [activeTerminalTab?.id, activeTerminalTab?.hostId, activeTerminalTab?.status]
  );
  // Local tabs are polled even with the panel closed so the Files button knows about a
  // nested ssh/wsl; WSL/SSH lookups are heavier and only run while the panel is open.
  const pollContext =
    Boolean(activeTarget) &&
    (activeFilesOpen || (activeTerminalTab?.kind === "local" && activeTerminalTab.shellType !== "wsl"));
  const activeContext = useFilesContext(
    activeTarget,
    activeTabId ? tabCwds?.[activeTabId] : undefined,
    pollContext
  );
  const filesBlocked =
    activeContext?.kind === "nested" || activeContext?.kind === "unsupported"
      ? activeContext.reason ?? "Files isn't available here"
      : null;

  const startFilesResize = (e: React.MouseEvent) => {
    e.preventDefault();
    const row = filesRowRef.current;
    if (!row) return;
    const onMove = (ev: MouseEvent) => {
      const rect = row.getBoundingClientRect();
      const max = Math.max(FILES_WIDTH_MIN, rect.width * 0.7);
      setFilesWidth(Math.round(Math.min(max, Math.max(FILES_WIDTH_MIN, rect.right - ev.clientX))));
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      document.body.style.cursor = "";
      setFilesWidth((w) => {
        try {
          localStorage.setItem(FILES_WIDTH_KEY, String(w));
        } catch {
          // per-viewer convenience only
        }
        return w;
      });
    };
    document.body.style.cursor = "col-resize";
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  // Native OS Drag-and-Drop listener (Greenshot bottom-right popup & Windows Explorer file drops)
  useEffect(() => {
    let unlisten: (() => void) | undefined;

    getCurrentWebview()
      .onDragDropEvent(async (event) => {
        const currentId = activeTabIdRef.current;
        if (!currentId) return;
        const inst = instancesRef.current.get(currentId);
        if (!inst) return;

        const payload = event.payload;
        if (payload.type === "enter" || payload.type === "over") {
          setIsDragOver(true);
        } else if (payload.type === "leave") {
          setIsDragOver(false);
        } else if (payload.type === "drop") {
          setIsDragOver(false);
          lastDropTimestampRef.current = Date.now();

          if (payload.paths && payload.paths.length > 0) {
            const formatted = formatDroppedPathsForTerminal(payload.paths);
            inst.term.paste(formatted);
            inst.term.focus();
            showToast("✓ Dropped screenshot / file into terminal");
          } else {
            // Fallback: if Greenshot dragged a bitmap object without a disk path, paste from clipboard
            await smartPasteIntoTerminal(inst.term);
          }
        }
      })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});

    return () => {
      if (unlisten) unlisten();
    };
  }, [showToast, smartPasteIntoTerminal]);

  // Subscribe to backend terminal events once
  useEffect(() => {
    const unlistenOutPromise = tauriApi.onTerminalOutput((ev) => {
      const inst = instancesRef.current.get(ev.session_id);
      if (inst) {
        inst.term.write(ev.data);
      } else {
        const queued = pendingOutputRef.current.get(ev.session_id) ?? [];
        queued.push(ev.data);
        pendingOutputRef.current.set(ev.session_id, queued);
      }
    });

    const unlistenExitPromise = tauriApi.onTerminalExit((ev) => {
      const inst = instancesRef.current.get(ev.session_id);
      if (inst) {
        inst.term.writeln(
          `\r\n\x1b[38;5;203m[Terminux] ${ev.reason}\x1b[0m\r\n`
        );
      } else {
        pendingExitRef.current.set(ev.session_id, ev.reason);
      }
      onTabDisconnected(ev.session_id, ev.reason);
    });

    return () => {
      unlistenOutPromise.then((fn) => fn());
      unlistenExitPromise.then((fn) => fn());
    };
  }, [onTabDisconnected]);

  // Create or dispose xterm instances only for tabs that have an active session (`status === "connected"` or local)
  useEffect(() => {
    const parentEl = hostContainerRef.current;
    if (!parentEl) return;

    const readyTabs = terminalTabs.filter(
      (t) => t.status !== "connecting" && t.status !== "error"
    );
    const currentIds = new Set(readyTabs.map((t) => t.id));

    for (const [id, inst] of instancesRef.current.entries()) {
      if (!currentIds.has(id)) {
        inst.term.dispose();
        inst.wrapperEl.remove();
        instancesRef.current.delete(id);
        pendingOutputRef.current.delete(id);
        pendingExitRef.current.delete(id);
        lastSentSizeRef.current.delete(id);
      }
    }

    for (const tab of readyTabs) {
      if (!instancesRef.current.has(tab.id)) {
        // Outer wrapper provides generous Termius-style breathing room around the terminal grid
        const wrapperEl = document.createElement("div");
        wrapperEl.className = "w-full h-full px-5 py-4 bg-canvas box-border";
        wrapperEl.style.display = tab.id === activeTabId ? "block" : "none";

        // Inner container measured directly by FitAddon (zero padding so row/col math is exact)
        const innerEl = document.createElement("div");
        innerEl.className = "w-full h-full overflow-hidden bg-canvas";
        wrapperEl.appendChild(innerEl);
        parentEl.appendChild(wrapperEl);

        const term = new Terminal({
          cursorBlink: true,
          cursorStyle: "block",
          rightClickSelectsWord: false,
          fontFamily:
            '"JetBrains Mono", "Cascadia Code", "Fira Code", Consolas, monospace',
          fontSize: 13.5,
          lineHeight: 1.25,
          scrollback: 10000,
          allowProposedApi: true,
          // Warm ANSI palette matching the theme tokens in styles.css
          theme: {
            background: "#262624",
            foreground: "#f0eee6",
            cursor: "#d97757",
            cursorAccent: "#262624",
            selectionBackground: "rgba(217, 119, 87, 0.30)",
            black: "#45433f",
            red: "#d9726b",
            green: "#8fae7b",
            yellow: "#d6a656",
            blue: "#7f9fbf",
            magenta: "#b98bb0",
            cyan: "#7fb3ad",
            white: "#cfccc2",
            brightBlack: "#7a776f",
            brightRed: "#e6928b",
            brightGreen: "#a9c497",
            brightYellow: "#e3bd78",
            brightBlue: "#a3bdd6",
            brightMagenta: "#cfa6c6",
            brightCyan: "#9cc9c3",
            brightWhite: "#faf9f5",
          },
        });

        const fitAddon = new FitAddon();
        const searchAddon = new SearchAddon();

        term.loadAddon(fitAddon);
        term.loadAddon(searchAddon);
        term.open(innerEl);

        // Current-folder reports (OSC 9;9;"<path>") emitted by the prompt hooks
        // installed in pty_manager.rs. Used to prefill "Add to Project".
        const cwdSessionId = tab.id;
        term.parser.registerOscHandler(9, (data) => {
          if (!data.startsWith("9;")) return false;
          const cwd = data.slice(2).replace(/^"(.*)"$/, "$1").trim();
          if (cwd) onTabCwdRef.current?.(cwdSessionId, cwd);
          return true;
        });

        // Flush any output or exit notice that arrived before Xterm mounted
        const queuedOutput = pendingOutputRef.current.get(tab.id);
        if (queuedOutput && queuedOutput.length > 0) {
          for (const chunk of queuedOutput) {
            term.write(chunk);
          }
          pendingOutputRef.current.delete(tab.id);
        }

        const queuedExit = pendingExitRef.current.get(tab.id);
        if (queuedExit) {
          term.writeln(
            `\r\n\x1b[38;5;203m[Terminux] ${queuedExit}\x1b[0m\r\n`
          );
          pendingExitRef.current.delete(tab.id);
        }

        const sessionId = tab.id;
        term.onData((data) => {
          tauriApi.writeTerminalSession(sessionId, data).catch(() => {});
        });

        term.onResize(({ cols, rows }) => {
          syncSessionSize(sessionId, cols, rows);
        });

        // 1. PuTTY / Termius Auto-Copy on Selection
        term.onSelectionChange(() => {
          const sel = term.getSelection();
          if (sel && sel.length > 0) {
            navigator.clipboard.writeText(sel).catch(() => {});
            showToast("✓ Auto-copied", 1200);
          }
        });

        // 2. PuTTY-style Right-Click Instant Paste (supports Text, Files, AND Greenshot Clipboard Screenshots!)
        wrapperEl.addEventListener(
          "contextmenu",
          async (e: MouseEvent) => {
            e.preventDefault();
            e.stopPropagation();
            term.clearSelection();
            await smartPasteIntoTerminal(term);
          },
          true
        );

        // 3. Keyboard shortcuts:
        //    - Ctrl+Shift+C: Copy selection
        //    - Ctrl+V / Ctrl+Shift+V / Alt+V: Smart Paste (Text, File Path, or Greenshot Clipboard Screenshot!)
        term.attachCustomKeyEventHandler((ev: KeyboardEvent) => {
          // xterm.js sends plain Enter for this, so CLIs couldn't tell it from submit
          if (isShiftEnter(ev)) {
            if (ev.type === "keydown") {
              ev.preventDefault();
              tauriApi.writeTerminalSession(sessionId, SHIFT_ENTER_SEQUENCE).catch(() => {});
            }
            return false;
          }

          if (ev.type === "keydown") {
            // Ctrl+Shift+C -> Copy
            if (ev.ctrlKey && ev.shiftKey && (ev.key === "C" || ev.key === "c")) {
              const sel = term.getSelection();
              if (sel) {
                navigator.clipboard.writeText(sel).catch(() => {});
                showToast("✓ Copied", 1200);
              }
              return false;
            }

            // Ctrl+V or Ctrl+Shift+V or Alt+V -> Smart Paste (handles Greenshot clipboard images & text)
            if (
              (ev.ctrlKey && (ev.key === "v" || ev.key === "V")) ||
              (ev.altKey && (ev.key === "v" || ev.key === "V"))
            ) {
              ev.preventDefault();
              smartPasteIntoTerminal(term);
              return false;
            }
          }
          return true;
        });

        requestAnimationFrame(() => {
          try {
            fitAddon.fit();
            syncSessionSize(sessionId, term.cols, term.rows);
            term.focus();
          } catch {
            // ignore
          }
        });

        instancesRef.current.set(tab.id, {
          term,
          fitAddon,
          searchAddon,
          wrapperEl,
        });
      }
    }

    for (const [id, inst] of instancesRef.current.entries()) {
      const isTabVisible = id === activeTabId;
      inst.wrapperEl.style.display = isTabVisible ? "block" : "none";
      if (isTabVisible) {
        requestAnimationFrame(() => {
          try {
            inst.fitAddon.fit();
            syncSessionSize(id, inst.term.cols, inst.term.rows);
            inst.term.focus();
          } catch {
            // ignore
          }
        });
      }
    }
  }, [terminalTabs, activeTabId, showToast, smartPasteIntoTerminal, syncSessionSize]);

  // Resize observer
  useEffect(() => {
    const parentEl = hostContainerRef.current;
    if (!parentEl) return;

    const observer = new ResizeObserver(() => {
      if (!activeTabId) return;
      const inst = instancesRef.current.get(activeTabId);
      if (inst) {
        try {
          inst.fitAddon.fit();
          syncSessionSize(activeTabId, inst.term.cols, inst.term.rows);
        } catch {
          // ignore
        }
      }
    });

    observer.observe(parentEl);
    return () => observer.disconnect();
  }, [activeTabId, syncSessionSize]);

  // HTML5 DOM drop fallback (in case an image blob or text/uri-list is dropped directly)
  const handleHtml5Drop = async (e: React.DragEvent) => {
    e.preventDefault();
    e.stopPropagation();
    setIsDragOver(false);

    // Avoid duplicate handling if Tauri native onDragDropEvent already processed this drop within 250ms
    if (Date.now() - lastDropTimestampRef.current < 250) {
      return;
    }

    if (!activeTabId) return;
    const inst = instancesRef.current.get(activeTabId);
    if (!inst) return;

    const files = e.dataTransfer?.files;
    if (files && files.length > 0) {
      const savedPaths: string[] = [];
      for (let i = 0; i < files.length; i++) {
        const f = files[i];
        const buf = await f.arrayBuffer();
        const bytes = Array.from(new Uint8Array(buf));
        const savedPath = await tauriApi.saveDroppedFileBytes(f.name, bytes);
        savedPaths.push(savedPath);
      }
      if (savedPaths.length > 0) {
        inst.term.paste(savedPaths.join(" "));
        inst.term.focus();
        showToast("✓ Dropped screenshot / file into terminal");
        return;
      }
    }

    await smartPasteIntoTerminal(inst.term);
  };

  const handleRunSnippet = (cmd: string) => {
    if (!activeTabId) return;
    tauriApi.writeTerminalSession(activeTabId, `${cmd}\n`).catch(() => {});
    const inst = instancesRef.current.get(activeTabId);
    inst?.term.focus();
  };

  const handleClearTerminal = () => {
    if (!activeTabId) return;
    const inst = instancesRef.current.get(activeTabId);
    inst?.term.clear();
    inst?.term.focus();
  };

  const handleCopySelection = () => {
    if (!activeTabId) return;
    const inst = instancesRef.current.get(activeTabId);
    const sel = inst?.term.getSelection();
    if (sel) {
      navigator.clipboard.writeText(sel).catch(() => {});
      showToast("✓ Copied", 1200);
    }
  };

  const handleToolbarPaste = async () => {
    if (!activeTabId) return;
    const inst = instancesRef.current.get(activeTabId);
    if (inst) {
      await smartPasteIntoTerminal(inst.term);
    }
  };

  const handleSearch = (e: React.FormEvent) => {
    e.preventDefault();
    if (!activeTabId || !searchQuery) return;
    const inst = instancesRef.current.get(activeTabId);
    inst?.searchAddon.findNext(searchQuery);
  };

  const logsVisible =
    activeTerminalTab &&
    (showLogsMap[activeTerminalTab.id] ||
      activeTerminalTab.status === "error");

  return (
    <div
      className="flex-1 flex flex-col h-full overflow-hidden bg-canvas"
      style={{ display: isVisible ? "flex" : "none" }}
    >
      {/* Termius SSH Connecting / Handshake Screen */}
      {activeTerminalTab && isConnectingOrError && (
        <div className="flex-1 flex flex-col items-center justify-center p-6 bg-canvas select-none">
          <div className="w-full max-w-[420px] space-y-7">
            <div className="flex items-center justify-between gap-4">
              <div className="flex items-center gap-3.5 min-w-0">
                <div className="w-10 h-10 rounded-xl bg-ubuntu flex items-center justify-center shrink-0 shadow-md">
                  <UbuntuBadgeSvg />
                </div>
                <div className="min-w-0">
                  <div className="text-[14px] font-bold text-fg truncate">
                    {activeTerminalTab.customTitle ?? activeTerminalTab.title}
                  </div>
                  <div className="text-[12px] text-muted truncate mt-0.5">
                    SSH {activeTerminalTab.address || "127.0.0.1"}:
                    {activeTerminalTab.port || 22}
                  </div>
                </div>
              </div>

              <button
                onClick={() =>
                  setShowLogsMap((prev) => ({
                    ...prev,
                    [activeTerminalTab.id]: !prev[activeTerminalTab.id],
                  }))
                }
                className="px-3.5 py-2 rounded-lg bg-surface hover:bg-raised-2 text-fg text-xs font-semibold transition cursor-pointer shrink-0"
              >
                {logsVisible ? "Hide logs" : "Show logs"}
              </button>
            </div>

            <div className="flex items-center">
              <div className="relative w-11 h-11 flex items-center justify-center shrink-0">
                <svg
                  className={`w-11 h-11 absolute inset-0 ${
                    activeTerminalTab.status === "connecting"
                      ? "animate-spin"
                      : ""
                  }`}
                  style={{ animationDuration: "1.3s" }}
                  viewBox="0 0 44 44"
                >
                  <circle
                    cx="22"
                    cy="22"
                    r="18"
                    fill="none"
                    stroke={
                      activeTerminalTab.status === "error"
                        ? "var(--color-danger)"
                        : "var(--color-accent)"
                    }
                    strokeWidth="4"
                    strokeLinecap="round"
                    strokeDasharray="78 40"
                  />
                </svg>

                <div
                  className={`w-7 h-7 rounded-full flex items-center justify-center ${
                    activeTerminalTab.status === "error"
                      ? "bg-danger-strong"
                      : "bg-accent"
                  }`}
                >
                  <KeyRound className="w-3.5 h-3.5 text-fg" />
                </div>
              </div>

              <div className="flex-1 h-[2.5px] bg-raised-2 relative overflow-hidden">
                <div
                  className={`h-full transition-all duration-300 ${
                    activeTerminalTab.status === "error"
                      ? "bg-danger"
                      : "bg-accent"
                  }`}
                  style={{
                    width: `${activeTerminalTab.progressPercent ?? 35}%`,
                  }}
                />
              </div>

              <div className="w-7 h-7 rounded-full bg-raised-2 flex items-center justify-center text-[11px] font-mono font-bold text-fg shrink-0">
                &gt;_
              </div>
            </div>

            {logsVisible && (
              <div className="rounded-xl bg-chrome border border-line p-3.5 font-mono text-[11px] text-muted space-y-1.5 max-h-48 overflow-y-auto">
                {(activeTerminalTab.logs ?? []).map((line, idx) => (
                  <div key={idx} className="leading-relaxed">
                    {line}
                  </div>
                ))}
                {activeTerminalTab.errorMsg && (
                  <div className="text-danger-soft font-semibold pt-1">
                    ✗ {activeTerminalTab.errorMsg}
                  </div>
                )}
              </div>
            )}

            <div className="flex items-center gap-2.5">
              <button
                onClick={() => onCloseTabById(activeTerminalTab.id)}
                className="px-4 py-2 rounded-lg bg-surface hover:bg-raised-2 text-fg text-xs font-semibold transition cursor-pointer"
              >
                Close
              </button>

              {activeTerminalTab.status === "error" && onRetryConnectSsh && (
                <button
                  onClick={() => onRetryConnectSsh(activeTerminalTab)}
                  className="px-4 py-2 rounded-lg bg-accent hover:bg-accent-strong text-white text-xs font-semibold flex items-center gap-1.5 transition cursor-pointer"
                >
                  <RotateCw className="w-3.5 h-3.5" />
                  Retry
                </button>
              )}
            </div>
          </div>
        </div>
      )}

      {/* Connected Terminal Toolbar & Xterm.js Canvas */}
      <div
        onDragOver={(e) => {
          e.preventDefault();
          e.dataTransfer.dropEffect = "copy";
          setIsDragOver(true);
        }}
        onDragLeave={(e) => {
          if (e.currentTarget === e.target) {
            setIsDragOver(false);
          }
        }}
        onDrop={handleHtml5Drop}
        className="flex-1 flex flex-col h-full overflow-hidden bg-canvas relative"
        style={{ display: isConnectingOrError ? "none" : "flex" }}
      >
        {/* Drag-and-Drop Overlay for Greenshot Screenshots & Files */}
        {isDragOver && (
          <div className="absolute inset-3 z-40 rounded-2xl bg-accent/10 border-2 border-dashed border-accent-soft/80 backdrop-blur-[1px] pointer-events-none flex flex-col items-center justify-center gap-2">
            <div className="w-11 h-11 rounded-2xl bg-accent/10 border border-accent-soft/40 flex items-center justify-center shadow-lg">
              <ImagePlus className="w-5 h-5 text-accent-soft" />
            </div>
            <div className="text-xs font-semibold text-fg">
              Drop screenshot or file to insert into terminal
            </div>
            <div className="text-[11px] text-accent-soft/80">
              Supports Greenshot, Windows Explorer, and Claude Code TUI
            </div>
          </div>
        )}

        <div className="h-9 px-5 bg-canvas border-b border-line-subtle flex items-center justify-between text-xs shrink-0">
          <div className="flex items-center gap-2 text-soft">
            <TerminalIcon className="w-3.5 h-3.5 text-accent" />
            <span className="font-medium">{activeTerminalTab?.customTitle ?? activeTerminalTab?.title}</span>
            {activeTerminalTab?.subtitle && (
              <span className="text-muted font-mono text-[11px]">
                ({activeTerminalTab.subtitle})
              </span>
            )}
          </div>

          <div className="flex items-center gap-1.5">
            <button
              onClick={() => {
                if (!activeFilesKey) return;
                setFilesMounted((prev) => (prev[activeFilesKey] ? prev : { ...prev, [activeFilesKey]: true }));
                setFilesOpen((prev) => ({ ...prev, [activeFilesKey]: !prev[activeFilesKey] }));
              }}
              disabled={Boolean(filesBlocked) && !activeFilesOpen}
              title={filesBlocked ?? "Browse and edit files in this terminal's folder"}
              className={`px-2.5 py-1 rounded flex items-center gap-1 transition border ${
                activeFilesOpen
                  ? "bg-accent-strong/20 text-accent-soft border-accent/40 cursor-pointer"
                  : filesBlocked
                  ? "text-faint border-transparent cursor-not-allowed"
                  : "hover:bg-surface text-soft border-line cursor-pointer"
              }`}
            >
              <FolderTree className="w-3.5 h-3.5" />
              <span>Files</span>
            </button>

            {searchOpen && (
              <form onSubmit={handleSearch} className="flex items-center gap-1">
                <input
                  type="text"
                  value={searchQuery}
                  onChange={(e) => {
                    setSearchQuery(e.target.value);
                    if (activeTabId && e.target.value) {
                      instancesRef.current
                        .get(activeTabId)
                        ?.searchAddon.findNext(e.target.value);
                    }
                  }}
                  placeholder="Find in terminal..."
                  className="px-2 py-0.5 rounded bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                  autoFocus
                />
                <button
                  type="button"
                  onClick={() => setSearchOpen(false)}
                  className="p-1 text-muted hover:text-fg cursor-pointer"
                >
                  <X className="w-3 h-3" />
                </button>
              </form>
            )}

            <button
              onClick={() => setSearchOpen((v) => !v)}
              className="px-2 py-1 rounded hover:bg-surface text-muted hover:text-fg flex items-center gap-1 transition cursor-pointer"
            >
              <Search className="w-3.5 h-3.5" />
              <span>Search</span>
            </button>

            {toastText && (
              <span className="px-2 py-0.5 rounded bg-ok/20 border border-ok/30 text-ok-soft text-[11px] font-medium animate-fade-in">
                {toastText}
              </span>
            )}

            <button
              onClick={handleCopySelection}
              title="Select text to auto-copy (Ctrl+Shift+C)"
              className="px-2 py-1 rounded hover:bg-surface text-muted hover:text-fg flex items-center gap-1 transition cursor-pointer"
            >
              <Copy className="w-3.5 h-3.5" />
              <span>Copy</span>
            </button>

            <button
              onClick={handleToolbarPaste}
              title="Paste text, file path, or Greenshot screenshot from clipboard (Right-click or Ctrl+V)"
              className="px-2 py-1 rounded hover:bg-surface text-muted hover:text-fg flex items-center gap-1 transition cursor-pointer"
            >
              <ClipboardPaste className="w-3.5 h-3.5" />
              <span>Paste</span>
            </button>

            <button
              onClick={handleClearTerminal}
              className="px-2 py-1 rounded hover:bg-surface text-muted hover:text-fg flex items-center gap-1 transition cursor-pointer"
            >
              <Trash2 className="w-3.5 h-3.5" />
              <span>Clear</span>
            </button>

            <button
              onClick={() => setSnippetsOpen((v) => !v)}
              className={`px-2.5 py-1 rounded flex items-center gap-1 transition cursor-pointer border ${
                snippetsOpen
                  ? "bg-accent-strong/20 text-accent-soft border-accent/40"
                  : "hover:bg-surface text-soft border-line"
              }`}
            >
              <Code2 className="w-3.5 h-3.5 text-accent-soft" />
              <span>Snippets ({snippets.length})</span>
            </button>
          </div>
        </div>

        <div ref={filesRowRef} className="flex-1 flex overflow-hidden relative bg-canvas">
          <div
            ref={hostContainerRef}
            className="flex-1 min-w-0 h-full overflow-hidden bg-canvas"
          />

          {activeFilesOpen && (
            <div
              onMouseDown={startFilesResize}
              title="Drag to resize"
              className="w-1 shrink-0 bg-line-subtle hover:bg-accent/60 cursor-col-resize transition-colors"
            />
          )}
          {terminalTabs
            .filter((t) => filesMounted[t.filesKey ?? t.id])
            .map((t) => {
              const key = t.filesKey ?? t.id;
              const shown = t.id === activeTabId && Boolean(filesOpen[key]);
              return (
                <div
                  key={key}
                  className="h-full shrink-0 overflow-hidden"
                  style={{ width: filesWidth, display: shown ? "block" : "none" }}
                >
                  <FilesPanel
                    ref={(handle) => registerFilesPanel?.(key, handle)}
                    panelKey={key}
                    tab={t}
                    context={t.id === activeTabId ? activeContext : null}
                    visible={shown}
                    onDirtyChange={onFilesDirtyChange ?? noopDirty}
                  />
                </div>
              );
            })}

          {snippetsOpen && (
            <div className="w-72 border-l border-line-subtle bg-canvas flex flex-col h-full shrink-0">
              <div className="p-3 border-b border-line-subtle flex items-center justify-between">
                <span className="text-xs font-semibold text-fg">
                  Quick Snippets
                </span>
                <button
                  onClick={() => setSnippetsOpen(false)}
                  className="text-muted hover:text-fg cursor-pointer"
                >
                  <X className="w-3.5 h-3.5" />
                </button>
              </div>
              <div className="flex-1 overflow-y-auto p-2.5 space-y-2">
                {snippets.map((snip) => (
                  <div
                    key={snip.id}
                    className="p-2.5 rounded-lg bg-surface border border-line hover:border-accent/40 transition"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-xs font-medium text-fg truncate">
                        {snip.label}
                      </span>
                      <button
                        onClick={() => handleRunSnippet(snip.command)}
                        className="px-2 py-0.5 rounded bg-ok-strong/20 hover:bg-ok-strong text-ok-soft hover:text-white text-[10px] font-medium flex items-center gap-1 transition cursor-pointer shrink-0"
                      >
                        <Play className="w-2.5 h-2.5" />
                        Run
                      </button>
                    </div>
                    <pre className="mt-1.5 text-[10px] text-muted font-mono truncate">
                      {snip.command}
                    </pre>
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
