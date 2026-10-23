import { useCallback, useEffect, useRef } from "react";
import { tauriApi } from "../services/tauriApi";
import type { FileEntry, FilesContext, FilesTarget, FileStat } from "../types/models";
import type { OpenFile, OpenFilesAction } from "./openFiles";

const POLL_MS: Record<string, number> = { wsl: 2000, ssh: 3000 };

interface FileSyncOptions {
  target: FilesTarget;
  kind: FilesContext["kind"] | undefined;
  visible: boolean;
  openFiles: OpenFile[];
  expandedDirs: string[];
  dispatch: (action: OpenFilesAction) => void;
  bumpTree: () => void;
}

function listingSignature(entries: FileEntry[]): string {
  return entries.map((e) => `${e.name}|${e.is_dir ? 1 : 0}|${e.size}|${e.mtime_ms ?? ""}`).join("\n");
}

/**
 * Keeps the panel in step with changes made outside it (e.g. Claude Code editing files):
 * local tabs use the backend watcher (`files-changed`), WSL polls every 2 s, SSH every 3 s.
 * Only runs for the visible panel.
 */
export function useFileSync({
  target,
  kind,
  visible,
  openFiles,
  expandedDirs,
  dispatch,
  bumpTree,
}: FileSyncOptions) {
  const openRef = useRef(openFiles);
  openRef.current = openFiles;
  const expandedRef = useRef(expandedDirs);
  expandedRef.current = expandedDirs;
  const signaturesRef = useRef<Map<string, string>>(new Map());
  const sessionId = target.session_id;
  const openPathsKey = openFiles.map((f) => f.path).join("\n");
  const expandedKey = expandedDirs.join("\n");

  /** Compare each open file with its disk state; reload or flag as needed. */
  const checkOpenFiles = useCallback(
    async (onlyPaths?: string[]) => {
      const files = openRef.current.filter(
        (f) => !onlyPaths || onlyPaths.some((p) => p.toLowerCase() === f.path.toLowerCase())
      );
      if (files.length === 0) return;
      let stats: FileStat[];
      try {
        stats = await tauriApi.filesStat(target, files.map((f) => f.path));
      } catch {
        return;
      }
      for (const stat of stats) {
        const f = openRef.current.find((o) => o.path === stat.path);
        if (!f) continue;
        if (!stat.exists) {
          if (f.status !== "deleted") dispatch({ type: "diskDeleted", path: f.path });
          continue;
        }
        if (f.status === "deleted" || (stat.mtime_ms ?? null) !== f.mtimeMs || stat.size !== f.size) {
          try {
            const content = await tauriApi.filesRead(target, f.path);
            dispatch({ type: "diskChanged", path: f.path, content });
          } catch {
            // Became binary/too large/unreadable: leave the tab as it is
          }
        }
      }
    },
    [target, dispatch]
  );

  // Local: point the backend watcher at what's visible (keyed on the joined path lists,
  // read through refs, so new-but-equal arrays don't re-register the watcher)
  useEffect(() => {
    if (kind !== "local" || !visible) return;
    tauriApi
      .filesWatch(target, expandedRef.current, openRef.current.map((f) => f.path))
      .catch(() => {});
  }, [kind, visible, target, openPathsKey, expandedKey]);

  useEffect(() => {
    if (kind !== "local" || !visible) return;
    const unlisten = tauriApi.onFilesChanged((ev) => {
      if (ev.session_id !== sessionId) return;
      bumpTree();
      checkOpenFiles(ev.paths);
    });
    return () => {
      unlisten.then((fn) => fn()).catch(() => {});
    };
  }, [kind, visible, sessionId, bumpTree, checkOpenFiles]);

  // WSL / SSH: poll open files and expanded folders
  useEffect(() => {
    const interval = kind ? POLL_MS[kind] : undefined;
    if (!interval || !visible) return;
    let cancelled = false;
    let inFlight = false;
    const dirs = expandedKey ? expandedKey.split("\n") : [];
    const tick = async () => {
      // On a slow link a tick can outlast the interval: never run two at once
      if (inFlight) return;
      inFlight = true;
      try {
        await pollOnce();
      } finally {
        inFlight = false;
      }
    };
    const pollOnce = async () => {
      await checkOpenFiles();
      let changed = false;
      for (const dir of dirs) {
        try {
          const sig = listingSignature(await tauriApi.filesList(target, dir));
          const prev = signaturesRef.current.get(dir);
          signaturesRef.current.set(dir, sig);
          if (prev !== undefined && prev !== sig) changed = true;
        } catch {
          // folder vanished: the tree shows its own error on refresh
          changed = signaturesRef.current.delete(dir) || changed;
        }
      }
      if (changed && !cancelled) bumpTree();
    };
    tick();
    const timer = setInterval(tick, interval);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [kind, visible, sessionId, expandedKey, target, checkOpenFiles, bumpTree]);

  // Coming back to a panel: catch up right away
  useEffect(() => {
    if (visible && kind === "local") checkOpenFiles();
  }, [visible, kind, checkOpenFiles]);
}
