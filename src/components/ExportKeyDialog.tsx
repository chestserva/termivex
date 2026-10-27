import React, { useState } from "react";
import { Download, Eye, EyeOff, X } from "lucide-react";

interface ExportKeyDialogProps {
  title: string;
  /** What is being exported, e.g. "adam" or "3 keys" */
  subject: string;
  /** Some exported key was imported with its own passphrase */
  keepsOriginalPassphrase: boolean;
  actionLabel: string;
  onExport: (passphrase: string | null) => Promise<void>;
  onClose: () => void;
}

/** Asks for an optional passphrase, then hands off to the native Save As / folder picker. */
export const ExportKeyDialog: React.FC<ExportKeyDialogProps> = ({
  title,
  subject,
  keepsOriginalPassphrase,
  actionLabel,
  onExport,
  onClose,
}) => {
  const [passphrase, setPassphrase] = useState("");
  const [confirm, setConfirm] = useState("");
  const [show, setShow] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const mismatch = passphrase !== "" && confirm !== passphrase;

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (mismatch) return;
    setBusy(true);
    setError(null);
    try {
      // Resolves without closing when the user cancels the Save As / folder picker
      await onExport(passphrase || null);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const input =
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
            <Download className="w-4 h-4 text-accent-soft" />
            {title}
          </h3>
          <button onClick={onClose} disabled={busy} className="text-muted hover:text-fg cursor-pointer">
            <X className="w-4 h-4" />
          </button>
        </div>

        <p className="text-xs text-muted leading-relaxed mb-4">
          Saves <span className="text-soft font-medium">{subject}</span> as standard OpenSSH files
          (private key + <code>.pub</code>) that work with <code>ssh -i</code>, VS Code and other
          tools. Keep them somewhere safe — anyone with the private key file can log in as you.
        </p>

        <form onSubmit={submit} className="space-y-3.5">
          {error && (
            <div className="p-3 rounded-lg bg-danger/15 border border-danger/30 text-xs text-danger-soft">
              {error}
            </div>
          )}

          <div>
            <label className="block text-xs text-soft mb-1">
              Passphrase <span className="text-faint">(optional, recommended)</span>
            </label>
            <div className="relative">
              <input
                type={show ? "text" : "password"}
                autoFocus
                value={passphrase}
                onChange={(e) => setPassphrase(e.target.value)}
                placeholder="Leave empty to export without a passphrase"
                className={`${input} pr-9`}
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

          {passphrase !== "" && (
            <div>
              <label className="block text-xs text-soft mb-1">Confirm passphrase</label>
              <input
                type={show ? "text" : "password"}
                value={confirm}
                onChange={(e) => setConfirm(e.target.value)}
                className={`${input} ${mismatch && confirm !== "" ? "border-danger" : ""}`}
              />
              {mismatch && confirm !== "" && (
                <p className="text-[11px] text-danger-soft mt-1">Passphrases don't match</p>
              )}
            </div>
          )}

          <p className="text-[11px] text-faint leading-relaxed">
            {passphrase
              ? "ssh will ask for this passphrase each time the key is used."
              : keepsOriginalPassphrase
              ? "Keys you imported with a passphrase keep their original passphrase; keys without one are saved unencrypted."
              : "The key will be saved unencrypted — it can be used without typing anything."}
          </p>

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
              disabled={busy || mismatch}
              className="px-4 py-1.5 rounded-lg bg-accent-strong hover:bg-accent text-white text-xs font-medium flex items-center gap-1.5 cursor-pointer disabled:opacity-60"
            >
              <Download className="w-3.5 h-3.5" />
              {busy ? "Saving…" : actionLabel}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
};
