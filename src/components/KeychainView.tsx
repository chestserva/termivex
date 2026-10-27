import React, { useState } from "react";
import {
  KeyRound,
  Plus,
  Upload,
  Copy,
  Check,
  Trash2,
  Shield,
  Fingerprint,
  X,
  Download,
  Archive,
} from "lucide-react";
import { save, open } from "@tauri-apps/plugin-dialog";
import { homeDir, join } from "@tauri-apps/api/path";
import type { SshKeyRecord } from "../types/models";
import { tauriApi } from "../services/tauriApi";
import { keyFileName } from "../files/keyFileName";
import { ExportKeyDialog } from "./ExportKeyDialog";

interface KeychainViewProps {
  keys: SshKeyRecord[];
  onGenerateKey: (
    label: string,
    algorithm: string,
    comment: string
  ) => Promise<void>;
  onImportKey: (
    label: string,
    privateKeyPem: string,
    passphrase?: string | null
  ) => Promise<void>;
  onDeleteKey: (id: string) => Promise<void>;
}

export const KeychainView: React.FC<KeychainViewProps> = ({
  keys,
  onGenerateKey,
  onImportKey,
  onDeleteKey,
}) => {
  const [genModalOpen, setGenModalOpen] = useState(false);
  const [importModalOpen, setImportModalOpen] = useState(false);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  // Generate Form
  const [genLabel, setGenLabel] = useState("");
  const [genAlg, setGenAlg] = useState("ed25519");
  const [genComment, setGenComment] = useState("terminux@vault");

  // Import Form
  const [impLabel, setImpLabel] = useState("");
  const [impPem, setImpPem] = useState("");
  const [impPass, setImpPass] = useState("");

  // Export / backup to OpenSSH files (works outside Terminux, e.g. key-only servers)
  const [exportTarget, setExportTarget] = useState<SshKeyRecord | "all" | null>(null);
  const [exportNotice, setExportNotice] = useState<{ text: string; hint?: string } | null>(null);

  const exportOne = async (key: SshKeyRecord, passphrase: string | null) => {
    let defaultPath: string | undefined;
    try {
      defaultPath = await join(await homeDir(), ".ssh", keyFileName(key.label));
    } catch {
      defaultPath = keyFileName(key.label);
    }
    const path = await save({ title: `Export private key "${key.label}"`, defaultPath });
    if (!path) return; // picker cancelled: keep the dialog open
    const publicPath = await tauriApi.exportSshKey(key.id, path, passphrase);
    setExportTarget(null);
    setExportNotice({
      text: `Saved ${path} and ${publicPath}`,
      hint: `ssh -i "${path}" user@your-server`,
    });
  };

  const backupAll = async (passphrase: string | null) => {
    const dir = await open({ directory: true, title: "Choose where to save the key backup" });
    if (!dir || Array.isArray(dir)) return;
    const result = await tauriApi.backupSshKeys(dir, passphrase);
    setExportTarget(null);
    setExportNotice({ text: `Backed up ${result.count} key${result.count === 1 ? "" : "s"} to ${result.folder}` });
  };

  const handleCopyPublicKey = (key: SshKeyRecord) => {
    navigator.clipboard.writeText(key.public_key);
    setCopiedId(key.id);
    setTimeout(() => setCopiedId(null), 2000);
  };

  const handleGenerate = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!genLabel.trim()) return;
    setBusy(true);
    setErrorMsg(null);
    try {
      await onGenerateKey(genLabel.trim(), genAlg, genComment.trim());
      setGenLabel("");
      setGenModalOpen(false);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleImport = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!impLabel.trim() || !impPem.trim()) return;
    setBusy(true);
    setErrorMsg(null);
    try {
      await onImportKey(impLabel.trim(), impPem.trim(), impPass || null);
      setImpLabel("");
      setImpPem("");
      setImpPass("");
      setImportModalOpen(false);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex-1 flex flex-col h-full overflow-hidden bg-canvas">
      {/* Header */}
      <div className="px-6 py-4 border-b border-line bg-canvas flex items-center justify-between">
        <div>
          <h1 className="text-base font-semibold text-fg flex items-center gap-2">
            <KeyRound className="w-4 h-4 text-warn-soft" />
            SSH Keychain &amp; Cryptographic Identity Vault
          </h1>
          <p className="text-xs text-muted mt-0.5">
            Generate Ed25519 / ECDSA / RSA keypairs or import existing OpenSSH
            private keys. All private keys are encrypted at rest with
            ChaCha20-Poly1305.
          </p>
        </div>

        <div className="flex items-center gap-2">
          <button
            onClick={() => setExportTarget("all")}
            disabled={keys.length === 0}
            title="Save every key as OpenSSH files (backup)"
            className="px-3 py-1.5 rounded-lg bg-surface hover:bg-raised text-fg border border-line text-xs font-medium flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50 disabled:cursor-default"
          >
            <Archive className="w-3.5 h-3.5 text-accent-soft" />
            Backup All Keys
          </button>

          <button
            onClick={() => {
              setErrorMsg(null);
              setImportModalOpen(true);
            }}
            className="px-3 py-1.5 rounded-lg bg-surface hover:bg-raised text-fg border border-line text-xs font-medium flex items-center gap-1.5 transition cursor-pointer"
          >
            <Upload className="w-3.5 h-3.5 text-accent-soft" />
            Import Private Key
          </button>

          <button
            onClick={() => {
              setErrorMsg(null);
              setGenModalOpen(true);
            }}
            className="px-3.5 py-1.5 rounded-lg bg-accent-strong hover:bg-accent text-white text-xs font-medium flex items-center gap-1.5 transition cursor-pointer"
          >
            <Plus className="w-3.5 h-3.5" />
            Generate SSH Key
          </button>
        </div>
      </div>

      {exportNotice && (
        <div className="mx-6 mt-4 px-3.5 py-2.5 rounded-lg bg-ok/10 border border-ok/30 text-xs text-ok-soft flex items-start gap-3">
          <Download className="w-3.5 h-3.5 mt-0.5 shrink-0" />
          <div className="flex-1 min-w-0">
            <div className="break-all">{exportNotice.text}</div>
            {exportNotice.hint && (
              <code className="block mt-1 text-[11px] text-soft break-all">{exportNotice.hint}</code>
            )}
          </div>
          <button onClick={() => setExportNotice(null)} className="cursor-pointer hover:text-fg">
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {/* Keys List */}
      <div className="flex-1 overflow-y-auto p-6">
        {keys.length === 0 ? (
          <div className="h-64 rounded-xl border border-dashed border-line bg-surface/50 flex flex-col items-center justify-center text-center p-6">
            <KeyRound className="w-8 h-8 text-warn-soft/70 mb-2" />
            <h3 className="text-sm font-semibold text-fg">
              No SSH Keys in Keychain
            </h3>
            <p className="text-xs text-muted max-w-md mt-1">
              Generate a new Ed25519 keypair in one click or import your
              existing <code>id_ed25519</code> / <code>id_rsa</code> private
              key.
            </p>
          </div>
        ) : (
          <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
            {keys.map((item) => (
              <div
                key={item.id}
                className="rounded-xl bg-surface border border-line p-4 flex flex-col justify-between gap-3"
              >
                <div className="flex items-start justify-between gap-3">
                  <div className="flex items-center gap-2.5">
                    <div className="w-9 h-9 rounded-lg bg-warn/10 border border-warn/25 flex items-center justify-center">
                      <KeyRound className="w-4 h-4 text-warn-soft" />
                    </div>
                    <div>
                      <div className="flex items-center gap-2">
                        <h3 className="text-sm font-semibold text-fg">
                          {item.label}
                        </h3>
                        <span className="px-2 py-0.5 rounded text-[10px] font-mono uppercase bg-accent/15 text-accent-soft border border-accent/30">
                          {item.algorithm}
                        </span>
                      </div>
                      <div className="flex items-center gap-1.5 text-[11px] text-muted font-mono mt-0.5">
                        <Fingerprint className="w-3 h-3 text-faint shrink-0" />
                        <span className="truncate">{item.fingerprint}</span>
                      </div>
                    </div>
                  </div>

                  <button
                    onClick={() => onDeleteKey(item.id)}
                    className="p-1.5 rounded-lg hover:bg-danger/15 text-muted hover:text-danger-soft transition cursor-pointer"
                    title="Delete Key"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                </div>

                {/* Public Key Preview */}
                <div className="p-2.5 rounded-lg bg-chrome border border-line font-mono text-[11px] text-muted truncate">
                  {item.public_key}
                </div>

                <div className="flex items-center justify-between gap-2 pt-1">
                  <span className="text-[11px] text-ok-soft flex items-center gap-1">
                    <Shield className="w-3 h-3" />
                    Private key encrypted in Vault
                  </span>

                  <div className="flex items-center gap-2">
                  <button
                    onClick={() => setExportTarget(item)}
                    title="Save the private key as an OpenSSH file"
                    className="px-3 py-1.5 rounded-lg bg-surface hover:bg-raised text-fg border border-line text-xs font-medium flex items-center gap-1.5 transition cursor-pointer"
                  >
                    <Download className="w-3.5 h-3.5" />
                    Export
                  </button>
                  <button
                    onClick={() => handleCopyPublicKey(item)}
                    className="px-3 py-1.5 rounded-lg bg-raised-2 hover:bg-raised-2 text-fg border border-line-strong text-xs font-medium flex items-center gap-1.5 transition cursor-pointer"
                  >
                    {copiedId === item.id ? (
                      <>
                        <Check className="w-3.5 h-3.5 text-ok-soft" />
                        Copied Public Key
                      </>
                    ) : (
                      <>
                        <Copy className="w-3.5 h-3.5" />
                        Copy Public Key
                      </>
                    )}
                  </button>
                  </div>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>

      {exportTarget && (
        <ExportKeyDialog
          title={exportTarget === "all" ? "Backup All Keys" : `Export "${exportTarget.label}"`}
          subject={
            exportTarget === "all"
              ? `all ${keys.length} key${keys.length === 1 ? "" : "s"}`
              : exportTarget.label
          }
          keepsOriginalPassphrase={
            exportTarget === "all" ? keys.some((k) => k.has_passphrase) : exportTarget.has_passphrase
          }
          actionLabel={exportTarget === "all" ? "Choose folder…" : "Choose location…"}
          onExport={(passphrase) =>
            exportTarget === "all" ? backupAll(passphrase) : exportOne(exportTarget, passphrase)
          }
          onClose={() => setExportTarget(null)}
        />
      )}

      {/* Generate SSH Key Modal */}
      {genModalOpen && (
        <div className="fixed inset-0 z-50 bg-black/60 backdrop-blur-xs flex items-center justify-center p-4">
          <div className="w-full max-w-md rounded-xl bg-canvas border border-line p-5 shadow-2xl">
            <div className="flex items-center justify-between mb-4">
              <h3 className="text-sm font-semibold text-fg">
                Generate New SSH Keypair
              </h3>
              <button
                onClick={() => setGenModalOpen(false)}
                className="text-muted hover:text-fg cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
            <form onSubmit={handleGenerate} className="space-y-3.5">
              {errorMsg && (
                <div className="p-2.5 rounded bg-danger/15 border border-danger/30 text-xs text-danger-soft">
                  {errorMsg}
                </div>
              )}
              <div>
                <label className="block text-xs text-soft mb-1">
                  Key Label
                </label>
                <input
                  type="text"
                  required
                  value={genLabel}
                  onChange={(e) => setGenLabel(e.target.value)}
                  placeholder="e.g. Workstation / Production Key"
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                />
              </div>
              <div>
                <label className="block text-xs text-soft mb-1">
                  Cryptographic Algorithm
                </label>
                <select
                  value={genAlg}
                  onChange={(e) => setGenAlg(e.target.value)}
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                >
                  <option value="ed25519">
                    Ed25519 (Recommended - Fast &amp; Modern)
                  </option>
                  <option value="ecdsa">ECDSA NIST P-256</option>
                  <option value="rsa">RSA SHA-512</option>
                </select>
              </div>
              <div>
                <label className="block text-xs text-soft mb-1">
                  Key Comment
                </label>
                <input
                  type="text"
                  value={genComment}
                  onChange={(e) => setGenComment(e.target.value)}
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg font-mono focus:outline-none focus:border-accent"
                />
              </div>
              <div className="flex justify-end gap-2 pt-2">
                <button
                  type="button"
                  onClick={() => setGenModalOpen(false)}
                  className="px-3.5 py-1.5 rounded-lg bg-surface text-soft text-xs cursor-pointer"
                >
                  Cancel
                </button>
                <button
                  type="submit"
                  disabled={busy}
                  className="px-4 py-1.5 rounded-lg bg-accent-strong hover:bg-accent text-white text-xs font-medium cursor-pointer"
                >
                  {busy ? "Generating..." : "Generate Keypair"}
                </button>
              </div>
            </form>
          </div>
        </div>
      )}

      {/* Import Private Key Modal */}
      {importModalOpen && (
        <div className="fixed inset-0 z-50 bg-black/60 backdrop-blur-xs flex items-center justify-center p-4">
          <div className="w-full max-w-lg rounded-xl bg-canvas border border-line p-5 shadow-2xl">
            <div className="flex items-center justify-between mb-4">
              <h3 className="text-sm font-semibold text-fg">
                Import Existing Private Key (PEM / OpenSSH)
              </h3>
              <button
                onClick={() => setImportModalOpen(false)}
                className="text-muted hover:text-fg cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
            <form onSubmit={handleImport} className="space-y-3.5">
              {errorMsg && (
                <div className="p-2.5 rounded bg-danger/15 border border-danger/30 text-xs text-danger-soft">
                  {errorMsg}
                </div>
              )}
              <div>
                <label className="block text-xs text-soft mb-1">
                  Key Label
                </label>
                <input
                  type="text"
                  required
                  value={impLabel}
                  onChange={(e) => setImpLabel(e.target.value)}
                  placeholder="e.g. AWS Bastion Key"
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                />
              </div>
              <div>
                <label className="block text-xs text-soft mb-1">
                  Private Key (OpenSSH / PEM)
                </label>
                <textarea
                  rows={6}
                  required
                  value={impPem}
                  onChange={(e) => setImpPem(e.target.value)}
                  placeholder="-----BEGIN OPENSSH PRIVATE KEY-----..."
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg font-mono focus:outline-none focus:border-accent"
                />
              </div>
              <div>
                <label className="block text-xs text-soft mb-1">
                  Key Passphrase (Optional, if key is encrypted)
                </label>
                <input
                  type="password"
                  value={impPass}
                  onChange={(e) => setImpPass(e.target.value)}
                  placeholder="Leave blank if unencrypted"
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                />
              </div>
              <div className="flex justify-end gap-2 pt-2">
                <button
                  type="button"
                  onClick={() => setImportModalOpen(false)}
                  className="px-3.5 py-1.5 rounded-lg bg-surface text-soft text-xs cursor-pointer"
                >
                  Cancel
                </button>
                <button
                  type="submit"
                  disabled={busy}
                  className="px-4 py-1.5 rounded-lg bg-accent-strong hover:bg-accent text-white text-xs font-medium cursor-pointer"
                >
                  {busy ? "Importing..." : "Import to Vault"}
                </button>
              </div>
            </form>
          </div>
        </div>
      )}
    </div>
  );
};
