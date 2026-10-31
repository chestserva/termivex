import React, { useState } from "react";
import { FolderOpen, X } from "lucide-react";
import type { LocalShell, ProjectInput } from "../types/models";
import { isWindows } from "../platform";

interface ProjectDialogProps {
  title: string;
  initial: ProjectInput;
  onSubmit: (input: ProjectInput) => Promise<void>;
  onClose: () => void;
}

const SHELL_OPTIONS: { id: LocalShell; label: string }[] = [
  { id: "powershell", label: "PowerShell" },
  { id: "cmd", label: "CMD" },
  { id: "wsl", label: "WSL" },
];

export const ProjectDialog: React.FC<ProjectDialogProps> = ({
  title,
  initial,
  onSubmit,
  onClose,
}) => {
  const [name, setName] = useState(initial.name);
  const [path, setPath] = useState(initial.path);
  const [shell, setShell] = useState<LocalShell>(initial.shell);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!name.trim() || !path.trim()) return;
    setSaving(true);
    setErrorMsg(null);
    try {
      await onSubmit({ id: initial.id ?? null, name: name.trim(), path: path.trim(), shell });
    } catch (err) {
      setErrorMsg(String(err));
      setSaving(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 bg-black/60 backdrop-blur-xs flex items-center justify-center p-4"
      onKeyDown={(e) => {
        if (e.key === "Escape") onClose();
      }}
    >
      <div className="w-full max-w-md rounded-xl bg-canvas border border-line p-5 shadow-2xl">
        <div className="flex items-center justify-between mb-4">
          <h3 className="text-sm font-semibold text-fg flex items-center gap-2">
            <FolderOpen className="w-4 h-4 text-accent-soft" />
            {title}
          </h3>
          <button
            onClick={onClose}
            className="text-muted hover:text-fg cursor-pointer"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <form onSubmit={handleSubmit} className="space-y-3.5">
          {errorMsg && (
            <div className="p-3 rounded-lg bg-danger/15 border border-danger/30 text-xs text-danger-soft">
              {errorMsg}
            </div>
          )}

          <div>
            <label className="block text-xs text-soft mb-1">Name</label>
            <input
              type="text"
              required
              autoFocus
              value={name}
              onChange={(e) => setName(e.target.value)}
              onFocus={(e) => e.target.select()}
              placeholder="e.g. terminux-dev"
              className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
            />
          </div>

          <div>
            <label className="block text-xs text-soft mb-1">Folder</label>
            <input
              type="text"
              required
              value={path}
              onChange={(e) => setPath(e.target.value)}
              placeholder={!isWindows ? "/home/you/projects/app" : shell === "wsl" ? "~/projects/app or /mnt/d/app" : "D:\\projects\\app"}
              className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg font-mono focus:outline-none focus:border-accent"
            />
          </div>

          {isWindows && (
            <div>
              <label className="block text-xs text-soft mb-1">Shell</label>
              <div className="grid grid-cols-3 gap-2">
                {SHELL_OPTIONS.map((opt) => (
                  <button
                    key={opt.id}
                    type="button"
                    onClick={() => setShell(opt.id)}
                    className={`py-2 rounded-lg border text-xs font-medium transition cursor-pointer ${
                      shell === opt.id
                        ? "bg-accent/10 border-accent text-accent-soft"
                        : "bg-chrome border-line text-muted hover:text-fg hover:border-line-strong"
                    }`}
                  >
                    {opt.label}
                  </button>
                ))}
              </div>
            </div>
          )}

          <div className="flex justify-end gap-2 pt-2">
            <button
              type="button"
              onClick={onClose}
              className="px-3.5 py-1.5 rounded-lg bg-surface text-soft text-xs cursor-pointer"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={saving}
              className="px-4 py-1.5 rounded-lg bg-accent-strong hover:bg-accent text-white text-xs font-medium cursor-pointer disabled:opacity-60"
            >
              Save Project
            </button>
          </div>
        </form>
      </div>
    </div>
  );
};
