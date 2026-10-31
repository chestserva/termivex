import { useEffect, useState } from "react";
import { tauriApi } from "../services/tauriApi";
import type { FilesContext, FilesTarget } from "../types/models";

const POLL_MS = 1500;

/**
 * What the Files panel can show for a tab, refreshed every 1.5 s while `active`.
 * Local tabs get their folder from the shell's OSC 9;9 reports (`oscCwd`), falling back
 * to the user's home until the first prompt; WSL/SSH folders come from the backend.
 */
export function useFilesContext(
  target: FilesTarget | null,
  oscCwd: string | undefined,
  active: boolean
): FilesContext | null {
  // Tagged with its session so a tab switch never hands the new tab the old tab's folder
  // (or its delete wording) for the render before the first poll lands.
  const [state, setState] = useState<{ sessionId: string; ctx: FilesContext } | null>(null);
  const sessionId = target?.session_id;
  const hostId = target?.host_id;

  useEffect(() => {
    if (!sessionId || !active) return;
    let cancelled = false;
    let inFlight = false;
    const poll = () => {
      // A slow link must not stack requests: skip the tick while one is still running
      if (inFlight) return;
      inFlight = true;
      tauriApi
        .filesContext({ session_id: sessionId, host_id: hostId ?? null })
        .then((next) => {
          if (cancelled) return;
          setState((prev) =>
            prev &&
            prev.sessionId === sessionId &&
            prev.ctx.kind === next.kind &&
            prev.ctx.cwd === next.cwd &&
            prev.ctx.home === next.home &&
            prev.ctx.reason === next.reason
              ? prev
              : { sessionId, ctx: next }
          );
        })
        .catch(() => {})
        .finally(() => {
          inFlight = false;
        });
    };
    poll();
    const timer = setInterval(poll, POLL_MS);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [sessionId, hostId, active]);

  const ctx = state && state.sessionId === sessionId ? state.ctx : null;
  if (!ctx) return null;
  if (ctx.kind === "local") {
    // Windows shells report via OSC 9;9; on Linux the backend reads the shell's folder
    const cwd = oscCwd ?? ctx.cwd ?? ctx.home ?? null;
    return cwd === ctx.cwd ? ctx : { ...ctx, cwd };
  }
  return ctx;
}
