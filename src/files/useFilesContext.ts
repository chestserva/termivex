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
  const [ctx, setCtx] = useState<FilesContext | null>(null);
  const sessionId = target?.session_id;
  const hostId = target?.host_id;

  useEffect(() => {
    setCtx(null);
  }, [sessionId]);

  useEffect(() => {
    if (!sessionId || !active) return;
    let cancelled = false;
    const poll = () => {
      tauriApi
        .filesContext({ session_id: sessionId, host_id: hostId ?? null })
        .then((next) => {
          if (cancelled) return;
          setCtx((prev) =>
            prev &&
            prev.kind === next.kind &&
            prev.cwd === next.cwd &&
            prev.home === next.home &&
            prev.reason === next.reason
              ? prev
              : next
          );
        })
        .catch(() => {});
    };
    poll();
    const timer = setInterval(poll, POLL_MS);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [sessionId, hostId, active]);

  if (!ctx) return null;
  if (ctx.kind === "local") {
    const cwd = oscCwd ?? ctx.home ?? null;
    return cwd === ctx.cwd ? ctx : { ...ctx, cwd };
  }
  return ctx;
}
