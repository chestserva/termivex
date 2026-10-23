import React, { useState } from "react";
import { ArrowDown, RotateCw, X } from "lucide-react";
import type { UpdaterState } from "../hooks/useAppUpdater";

interface UpdateButtonProps {
  updater: UpdaterState;
  onInstall: () => void;
}

const RING_RADIUS = 11;
const RING_LENGTH = 2 * Math.PI * RING_RADIUS;

/** Round download badge shown only when an update exists; replaces the old version pill. */
export const UpdateButton: React.FC<UpdateButtonProps> = ({ updater, onInstall }) => {
  const [confirmOpen, setConfirmOpen] = useState(false);

  if (updater.status === "idle") return null;

  const busy = updater.status === "downloading" || updater.status === "installing";
  const isError = updater.status === "error";
  const progress = updater.progress ?? 0;

  const tooltip = isError
    ? `Update failed: ${updater.error ?? "unknown error"}. Click to retry.`
    : updater.status === "downloading"
    ? `Downloading v${updater.version}… ${progress}%`
    : updater.status === "installing"
    ? `Installing v${updater.version}…`
    : `Update v${updater.version} available`;

  return (
    <>
      <button
        onClick={() => !busy && setConfirmOpen(true)}
        title={tooltip}
        aria-label={tooltip}
        className={`relative w-6 h-6 rounded-full flex items-center justify-center transition ${
          busy
            ? "bg-surface cursor-default"
            : isError
            ? "bg-danger/20 text-danger-soft hover:bg-danger/30 cursor-pointer"
            : "bg-accent text-white hover:bg-accent-strong ring-2 ring-accent/25 cursor-pointer"
        }`}
      >
        {busy && (
          <svg className="absolute inset-0 w-6 h-6 -rotate-90" viewBox="0 0 24 24">
            <circle cx="12" cy="12" r={RING_RADIUS} fill="none" strokeWidth="2" className="stroke-line" />
            <circle
              cx="12"
              cy="12"
              r={RING_RADIUS}
              fill="none"
              strokeWidth="2"
              strokeLinecap="round"
              className="stroke-accent transition-[stroke-dashoffset] duration-300"
              strokeDasharray={RING_LENGTH}
              strokeDashoffset={RING_LENGTH * (1 - progress / 100)}
            />
          </svg>
        )}
        {isError ? (
          <RotateCw className="w-3 h-3" />
        ) : (
          <ArrowDown className={`w-3.5 h-3.5 ${busy ? "text-accent-soft" : ""}`} strokeWidth={2.5} />
        )}
      </button>

      {confirmOpen && (
        <div className="fixed inset-0 z-50 bg-black/60 backdrop-blur-xs flex items-center justify-center p-4">
          <div className="w-full max-w-sm rounded-xl bg-canvas border border-line p-5 shadow-2xl">
            <div className="flex items-center justify-between mb-3">
              <h3 className="text-sm font-semibold text-fg">
                Update to v{updater.version}?
              </h3>
              <button
                onClick={() => setConfirmOpen(false)}
                className="text-muted hover:text-fg cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
            <p className="text-xs text-muted leading-relaxed">
              Terminux will download the update, close, and reopen.{" "}
              <span className="text-soft">
                All open terminal tabs and SSH sessions will be closed.
              </span>
            </p>
            {updater.notes && (
              <pre className="mt-3 max-h-32 overflow-y-auto rounded-lg bg-chrome border border-line-subtle p-3 text-[11px] text-soft whitespace-pre-wrap font-sans">
                {updater.notes}
              </pre>
            )}
            <div className="flex justify-end gap-2 pt-4">
              <button
                onClick={() => setConfirmOpen(false)}
                className="px-3.5 py-1.5 rounded-lg bg-surface text-soft text-xs cursor-pointer"
              >
                Later
              </button>
              <button
                onClick={() => {
                  setConfirmOpen(false);
                  onInstall();
                }}
                className="px-4 py-1.5 rounded-lg bg-accent-strong hover:bg-accent text-white text-xs font-medium cursor-pointer"
              >
                Update &amp; Restart
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
};
