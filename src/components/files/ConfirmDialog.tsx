import React from "react";
import { X } from "lucide-react";

interface ConfirmDialogProps {
  title: string;
  message: React.ReactNode;
  confirmLabel: string;
  danger?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
  /** Optional middle action, e.g. "Discard" next to "Save" */
  secondaryLabel?: string;
  onSecondary?: () => void;
}

/** Same modal look as ProjectDialog / Snippets. Escape cancels, Enter confirms. */
export const ConfirmDialog: React.FC<ConfirmDialogProps> = ({
  title,
  message,
  confirmLabel,
  danger,
  onConfirm,
  onCancel,
  secondaryLabel,
  onSecondary,
}) => (
  <div
    className="fixed inset-0 z-50 bg-black/60 backdrop-blur-xs flex items-center justify-center p-4"
    onKeyDown={(e) => {
      if (e.key === "Escape") onCancel();
    }}
  >
    <div className="w-full max-w-sm rounded-xl bg-canvas border border-line p-5 shadow-2xl">
      <div className="flex items-center justify-between mb-3">
        <h3 className="text-sm font-semibold text-fg">{title}</h3>
        <button onClick={onCancel} className="text-muted hover:text-fg cursor-pointer">
          <X className="w-4 h-4" />
        </button>
      </div>
      <div className="text-xs text-muted leading-relaxed">{message}</div>
      <div className="flex justify-end gap-2 pt-4">
        <button
          onClick={onCancel}
          className="px-3.5 py-1.5 rounded-lg bg-surface text-soft text-xs cursor-pointer"
        >
          Cancel
        </button>
        {secondaryLabel && onSecondary && (
          <button
            onClick={onSecondary}
            className="px-3.5 py-1.5 rounded-lg bg-surface hover:bg-raised text-danger-soft text-xs cursor-pointer"
          >
            {secondaryLabel}
          </button>
        )}
        <button
          autoFocus
          onClick={onConfirm}
          className={`px-4 py-1.5 rounded-lg text-white text-xs font-medium cursor-pointer ${
            danger ? "bg-danger-strong hover:bg-danger" : "bg-accent-strong hover:bg-accent"
          }`}
        >
          {confirmLabel}
        </button>
      </div>
    </div>
  </div>
);
