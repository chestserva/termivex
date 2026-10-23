import React from "react";
import { AlertTriangle, X } from "lucide-react";

interface UnsavedChangesDialogProps {
  /** Full paths of the unsaved files */
  files: string[];
  saving: boolean;
  onSave: () => void;
  onDiscard: () => void;
  onCancel: () => void;
}

/** Asked before a terminal tab, the window, or an update closes editors with unsaved edits. */
export const UnsavedChangesDialog: React.FC<UnsavedChangesDialogProps> = ({
  files,
  saving,
  onSave,
  onDiscard,
  onCancel,
}) => (
  <div
    className="fixed inset-0 z-[60] bg-black/60 backdrop-blur-xs flex items-center justify-center p-4"
    onKeyDown={(e) => {
      if (e.key === "Escape") onCancel();
    }}
  >
    <div className="w-full max-w-md rounded-xl bg-canvas border border-line p-5 shadow-2xl">
      <div className="flex items-center justify-between mb-3">
        <h3 className="text-sm font-semibold text-fg flex items-center gap-2">
          <AlertTriangle className="w-4 h-4 text-warn" />
          Save changes before closing?
        </h3>
        <button onClick={onCancel} className="text-muted hover:text-fg cursor-pointer">
          <X className="w-4 h-4" />
        </button>
      </div>
      <p className="text-xs text-muted mb-2">
        {files.length === 1 ? "This file has" : `These ${files.length} files have`} unsaved changes:
      </p>
      <ul className="max-h-40 overflow-y-auto rounded-lg bg-chrome border border-line-subtle p-2.5 space-y-1">
        {files.map((f) => (
          <li key={f} className="text-[11px] font-mono text-soft truncate" title={f}>
            {f}
          </li>
        ))}
      </ul>
      <div className="flex justify-end gap-2 pt-4">
        {/* Cancel stays available: a save over a slow SSH link can take a while */}
        <button
          onClick={onCancel}
          className="px-3.5 py-1.5 rounded-lg bg-surface text-soft text-xs cursor-pointer disabled:opacity-50"
        >
          Cancel
        </button>
        <button
          onClick={onDiscard}
          disabled={saving}
          className="px-3.5 py-1.5 rounded-lg bg-surface hover:bg-raised text-danger-soft text-xs cursor-pointer disabled:opacity-50"
        >
          Discard
        </button>
        <button
          autoFocus
          onClick={onSave}
          disabled={saving}
          className="px-4 py-1.5 rounded-lg bg-accent-strong hover:bg-accent text-white text-xs font-medium cursor-pointer disabled:opacity-60"
        >
          {saving ? "Saving…" : "Save"}
        </button>
      </div>
    </div>
  </div>
);
