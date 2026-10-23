import React, { useState } from "react";
import { Code2, Plus, Play, Trash2, Copy, Check, X } from "lucide-react";
import type { SnippetRecord } from "../types/models";

interface SnippetsViewProps {
  snippets: SnippetRecord[];
  onSaveSnippet: (payload: {
    id?: string | null;
    label: string;
    command: string;
    category: string;
  }) => Promise<void>;
  onDeleteSnippet: (id: string) => Promise<void>;
  onRunInActiveTerminal: (command: string) => void;
  hasActiveTerminal: boolean;
}

export const SnippetsView: React.FC<SnippetsViewProps> = ({
  snippets,
  onSaveSnippet,
  onDeleteSnippet,
  onRunInActiveTerminal,
  hasActiveTerminal,
}) => {
  const [modalOpen, setModalOpen] = useState(false);
  const [label, setLabel] = useState("");
  const [command, setCommand] = useState("");
  const [category, setCategory] = useState("Diagnostics");
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!label.trim() || !command.trim()) return;
    await onSaveSnippet({
      id: null,
      label: label.trim(),
      command: command.trim(),
      category: category.trim() || "General",
    });
    setLabel("");
    setCommand("");
    setModalOpen(false);
  };

  return (
    <div className="flex-1 flex flex-col h-full overflow-hidden bg-canvas">
      <div className="px-6 py-4 border-b border-line bg-canvas flex items-center justify-between">
        <div>
          <h1 className="text-base font-semibold text-fg flex items-center gap-2">
            <Code2 className="w-4 h-4 text-accent-soft" />
            Command Snippets Library
          </h1>
          <p className="text-xs text-muted mt-0.5">
            Save frequently used shell commands and server administration
            scripts to execute in a single click.
          </p>
        </div>

        <button
          onClick={() => setModalOpen(true)}
          className="px-3.5 py-1.5 rounded-lg bg-accent-strong hover:bg-accent text-white text-xs font-medium flex items-center gap-1.5 transition cursor-pointer"
        >
          <Plus className="w-3.5 h-3.5" />
          New Snippet
        </button>
      </div>

      <div className="flex-1 overflow-y-auto p-6">
        <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
          {snippets.map((snip) => (
            <div
              key={snip.id}
              className="rounded-xl bg-surface border border-line p-4 flex flex-col justify-between gap-3"
            >
              <div>
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <span className="px-2 py-0.5 rounded text-[10px] font-medium bg-accent/15 text-accent-soft border border-accent/30">
                      {snip.category}
                    </span>
                    <h3 className="text-sm font-semibold text-fg">
                      {snip.label}
                    </h3>
                  </div>

                  <button
                    onClick={() => onDeleteSnippet(snip.id)}
                    className="p-1 rounded hover:bg-danger/15 text-muted hover:text-danger-soft transition cursor-pointer"
                    title="Delete Snippet"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                </div>

                <pre className="mt-2.5 p-2.5 rounded-lg bg-chrome border border-line text-xs font-mono text-ok-soft overflow-x-auto">
                  {snip.command}
                </pre>
              </div>

              <div className="flex items-center justify-end gap-2">
                <button
                  onClick={() => {
                    navigator.clipboard.writeText(snip.command);
                    setCopiedId(snip.id);
                    setTimeout(() => setCopiedId(null), 1500);
                  }}
                  className="px-2.5 py-1.5 rounded-lg bg-raised-2 hover:bg-raised-2 text-fg text-xs flex items-center gap-1 transition cursor-pointer"
                >
                  {copiedId === snip.id ? (
                    <>
                      <Check className="w-3.5 h-3.5 text-ok-soft" />
                      Copied
                    </>
                  ) : (
                    <>
                      <Copy className="w-3.5 h-3.5" />
                      Copy
                    </>
                  )}
                </button>

                {hasActiveTerminal && (
                  <button
                    onClick={() => onRunInActiveTerminal(snip.command)}
                    className="px-3 py-1.5 rounded-lg bg-ok-strong/20 hover:bg-ok-strong text-ok-soft hover:text-white border border-ok/30 text-xs font-medium flex items-center gap-1 transition cursor-pointer"
                  >
                    <Play className="w-3.5 h-3.5" />
                    Run in Active Tab
                  </button>
                )}
              </div>
            </div>
          ))}
        </div>
      </div>

      {modalOpen && (
        <div className="fixed inset-0 z-50 bg-black/60 backdrop-blur-xs flex items-center justify-center p-4">
          <div className="w-full max-w-md rounded-xl bg-canvas border border-line p-5 shadow-2xl">
            <div className="flex items-center justify-between mb-4">
              <h3 className="text-sm font-semibold text-fg">
                Add Command Snippet
              </h3>
              <button
                onClick={() => setModalOpen(false)}
                className="text-muted hover:text-fg cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
            <form onSubmit={handleSubmit} className="space-y-3.5">
              <div>
                <label className="block text-xs text-soft mb-1">
                  Snippet Name
                </label>
                <input
                  type="text"
                  required
                  value={label}
                  onChange={(e) => setLabel(e.target.value)}
                  placeholder="e.g. Check Nginx Logs"
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                />
              </div>
              <div>
                <label className="block text-xs text-soft mb-1">
                  Category
                </label>
                <input
                  type="text"
                  value={category}
                  onChange={(e) => setCategory(e.target.value)}
                  placeholder="Diagnostics / Docker / Kubernetes"
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                />
              </div>
              <div>
                <label className="block text-xs text-soft mb-1">
                  Shell Command
                </label>
                <textarea
                  rows={4}
                  required
                  value={command}
                  onChange={(e) => setCommand(e.target.value)}
                  placeholder="tail -f /var/log/nginx/error.log"
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg font-mono focus:outline-none focus:border-accent"
                />
              </div>
              <div className="flex justify-end gap-2 pt-2">
                <button
                  type="button"
                  onClick={() => setModalOpen(false)}
                  className="px-3.5 py-1.5 rounded-lg bg-surface text-soft text-xs cursor-pointer"
                >
                  Cancel
                </button>
                <button
                  type="submit"
                  className="px-4 py-1.5 rounded-lg bg-accent-strong hover:bg-accent text-white text-xs font-medium cursor-pointer"
                >
                  Save Snippet
                </button>
              </div>
            </form>
          </div>
        </div>
      )}
    </div>
  );
};
