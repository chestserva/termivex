import React, { useState } from "react";
import {
  ArrowLeftRight,
  Plus,
  Play,
  Square,
  Trash2,
  X,
  Activity,
} from "lucide-react";
import type {
  HostConfig,
  PortForwardRule,
  PortForwardStatus,
} from "../types/models";

interface PortForwardViewProps {
  rules: PortForwardRule[];
  statuses: PortForwardStatus[];
  hosts: HostConfig[];
  onSaveRule: (input: {
    id?: string | null;
    label: string;
    host_id: string;
    forward_type: string;
    bind_address: string;
    bind_port: number;
    target_address: string;
    target_port: number;
  }) => Promise<void>;
  onDeleteRule: (id: string) => Promise<void>;
  onStartTunnel: (ruleId: string) => Promise<void>;
  onStopTunnel: (ruleId: string) => Promise<void>;
}

export const PortForwardView: React.FC<PortForwardViewProps> = ({
  rules,
  statuses,
  hosts,
  onSaveRule,
  onDeleteRule,
  onStartTunnel,
  onStopTunnel,
}) => {
  const [modalOpen, setModalOpen] = useState(false);
  const [label, setLabel] = useState("");
  const [hostId, setHostId] = useState(hosts[0]?.id ?? "");
  const [forwardType, setForwardType] = useState<"local" | "remote" | "dynamic">(
    "local"
  );
  const [bindAddress, setBindAddress] = useState("127.0.0.1");
  const [bindPort, setBindPort] = useState(8080);
  const [targetAddress, setTargetAddress] = useState("127.0.0.1");
  const [targetPort, setTargetPort] = useState(80);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!hostId) {
      setErrorMsg("Please select an SSH Host first.");
      return;
    }
    try {
      await onSaveRule({
        id: null,
        label: label.trim() || `${forwardType.toUpperCase()} :${bindPort}`,
        host_id: hostId,
        forward_type: forwardType,
        bind_address: bindAddress.trim() || "127.0.0.1",
        bind_port: bindPort,
        target_address: targetAddress.trim() || "127.0.0.1",
        target_port: targetPort,
      });
      setLabel("");
      setModalOpen(false);
    } catch (err) {
      setErrorMsg(String(err));
    }
  };

  const handleToggle = async (rule: PortForwardRule, isActive: boolean) => {
    setBusyId(rule.id);
    setErrorMsg(null);
    try {
      if (isActive) {
        await onStopTunnel(rule.id);
      } else {
        await onStartTunnel(rule.id);
      }
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="flex-1 flex flex-col h-full overflow-hidden bg-canvas">
      {/* Header */}
      <div className="px-6 py-4 border-b border-line bg-canvas flex items-center justify-between">
        <div>
          <h1 className="text-base font-semibold text-fg flex items-center gap-2">
            <ArrowLeftRight className="w-4 h-4 text-ok-soft" />
            SSH Port Forwarding &amp; SOCKS5 Tunnels
          </h1>
          <p className="text-xs text-muted mt-0.5">
            Local Forwarding (<code>-L</code>), Remote Forwarding (<code>-R</code>
            ), and Dynamic SOCKS5 Proxy (<code>-D</code>).
          </p>
        </div>

        <button
          onClick={() => {
            setHostId(hosts[0]?.id ?? "");
            setErrorMsg(null);
            setModalOpen(true);
          }}
          className="px-3.5 py-1.5 rounded-lg bg-accent-strong hover:bg-accent text-white text-xs font-medium flex items-center gap-1.5 transition cursor-pointer"
        >
          <Plus className="w-3.5 h-3.5" />
          New Tunnel Rule
        </button>
      </div>

      {errorMsg && (
        <div className="px-6 py-2.5 bg-danger/15 border-b border-danger/30 text-xs text-danger-soft flex items-center justify-between">
          <span>{errorMsg}</span>
          <button
            onClick={() => setErrorMsg(null)}
            className="underline cursor-pointer"
          >
            Dismiss
          </button>
        </div>
      )}

      {/* Rules List */}
      <div className="flex-1 overflow-y-auto p-6">
        {rules.length === 0 ? (
          <div className="h-64 rounded-xl border border-dashed border-line bg-surface/50 flex flex-col items-center justify-center text-center p-6">
            <ArrowLeftRight className="w-8 h-8 text-ok-soft/70 mb-2" />
            <h3 className="text-sm font-semibold text-fg">
              No Port Forwarding Rules Yet
            </h3>
            <p className="text-xs text-muted max-w-md mt-1">
              Create encrypted tunnels to access private databases
              (PostgreSQL/Redis), internal dashboards, or a SOCKS5 proxy
              through your SSH servers.
            </p>
          </div>
        ) : (
          <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
            {rules.map((rule) => {
              const host = hosts.find((h) => h.id === rule.host_id);
              const st = statuses.find((s) => s.rule_id === rule.id);
              const isActive = Boolean(st?.active);
              const isBusy = busyId === rule.id;

              return (
                <div
                  key={rule.id}
                  className={`rounded-xl p-4 border transition flex flex-col justify-between gap-3 ${
                    isActive
                      ? "bg-ok/10 border-ok/40"
                      : "bg-surface border-line"
                  }`}
                >
                  <div className="flex items-start justify-between gap-2">
                    <div>
                      <div className="flex items-center gap-2">
                        <span
                          className={`px-2 py-0.5 rounded text-[10px] font-mono uppercase font-semibold ${
                            rule.forward_type === "local"
                              ? "bg-accent/15 text-accent-soft border border-accent/30"
                              : rule.forward_type === "dynamic"
                              ? "bg-accent/15 text-accent-soft border border-accent/30"
                              : "bg-warn/15 text-warn-soft border border-warn/30"
                          }`}
                        >
                          {rule.forward_type === "local"
                            ? "-L LOCAL"
                            : rule.forward_type === "dynamic"
                            ? "-D SOCKS5"
                            : "-R REMOTE"}
                        </span>
                        <h3 className="text-sm font-semibold text-fg">
                          {rule.label}
                        </h3>
                      </div>

                      <p className="text-xs text-soft font-mono mt-1.5">
                        {rule.bind_address}:{rule.bind_port}
                        {rule.forward_type !== "dynamic" &&
                          `  ──►  ${rule.target_address}:${rule.target_port}`}
                      </p>
                      <p className="text-[11px] text-muted mt-0.5">
                        SSH Host:{" "}
                        <span className="text-soft">
                          {host
                            ? `${host.label} (${host.address})`
                            : "Host not found"}
                        </span>
                      </p>
                    </div>

                    <button
                      onClick={() => onDeleteRule(rule.id)}
                      className="p-1.5 rounded-lg hover:bg-danger/15 text-muted hover:text-danger-soft transition cursor-pointer"
                      title="Delete Rule"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>

                  <div className="pt-2 border-t border-line flex items-center justify-between">
                    <div className="flex items-center gap-2 text-xs">
                      <Activity
                        className={`w-3.5 h-3.5 ${
                          isActive ? "text-ok-soft" : "text-faint"
                        }`}
                      />
                      {isActive ? (
                        <span className="text-ok-soft font-medium">
                          Active ({st?.connections ?? 0} conn)
                        </span>
                      ) : (
                        <span className="text-muted">Stopped</span>
                      )}
                    </div>

                    <button
                      onClick={() => handleToggle(rule, isActive)}
                      disabled={isBusy}
                      className={`px-3 py-1.5 rounded-lg text-xs font-medium flex items-center gap-1.5 transition cursor-pointer ${
                        isActive
                          ? "bg-danger/20 hover:bg-danger text-danger-soft hover:text-white border border-danger/30"
                          : "bg-ok-strong/20 hover:bg-ok-strong text-ok-soft hover:text-white border border-ok/30"
                      }`}
                    >
                      {isActive ? (
                        <>
                          <Square className="w-3 h-3" />
                          Stop Tunnel
                        </>
                      ) : (
                        <>
                          <Play className="w-3 h-3" />
                          {isBusy ? "Connecting..." : "Start Tunnel"}
                        </>
                      )}
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* New Port Forward Modal */}
      {modalOpen && (
        <div className="fixed inset-0 z-50 bg-black/60 backdrop-blur-xs flex items-center justify-center p-4">
          <div className="w-full max-w-md rounded-xl bg-canvas border border-line p-5 shadow-2xl">
            <div className="flex items-center justify-between mb-4">
              <h3 className="text-sm font-semibold text-fg">
                Create Port Forwarding Rule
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
                  Tunnel Name / Label
                </label>
                <input
                  type="text"
                  required
                  value={label}
                  onChange={(e) => setLabel(e.target.value)}
                  placeholder="e.g. Prod PostgreSQL Tunnel"
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                />
              </div>

              <div>
                <label className="block text-xs text-soft mb-1">
                  Via SSH Host
                </label>
                <select
                  value={hostId}
                  onChange={(e) => setHostId(e.target.value)}
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                >
                  <option value="">-- Select SSH Host --</option>
                  {hosts.map((h) => (
                    <option key={h.id} value={h.id}>
                      {h.label} ({h.username}@{h.address}:{h.port})
                    </option>
                  ))}
                </select>
              </div>

              <div>
                <label className="block text-xs text-soft mb-1">
                  Forwarding Type
                </label>
                <select
                  value={forwardType}
                  onChange={(e) =>
                    setForwardType(
                      e.target.value as "local" | "remote" | "dynamic"
                    )
                  }
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                >
                  <option value="local">
                    Local Port Forwarding (-L) [Local Port ──► Remote Target]
                  </option>
                  <option value="dynamic">
                    Dynamic SOCKS5 Proxy (-D) [Local SOCKS5 Proxy Server]
                  </option>
                  <option value="remote">
                    Remote Port Forwarding (-R) [Remote Port ──► Local]
                  </option>
                </select>
              </div>

              <div className="grid grid-cols-2 gap-3">
                <div>
                  <label className="block text-xs text-soft mb-1">
                    Bind Address
                  </label>
                  <input
                    type="text"
                    value={bindAddress}
                    onChange={(e) => setBindAddress(e.target.value)}
                    className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg font-mono"
                  />
                </div>
                <div>
                  <label className="block text-xs text-soft mb-1">
                    Bind Port
                  </label>
                  <input
                    type="number"
                    value={bindPort}
                    onChange={(e) => setBindPort(Number(e.target.value))}
                    className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg font-mono"
                  />
                </div>
              </div>

              {forwardType !== "dynamic" && (
                <div className="grid grid-cols-2 gap-3">
                  <div>
                    <label className="block text-xs text-soft mb-1">
                      Target Address
                    </label>
                    <input
                      type="text"
                      value={targetAddress}
                      onChange={(e) => setTargetAddress(e.target.value)}
                      className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg font-mono"
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-soft mb-1">
                      Target Port
                    </label>
                    <input
                      type="number"
                      value={targetPort}
                      onChange={(e) => setTargetPort(Number(e.target.value))}
                      className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg font-mono"
                    />
                  </div>
                </div>
              )}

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
                  Save Rule
                </button>
              </div>
            </form>
          </div>
        </div>
      )}
    </div>
  );
};
