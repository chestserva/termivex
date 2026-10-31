import React, { useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { homeDir, join } from "@tauri-apps/api/path";
import { Check, Download, Eye, EyeOff, Upload, X } from "lucide-react";
import { tauriApi, type VaultTransferSummary } from "../services/tauriApi";

interface VaultTransferDialogProps {
  mode: "export" | "import";
  onImported: () => void;
  onClose: () => void;
}

const FILE_FILTER = [{ name: "Terminux Vault Backup", extensions: ["tvault"] }];

async function defaultBackupPath(): Promise<string> {
  const name = `terminux-vault-${new Date().toISOString().slice(0, 10)}.tvault`;
  try {
    return await join(await homeDir(), name);
  } catch {
    return name;
  }
}

function describe(s: VaultTransferSummary): string[] {
  const parts: [number, string][] = [
    [s.hosts, "hosts"],
    [s.ssh_keys, "SSH keys"],
    [s.groups, "groups"],
    [s.port_forwards, "port forwards"],
    [s.snippets, "snippets"],
    [s.projects, "projects"],
  ];
  return parts.map(([n, label]) => `${n} ${label}`);
}

/** Move the whole vault between machines as one passphrase-encrypted file. */
export const VaultTransferDialog: React.FC<VaultTransferDialogProps> = ({
  mode,
  onImported,
  onClose,
}) => {
  const isExport = mode === "export";
  const [path, setPath] = useState<string | null>(null);
  const [passphrase, setPassphrase] = useState("");
  const [confirm, setConfirm] = useState("");
  const [show, setShow] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<{ summary: VaultTransferSummary; path: string } | null>(null);

  const mismatch = isExport && confirm !== passphrase;
  const canSubmit = passphrase !== "" && !mismatch && (isExport || path !== null) && !busy;

  const chooseImportFile = async () => {
    const picked = await open({ title: "Choose a vault backup", filters: FILE_FILTER });
    if (typeof picked === "string") {
      setPath(picked);
      setError(null);
    }
  };

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!canSubmit) return;
    setBusy(true);
    setError(null);
    try {
      if (isExport) {
        const target = await save({
          title: "Save vault backup",
          defaultPath: await defaultBackupPath(),
          filters: FILE_FILTER,
        });
        if (!target) return; // picker cancelled: stay on this dialog
        setResult({ summary: await tauriApi.exportVault(target, passphrase), path: target });
      } else if (path) {
        const summary = await tauriApi.importVault(path, passphrase);
        setResult({ summary, path });
        onImported();
      }
    } catch (err) {
      setError(String(err).replace(/^Invalid input: /, ""));
    } finally {
      setBusy(false);
    }
  };

  const Icon = isExport ? Download : Upload;
  const field =
    "w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent";

  return (
    <div
      className="fixed inset-0 z-50 bg-black/60 backdrop-blur-xs flex items-center justify-center p-4"
      onKeyDown={(e) => {
        if (e.key === "Escape" && !busy) onClose();
      }}
    >
      <div className="w-full max-w-md rounded-xl bg-canvas border border-line p-5 shadow-2xl">
        <div className="flex items-center justify-between mb-3">
          <h3 className="text-sm font-semibold text-fg flex items-center gap-2">
            <Icon className="w-4 h-4 text-accent-soft" />
            {isExport ? "Export Vault" : "Import Vault"}
          </h3>
          <button onClick={onClose} disabled={busy} className="text-muted hover:text-fg cursor-pointer">
            <X className="w-4 h-4" />
          </button>
        </div>

        {result ? (
          <>
            <div className="p-3 rounded-lg bg-ok/10 border border-ok/30 text-xs text-ok-soft flex gap-2">
              <Check className="w-3.5 h-3.5 mt-0.5 shrink-0" />
              <div className="min-w-0">
                <div className="font-medium">{isExport ? "Backup saved" : "Import finished"}</div>
                <div className="mt-1 text-soft">{describe(result.summary).join(" · ")}</div>
                {!isExport && result.summary.skipped > 0 && (
                  <div className="mt-1 text-muted">
                    {result.summary.skipped} already in this vault, left unchanged
                  </div>
                )}
                {isExport && <div className="mt-1 font-mono text-[11px] text-muted break-all">{result.path}</div>}
              </div>
            </div>
            <div className="flex justify-end pt-4">
              <button
                autoFocus
                onClick={onClose}
                className="px-4 py-1.5 rounded-lg bg-accent-strong hover:bg-accent text-white text-xs font-medium cursor-pointer"
              >
                Done
              </button>
            </div>
          </>
        ) : (
          <form onSubmit={submit} className="space-y-3.5">
            <p className="text-xs text-muted leading-relaxed">
              {isExport
                ? "Saves all hosts, passwords, SSH keys, groups, port forwards, snippets and projects into one encrypted file you can import on another computer."
                : "Adds a backup's hosts, passwords, SSH keys and the rest to this vault. Anything already here is kept unchanged."}
            </p>

            {error && (
              <div className="p-3 rounded-lg bg-danger/15 border border-danger/30 text-xs text-danger-soft">
                {error}
              </div>
            )}

            {!isExport && (
              <div>
                <label className="block text-xs text-soft mb-1">Backup file</label>
                <button
                  type="button"
                  onClick={chooseImportFile}
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line hover:border-line-strong text-xs text-left font-mono truncate cursor-pointer"
                >
                  <span className={path ? "text-fg" : "text-faint"}>{path ?? "Choose a .tvault file…"}</span>
                </button>
              </div>
            )}

            <div>
              <label className="block text-xs text-soft mb-1">Passphrase</label>
              <div className="relative">
                <input
                  type={show ? "text" : "password"}
                  autoFocus
                  value={passphrase}
                  onChange={(e) => setPassphrase(e.target.value)}
                  className={`${field} pr-9`}
                />
                <button
                  type="button"
                  onClick={() => setShow((s) => !s)}
                  title={show ? "Hide" : "Show"}
                  className="absolute right-2 top-1/2 -translate-y-1/2 p-1 text-muted hover:text-fg cursor-pointer"
                >
                  {show ? <EyeOff className="w-3.5 h-3.5" /> : <Eye className="w-3.5 h-3.5" />}
                </button>
              </div>
            </div>

            {isExport && (
              <div>
                <label className="block text-xs text-soft mb-1">Confirm passphrase</label>
                <input
                  type={show ? "text" : "password"}
                  value={confirm}
                  onChange={(e) => setConfirm(e.target.value)}
                  className={field}
                />
                {mismatch && confirm !== "" && (
                  <p className="text-[11px] text-danger-soft mt-1">Passphrases don't match</p>
                )}
                <p className="text-[11px] text-warn-soft mt-2 leading-relaxed">
                  Without this passphrase the backup can't be opened by anyone, including you. Keep it
                  somewhere safe.
                </p>
              </div>
            )}

            <div className="flex justify-end gap-2 pt-1">
              <button
                type="button"
                onClick={onClose}
                disabled={busy}
                className="px-3.5 py-1.5 rounded-lg bg-surface text-soft text-xs cursor-pointer"
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={!canSubmit}
                className="px-4 py-1.5 rounded-lg bg-accent-strong hover:bg-accent text-white text-xs font-medium flex items-center gap-1.5 cursor-pointer disabled:opacity-60 disabled:cursor-default"
              >
                <Icon className="w-3.5 h-3.5" />
                {busy ? "Working…" : isExport ? "Choose location…" : "Import"}
              </button>
            </div>
          </form>
        )}
      </div>
    </div>
  );
};
