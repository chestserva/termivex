import { useCallback, useEffect, useRef, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";

const CHECK_INTERVAL_MS = 6 * 60 * 60 * 1000;

export interface UpdaterState {
  status: "idle" | "available" | "downloading" | "installing" | "error";
  version?: string;
  notes?: string;
  progress?: number; // 0-100 while downloading
  error?: string;
}

/**
 * Checks the R2 update feed (tauri.conf.json > plugins.updater) on startup and
 * every 6 hours. Lives at App level so a download keeps going while the
 * sidebar (which shows the update button) is hidden behind a terminal tab.
 */
/**
 * `beforeInstall` runs when the user confirms an update; returning false (e.g. they
 * cancelled the unsaved-files prompt) aborts before anything is downloaded.
 */
export function useAppUpdater(beforeInstall?: () => Promise<boolean>) {
  const beforeInstallRef = useRef(beforeInstall);
  beforeInstallRef.current = beforeInstall;
  const updateRef = useRef<Update | null>(null);
  const [state, setState] = useState<UpdaterState>({ status: "idle" });
  const [appVersion, setAppVersion] = useState<string | undefined>();

  useEffect(() => {
    getVersion().then(setAppVersion).catch(() => {});
  }, []);

  const checkNow = useCallback(async () => {
    try {
      const update = await check();
      if (!update) return;
      if (updateRef.current && updateRef.current !== update) {
        await updateRef.current.close().catch(() => {});
      }
      updateRef.current = update;
      setState((prev) =>
        prev.status === "downloading" || prev.status === "installing"
          ? prev
          : { status: "available", version: update.version, notes: update.body }
      );
    } catch {
      // Offline, feed not published yet, or dev build: stay quiet and retry next interval.
    }
  }, []);

  useEffect(() => {
    checkNow();
    const timer = setInterval(checkNow, CHECK_INTERVAL_MS);
    return () => clearInterval(timer);
  }, [checkNow]);

  const installUpdate = useCallback(async () => {
    const update = updateRef.current;
    if (!update) return;
    if (beforeInstallRef.current && !(await beforeInstallRef.current())) return;
    let total = 0;
    let downloaded = 0;
    setState((prev) => ({ ...prev, status: "downloading", progress: 0, error: undefined }));
    try {
      await update.download((event) => {
        if (event.event === "Started") {
          total = event.data.contentLength ?? 0;
        } else if (event.event === "Progress") {
          downloaded += event.data.chunkLength;
          if (total > 0) {
            const progress = Math.min(100, Math.round((downloaded / total) * 100));
            setState((prev) => (prev.progress === progress ? prev : { ...prev, progress }));
          }
        }
      });
      // Edits made while downloading would be killed by the installer: ask again now
      if (beforeInstallRef.current && !(await beforeInstallRef.current())) {
        setState((prev) => ({ ...prev, status: "available", progress: undefined }));
        return;
      }
      setState((prev) => ({ ...prev, status: "installing", progress: 100 }));
      await update.install();
      // On Windows the NSIS installer closes and reopens the app itself; this is the fallback.
      await relaunch();
    } catch (err) {
      setState((prev) => ({ ...prev, status: "error", error: String(err) }));
    }
  }, []);

  return { updater: state, installUpdate, appVersion };
}
