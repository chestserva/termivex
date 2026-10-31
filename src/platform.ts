import type { LocalShell } from "./types/models";

export const isWindows = typeof navigator !== "undefined" && navigator.userAgent.includes("Windows");

/** The shell a plain "new terminal" opens: PowerShell on Windows, the login shell on Linux. */
export const DEFAULT_SHELL: LocalShell = isWindows ? "powershell" : "system";

/** What the OS calls the place deleted files go. */
export const TRASH_NAME = isWindows ? "Recycle Bin" : "Trash";
