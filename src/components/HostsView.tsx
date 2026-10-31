import React, { useState, useMemo } from "react";
import {
  Plus,
  ChevronDown,
  TerminalSquare,
  Cpu,
  Cloud,
  LayoutGrid,
  List,
  Tag,
  FolderSync,
  Edit3,
  Trash2,
  KeyRound,
  Lock,
  X,
  FolderPlus,
  Terminal,
  GitBranch,
  SlidersHorizontal,
} from "lucide-react";
import { isWindows } from "../platform";
import type {
  LocalShell,
  HostConfig,
  HostGroup,
  HostInput,
  SshConfigHost,
  SshKeyRecord,
} from "../types/models";

interface HostsViewProps {
  hosts: HostConfig[];
  sshConfigHosts: SshConfigHost[];
  groups: HostGroup[];
  sshKeys: SshKeyRecord[];
  onConnectSsh: (host: HostConfig) => void;
  onConnectSshConfig: (cfg: SshConfigHost) => void;
  onOpenSftp: (host: HostConfig) => void;
  onQuickLocalShell: (shell?: LocalShell) => void;
  onSaveHost: (input: HostInput) => Promise<HostConfig | void>;
  onDeleteHost: (id: string) => Promise<void>;
  onSaveGroup: (payload: {
    id?: string | null;
    name: string;
    icon: string;
    color: string;
  }) => Promise<void>;
  onDeleteGroup: (id: string) => Promise<void>;
}

const emptyHostForm: HostInput = {
  id: null,
  label: "",
  address: "",
  port: 22,
  username: "root",
  auth_method: "password",
  password: "",
  ssh_key_id: null,
  jump_host_id: null,
  group_id: null,
  tags: [],
  startup_command: "",
};

/** Authentic Ubuntu Circle-of-Friends SVG icon matching Termius Host Cards */
const UbuntuLogoSvg: React.FC<{ className?: string }> = ({
  className = "w-5 h-5",
}) => (
  <svg
    viewBox="0 0 24 24"
    fill="none"
    xmlns="http://www.w3.org/2000/svg"
    className={className}
  >
    <circle
      cx="12"
      cy="12"
      r="6.1"
      stroke="white"
      strokeWidth="2.1"
      strokeDasharray="9.2 3.6"
    />
    <circle cx="19.3" cy="12" r="2.1" fill="white" />
    <circle cx="8.3" cy="5.7" r="2.1" fill="white" />
    <circle cx="8.3" cy="18.3" r="2.1" fill="white" />
  </svg>
);

export const HostsView: React.FC<HostsViewProps> = ({
  hosts,
  sshConfigHosts,
  groups,
  sshKeys,
  onConnectSsh,
  onConnectSshConfig,
  onOpenSftp,
  onQuickLocalShell,
  onSaveHost,
  onDeleteHost,
  onSaveGroup,
  onDeleteGroup,
}) => {
  const [omnibar, setOmnibar] = useState("");
  const [selectedGroupId, setSelectedGroupId] = useState<string | null>(null);
  const [showGroupFilter, setShowGroupFilter] = useState(false);
  const [viewMode, setViewMode] = useState<"grid" | "list">("grid");
  const [newDropdownOpen, setNewDropdownOpen] = useState(false);
  const [sshConfigModalOpen, setSshConfigModalOpen] = useState(false);
  const [sshConfigSearch, setSshConfigSearch] = useState("");

  // Slide-over Host Drawer
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [form, setForm] = useState<HostInput>(emptyHostForm);
  const [tagInput, setTagInput] = useState("");
  const [saving, setSaving] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  // Group Modal
  const [groupModalOpen, setGroupModalOpen] = useState(false);
  const [groupName, setGroupName] = useState("");
  const [groupColor, setGroupColor] = useState("#d97757");

  const filteredHosts = useMemo(() => {
    return hosts.filter((h) => {
      if (selectedGroupId && h.group_id !== selectedGroupId) {
        return false;
      }
      const raw = omnibar.trim().toLowerCase();
      if (!raw || raw.startsWith("ssh ")) return true;
      return (
        h.label.toLowerCase().includes(raw) ||
        h.address.toLowerCase().includes(raw) ||
        h.username.toLowerCase().includes(raw) ||
        h.tags.some((t) => t.toLowerCase().includes(raw))
      );
    });
  }, [hosts, selectedGroupId, omnibar]);

  const filteredSshConfigHosts = useMemo(() => {
    const raw = omnibar.trim().toLowerCase();
    return sshConfigHosts.filter((c) => {
      if (!raw || raw.startsWith("ssh ")) return true;
      return (
        c.alias.toLowerCase().includes(raw) ||
        c.hostname.toLowerCase().includes(raw) ||
        (c.user ?? "").toLowerCase().includes(raw) ||
        (c.proxy_command ?? "").toLowerCase().includes(raw)
      );
    });
  }, [sshConfigHosts, omnibar]);

  // Quick-Connect Omnibar Handler ("Find a host or ssh user@hostname...")
  const handleOmnibarConnect = async (e?: React.FormEvent) => {
    if (e) e.preventDefault();
    const raw = omnibar.trim();
    if (!raw) return;

    const cleaned = raw.replace(/^ssh\s+/i, "").trim();

    // 1. Check if it matches an existing Vault host first
    const exactMatch = hosts.find(
      (h) =>
        h.label.toLowerCase() === cleaned.toLowerCase() ||
        h.address.toLowerCase() === cleaned.toLowerCase() ||
        `${h.username}@${h.address}`.toLowerCase() === cleaned.toLowerCase()
    );
    if (exactMatch) {
      onConnectSsh(exactMatch);
      return;
    }

    // 2. Check if it matches a host alias in ~/.ssh/config (e.g. qlipssh, qlipssh3)
    const cfgMatch = sshConfigHosts.find(
      (c) =>
        c.alias.toLowerCase() === cleaned.toLowerCase() ||
        c.hostname.toLowerCase() === cleaned.toLowerCase()
    );
    if (cfgMatch) {
      onConnectSshConfig(cfgMatch);
      return;
    }

    // 3. Parse "ssh user@host:port" or "user@host"
    const atIdx = cleaned.indexOf("@");
    let username = "root";
    let hostPart = cleaned;
    if (atIdx !== -1) {
      username = cleaned.slice(0, atIdx) || "root";
      hostPart = cleaned.slice(atIdx + 1);
    }

    let address = hostPart;
    let port = 22;
    const colonIdx = hostPart.lastIndexOf(":");
    if (colonIdx !== -1) {
      address = hostPart.slice(0, colonIdx);
      port = Number(hostPart.slice(colonIdx + 1)) || 22;
    }

    if (!address) return;

    // Pre-fill the New Host drawer so user can enter password/key & connect
    setForm({
      ...emptyHostForm,
      label: address,
      address,
      port,
      username,
      group_id: selectedGroupId,
      ssh_key_id: sshKeys[0]?.id ?? null,
    });
    setTagInput("ubuntu");
    setErrorMsg(null);
    setDrawerOpen(true);
  };

  const openNewHost = () => {
    setForm({
      ...emptyHostForm,
      group_id: selectedGroupId,
      ssh_key_id: sshKeys[0]?.id ?? null,
    });
    setTagInput("");
    setErrorMsg(null);
    setNewDropdownOpen(false);
    setDrawerOpen(true);
  };

  const openEditHost = (host: HostConfig, e?: React.MouseEvent) => {
    if (e) e.stopPropagation();
    setForm({
      id: host.id,
      label: host.label,
      address: host.address,
      port: host.port,
      username: host.username,
      auth_method: host.auth_method,
      password: host.password ?? "",
      ssh_key_id: host.ssh_key_id ?? null,
      jump_host_id: host.jump_host_id ?? null,
      group_id: host.group_id ?? null,
      tags: [...host.tags],
      startup_command: host.startup_command ?? "",
    });
    setTagInput(host.tags.join(", "));
    setErrorMsg(null);
    setDrawerOpen(true);
  };

  const handleSubmitHost = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!form.address.trim()) {
      setErrorMsg("Hostname or IP address is required.");
      return;
    }
    setSaving(true);
    setErrorMsg(null);
    try {
      const parsedTags = tagInput
        .split(",")
        .map((t) => t.trim())
        .filter(Boolean);
      await onSaveHost({
        ...form,
        label: form.label.trim() || form.address.trim(),
        tags: parsedTags,
      });
      setDrawerOpen(false);
      setOmnibar("");
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleCreateGroup = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!groupName.trim()) return;
    await onSaveGroup({
      id: null,
      name: groupName.trim(),
      icon: "folder",
      color: groupColor,
    });
    setGroupName("");
    setGroupModalOpen(false);
  };

  return (
    <div className="flex-1 flex flex-col h-full overflow-hidden bg-canvas">
      {/* Top Workspace Area matching Termius Image 2 */}
      <div className="px-5 pt-3.5 pb-2.5 space-y-3">
        {/* 1. Omnibar: "Find a host or ssh user@hostname..." + Connect button */}
        <form
          onSubmit={handleOmnibarConnect}
          className="w-full h-10 rounded-lg bg-surface border border-line focus-within:border-line-strong flex items-center px-3.5 gap-3 transition"
        >
          <input
            type="text"
            value={omnibar}
            onChange={(e) => setOmnibar(e.target.value)}
            placeholder="Find a host or ssh user@hostname..."
            className="flex-1 bg-transparent text-[13px] text-fg placeholder-faint focus:outline-none"
          />
          <button
            type="submit"
            className="px-3 py-1 rounded-md bg-raised-2 hover:bg-raised-2 text-soft hover:text-fg text-xs font-medium transition cursor-pointer"
          >
            Connect
          </button>
        </form>

        {/* 2. Action Toolbar Row: [+ New host | v] [Terminal] [Serial] ... [Grid] [Tag] [Q+] */}
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            {/* Split Button: + New host | v */}
            <div className="relative flex items-center">
              <button
                onClick={openNewHost}
                className="h-8 pl-3 pr-2.5 rounded-l-lg bg-surface hover:bg-raised-2 border-y border-l border-line-strong text-fg text-xs font-medium flex items-center gap-2 transition cursor-pointer"
              >
                <Plus className="w-3.5 h-3.5 text-soft" />
                <span>New host</span>
              </button>
              <button
                onClick={() => setNewDropdownOpen((v) => !v)}
                className="h-8 px-2 rounded-r-lg bg-surface hover:bg-raised-2 border border-line-strong text-muted hover:text-fg flex items-center justify-center transition cursor-pointer"
                title="More Create Options"
              >
                <ChevronDown className="w-3.5 h-3.5" />
              </button>

              {newDropdownOpen && (
                <div className="absolute left-0 top-9 z-30 w-52 rounded-lg bg-surface border border-line-strong shadow-xl py-1 text-xs">
                  <button
                    onClick={openNewHost}
                    className="w-full px-3 py-2 text-left text-fg hover:bg-raised flex items-center gap-2 cursor-pointer"
                  >
                    <Plus className="w-3.5 h-3.5 text-accent-soft" />
                    New SSH Host
                  </button>
                  <button
                    onClick={() => {
                      setNewDropdownOpen(false);
                      setSshConfigModalOpen(true);
                    }}
                    className="w-full px-3 py-2 text-left text-fg hover:bg-raised flex items-center gap-2 cursor-pointer"
                  >
                    <Cloud className="w-3.5 h-3.5 text-warn-soft" />
                    From ~/.ssh/config ({sshConfigHosts.length})
                  </button>
                  <button
                    onClick={() => {
                      setNewDropdownOpen(false);
                      setGroupModalOpen(true);
                    }}
                    className="w-full px-3 py-2 text-left text-fg hover:bg-raised flex items-center gap-2 cursor-pointer"
                  >
                    <FolderPlus className="w-3.5 h-3.5 text-ok-soft" />
                    New Group
                  </button>
                </div>
              )}
            </div>

            {/* Quick Local Terminal Button */}
            <button
              onClick={() => onQuickLocalShell()}
              className="h-8 px-3 rounded-lg hover:bg-surface text-soft hover:text-fg text-xs font-medium flex items-center gap-2 transition cursor-pointer"
              title={isWindows ? "Open Local PowerShell Terminal" : "Open a Local Terminal"}
            >
              <TerminalSquare className="w-4 h-4 text-soft" />
              <span>Terminal</span>
            </button>

            {/* Quick WSL / Serial Button */}
            {isWindows && (
              <button
                onClick={() => onQuickLocalShell("wsl")}
                className="h-8 px-3 rounded-lg hover:bg-surface text-soft hover:text-fg text-xs font-medium flex items-center gap-2 transition cursor-pointer"
                title="Open WSL / Serial Terminal"
              >
                <Cpu className="w-4 h-4 text-soft" />
                <span>Serial / WSL</span>
              </button>
            )}

            {/* Tabby-style ~/.ssh/config & Cloudflare Tunnel Button */}
            <button
              onClick={() => setSshConfigModalOpen(true)}
              className="h-8 px-3 rounded-lg hover:bg-surface text-soft hover:text-fg text-xs font-medium flex items-center gap-2 transition cursor-pointer"
              title="Connect from ~/.ssh/config (Supports Cloudflare Tunnel ProxyCommand & IdentityFile)"
            >
              <Cloud className="w-4 h-4 text-warn" />
              <span>.ssh/config</span>
              {sshConfigHosts.length > 0 && (
                <span className="px-1.5 py-0.2 rounded-full bg-raised text-soft text-[10px] font-mono">
                  {sshConfigHosts.length}
                </span>
              )}
            </button>
          </div>

          {/* Right Toolbar Icons matching Image 2 */}
          <div className="flex items-center gap-1.5">
            <button
              onClick={() =>
                setViewMode((m) => (m === "grid" ? "list" : "grid"))
              }
              className="h-8 w-8 rounded-lg hover:bg-surface text-muted hover:text-fg flex items-center justify-center transition cursor-pointer"
              title="Toggle Grid / List View"
            >
              {viewMode === "grid" ? (
                <LayoutGrid className="w-4 h-4" />
              ) : (
                <List className="w-4 h-4" />
              )}
            </button>

            <button
              onClick={() => setShowGroupFilter((v) => !v)}
              className={`h-8 w-8 rounded-lg flex items-center justify-center transition cursor-pointer ${
                showGroupFilter || selectedGroupId
                  ? "bg-surface text-fg"
                  : "hover:bg-surface text-muted hover:text-fg"
              }`}
              title="Filter by Group / Tag"
            >
              <Tag className="w-4 h-4" />
            </button>

            <button
              onClick={() => setGroupModalOpen(true)}
              className="h-8 w-8 rounded-lg hover:bg-surface text-muted hover:text-fg flex items-center justify-center transition cursor-pointer"
              title="Manage Groups"
            >
              <SlidersHorizontal className="w-4 h-4" />
            </button>
          </div>
        </div>

        {/* Optional Group Filter Bar */}
        {showGroupFilter && (
          <div className="pt-1 flex items-center gap-1.5 overflow-x-auto no-scrollbar">
            <button
              onClick={() => setSelectedGroupId(null)}
              className={`px-2.5 py-1 rounded-md text-xs font-medium transition cursor-pointer ${
                selectedGroupId === null
                  ? "bg-raised-2 text-fg"
                  : "bg-surface text-muted hover:text-fg"
              }`}
            >
              All ({hosts.length})
            </button>
            {groups.map((grp) => {
              const count = hosts.filter((h) => h.group_id === grp.id).length;
              const isSelected = selectedGroupId === grp.id;
              return (
                <div
                  key={grp.id}
                  className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md text-xs font-medium transition ${
                    isSelected
                      ? "bg-raised-2 text-fg"
                      : "bg-surface text-muted hover:text-fg"
                  }`}
                >
                  <button
                    onClick={() =>
                      setSelectedGroupId(isSelected ? null : grp.id)
                    }
                    className="flex items-center gap-1.5 cursor-pointer"
                  >
                    <span
                      className="w-2 h-2 rounded-full"
                      style={{ backgroundColor: grp.color }}
                    />
                    <span>{grp.name}</span>
                    <span className="text-[10px] opacity-60">({count})</span>
                  </button>
                  <button
                    onClick={() => onDeleteGroup(grp.id)}
                    className="hover:text-danger-soft opacity-60 hover:opacity-100 cursor-pointer"
                  >
                    <X className="w-3 h-3" />
                  </button>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* Main Scrollable Content: Hosts Grid matching Image 2 */}
      <div className="flex-1 overflow-y-auto px-5 py-3 space-y-6">
        <div>
          <div className="text-[12px] font-semibold text-soft mb-3">
            Hosts
          </div>

          {filteredHosts.length === 0 ? (
            <div className="rounded-xl bg-surface/70 border border-line p-6 flex flex-col items-center justify-center text-center max-w-lg mx-auto my-4">
              <div className="w-11 h-11 rounded-xl bg-ubuntu flex items-center justify-center shadow-lg shadow-ubuntu/20 mb-2.5">
                <UbuntuLogoSvg className="w-6 h-6" />
              </div>
              <h3 className="text-sm font-semibold text-fg">
                Add your first SSH Host
              </h3>
              <p className="text-xs text-muted mt-1 mb-3.5">
                Connect to your Ubuntu, Debian, Coolify, or cloud servers via SSH
                and SFTP, or use your <code>~/.ssh/config</code> hosts below.
              </p>
              <button
                onClick={openNewHost}
                className="px-4 py-2 rounded-lg bg-raised-2 hover:bg-raised-2 text-fg text-xs font-medium flex items-center gap-1.5 border border-line-strong transition cursor-pointer"
              >
                <Plus className="w-3.5 h-3.5" />
                New host
              </button>
            </div>
          ) : (
            <div
              className={
                viewMode === "grid"
                  ? "grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-3"
                  : "flex flex-col gap-2"
              }
            >
              {filteredHosts.map((host) => {
                const jumpHost = hosts.find((h) => h.id === host.jump_host_id);
                return (
                  <div
                    key={host.id}
                    onClick={() => onConnectSsh(host)}
                    className="group rounded-xl bg-surface hover:bg-raised border border-line hover:border-line-strong px-3.5 py-3 flex items-center justify-between gap-3 transition cursor-pointer select-none shadow-xs"
                  >
                    {/* Left: Authentic Ubuntu Orange Rounded Badge + Title & Subtitle */}
                    <div className="flex items-center gap-3 min-w-0">
                      <div className="w-10 h-10 rounded-xl bg-ubuntu flex items-center justify-center shrink-0 shadow-xs">
                        <UbuntuLogoSvg className="w-5.5 h-5.5" />
                      </div>
                      <div className="min-w-0">
                        <div className="text-[13px] font-semibold text-fg truncate leading-snug">
                          {host.label}
                        </div>
                        <div className="text-[11px] text-muted truncate flex items-center gap-1.5 mt-0.5">
                          <span>
                            ssh, {host.username}
                          </span>
                          {jumpHost && (
                            <span className="inline-flex items-center gap-0.5 text-[10px] text-accent-soft">
                              <GitBranch className="w-2.5 h-2.5" />
                              {jumpHost.label}
                            </span>
                          )}
                        </div>
                      </div>
                    </div>

                    {/* Right: Hover Quick Action Buttons */}
                    <div
                      onClick={(e) => e.stopPropagation()}
                      className="flex items-center gap-1 opacity-0 group-hover:opacity-100 transition-opacity shrink-0"
                    >
                      <button
                        onClick={() => onConnectSsh(host)}
                        className="p-1.5 rounded-lg bg-raised-2 hover:bg-ok-strong text-fg hover:text-white transition cursor-pointer"
                        title={`Connect SSH (${host.username}@${host.address}:${host.port})`}
                      >
                        <Terminal className="w-3.5 h-3.5" />
                      </button>
                      <button
                        onClick={() => onOpenSftp(host)}
                        className="p-1.5 rounded-lg bg-raised-2 hover:bg-warn-strong text-fg hover:text-white transition cursor-pointer"
                        title="Open SFTP"
                      >
                        <FolderSync className="w-3.5 h-3.5" />
                      </button>
                      <button
                        onClick={(e) => openEditHost(host, e)}
                        className="p-1.5 rounded-lg hover:bg-raised-2 text-muted hover:text-fg transition cursor-pointer"
                        title="Edit Host"
                      >
                        <Edit3 className="w-3.5 h-3.5" />
                      </button>
                      <button
                        onClick={() => onDeleteHost(host.id)}
                        className="p-1.5 rounded-lg hover:bg-danger/20 text-muted hover:text-danger-soft transition cursor-pointer"
                        title="Delete Host"
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>

        {/* SSH Config (~/.ssh/config & Cloudflare Tunnel) Section */}
        {filteredSshConfigHosts.length > 0 && (
          <div>
            <div className="flex items-center justify-between mb-3">
              <div className="flex items-center gap-2">
                <span className="text-[12px] font-semibold text-soft">
                  SSH Config (~/.ssh/config)
                </span>
                <span className="px-2 py-0.5 rounded-full bg-surface border border-line text-[10px] text-muted font-mono">
                  {filteredSshConfigHosts.length} hosts
                </span>
              </div>
              <span className="text-[11px] text-muted font-mono truncate max-w-md">
                {filteredSshConfigHosts[0]?.config_path}
              </span>
            </div>

            <div
              className={
                viewMode === "grid"
                  ? "grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-3"
                  : "flex flex-col gap-2"
              }
            >
              {filteredSshConfigHosts.map((cfg) => (
                <div
                  key={cfg.alias}
                  onClick={() => onConnectSshConfig(cfg)}
                  className="group rounded-xl bg-surface hover:bg-raised border border-line hover:border-line-strong px-3.5 py-3 flex items-center justify-between gap-3 transition cursor-pointer select-none shadow-xs"
                >
                  <div className="flex items-center gap-3 min-w-0">
                    <div
                      className={`w-10 h-10 rounded-xl flex items-center justify-center shrink-0 shadow-xs ${
                        cfg.is_cloudflare
                          ? "bg-warn"
                          : "bg-accent"
                      }`}
                    >
                      {cfg.is_cloudflare ? (
                        <Cloud className="w-5 h-5 text-fg" />
                      ) : (
                        <UbuntuLogoSvg className="w-5.5 h-5.5" />
                      )}
                    </div>
                    <div className="min-w-0">
                      <div className="flex items-center gap-2">
                        <span className="text-[13px] font-semibold text-fg truncate leading-snug">
                          {cfg.alias}
                        </span>
                        {cfg.is_cloudflare && (
                          <span className="px-1.5 py-0.2 rounded bg-warn/20 border border-warn/40 text-warn-soft text-[9px] font-semibold shrink-0">
                            Cloudflare
                          </span>
                        )}
                      </div>
                      <div className="text-[11px] text-muted truncate flex items-center gap-1.5 mt-0.5">
                        <span>
                          ssh, {cfg.user ?? "root"}@{cfg.hostname}
                        </span>
                      </div>
                    </div>
                  </div>

                  <div
                    onClick={(e) => e.stopPropagation()}
                    className="flex items-center gap-1 opacity-0 group-hover:opacity-100 transition-opacity shrink-0"
                  >
                    <button
                      onClick={() => onConnectSshConfig(cfg)}
                      className="p-1.5 rounded-lg bg-raised-2 hover:bg-ok-strong text-fg hover:text-white transition cursor-pointer"
                      title={`Connect via ssh ${cfg.alias}`}
                    >
                      <Terminal className="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>
              ))}
            </div>
          </div>
        )}
      </div>

      {/* Tabby-style ~/.ssh/config & Cloudflare Tunnel Quick-Launch Modal */}
      {sshConfigModalOpen && (
        <div
          onClick={() => setSshConfigModalOpen(false)}
          className="fixed inset-0 z-50 bg-black/60 backdrop-blur-[1px] flex items-start justify-center pt-16 p-4"
        >
          <div
            onClick={(e) => e.stopPropagation()}
            className="w-full max-w-xl rounded-2xl bg-canvas border border-line shadow-2xl overflow-hidden flex flex-col max-h-[75vh]"
          >
            <div className="px-4 py-3.5 border-b border-line flex items-center justify-between gap-3">
              <div className="flex items-center gap-2.5">
                <div className="w-7 h-7 rounded-lg bg-warn/20 border border-warn/40 flex items-center justify-center">
                  <Cloud className="w-4 h-4 text-warn-soft" />
                </div>
                <div>
                  <h3 className="text-xs font-semibold text-fg">
                    SSH Config &amp; Cloudflare Tunnel Profiles
                  </h3>
                  <p className="text-[10px] text-muted font-mono">
                    {sshConfigHosts[0]?.config_path || "~/.ssh/config"}
                  </p>
                </div>
              </div>
              <button
                onClick={() => setSshConfigModalOpen(false)}
                className="p-1 rounded-lg text-muted hover:text-fg hover:bg-raised cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>

            <div className="p-3 border-b border-line bg-canvas">
              <input
                type="text"
                value={sshConfigSearch}
                onChange={(e) => setSshConfigSearch(e.target.value)}
                placeholder="Filter ~/.ssh/config host alias, hostname, or cloudflared..."
                className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg placeholder-faint focus:outline-none focus:border-warn"
                autoFocus
              />
            </div>

            <div className="flex-1 overflow-y-auto p-2.5 space-y-1.5">
              {sshConfigHosts
                .filter((c) => {
                  const q = sshConfigSearch.trim().toLowerCase();
                  if (!q) return true;
                  return (
                    c.alias.toLowerCase().includes(q) ||
                    c.hostname.toLowerCase().includes(q) ||
                    (c.user ?? "").toLowerCase().includes(q) ||
                    (c.proxy_command ?? "").toLowerCase().includes(q)
                  );
                })
                .map((cfg) => (
                  <button
                    key={cfg.alias}
                    onClick={() => {
                      setSshConfigModalOpen(false);
                      onConnectSshConfig(cfg);
                    }}
                    className="w-full px-3.5 py-2.5 rounded-xl bg-surface hover:bg-raised border border-line flex items-center justify-between gap-3 text-left transition cursor-pointer"
                  >
                    <div className="flex items-center gap-3 min-w-0">
                      <div
                        className={`w-8 h-8 rounded-lg flex items-center justify-center shrink-0 ${
                          cfg.is_cloudflare ? "bg-warn" : "bg-accent"
                        }`}
                      >
                        {cfg.is_cloudflare ? (
                          <Cloud className="w-4 h-4 text-fg" />
                        ) : (
                          <Terminal className="w-4 h-4 text-fg" />
                        )}
                      </div>
                      <div className="min-w-0">
                        <div className="flex items-center gap-2">
                          <span className="text-xs font-semibold text-fg">
                            {cfg.alias}
                          </span>
                          {cfg.is_cloudflare && (
                            <span className="px-1.5 py-0.2 rounded bg-warn/20 border border-warn/40 text-warn-soft text-[10px] font-medium">
                              Cloudflare Tunnel
                            </span>
                          )}
                          {cfg.identity_file && (
                            <span className="px-1.5 py-0.2 rounded bg-accent/15 border border-accent/30 text-accent-soft text-[10px] font-mono truncate max-w-44">
                              {cfg.identity_file}
                            </span>
                          )}
                        </div>
                        <div className="text-[11px] text-muted font-mono truncate mt-0.5">
                          {cfg.user ? `${cfg.user}@` : ""}
                          {cfg.hostname}:{cfg.port}
                          {cfg.proxy_command
                            ? ` • ${cfg.proxy_command}`
                            : ""}
                        </div>
                      </div>
                    </div>
                    <span className="px-2.5 py-1 rounded-md bg-raised-2 text-fg text-[11px] font-medium shrink-0">
                      Connect
                    </span>
                  </button>
                ))}
            </div>
          </div>
        </div>
      )}

      {/* Termius-style Right Slide-Over Inspector Drawer for New / Edit Host */}
      {drawerOpen && (
        <div className="fixed inset-0 z-50 bg-black/50 backdrop-blur-[1px] flex justify-end">
          <div className="w-full max-w-md bg-canvas border-l border-line h-full flex flex-col justify-between shadow-2xl">
            <div className="px-5 py-4 border-b border-line flex items-center justify-between">
              <div className="flex items-center gap-2.5">
                <div className="w-7 h-7 rounded-lg bg-ubuntu flex items-center justify-center">
                  <UbuntuLogoSvg className="w-4 h-4" />
                </div>
                <h2 className="text-sm font-semibold text-fg">
                  {form.id ? "Edit Host" : "New Host"}
                </h2>
              </div>
              <button
                onClick={() => setDrawerOpen(false)}
                className="p-1 rounded-lg text-muted hover:text-fg hover:bg-raised cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>

            <form
              onSubmit={handleSubmitHost}
              className="flex-1 overflow-y-auto p-5 space-y-4"
            >
              {errorMsg && (
                <div className="p-3 rounded-lg bg-danger/15 border border-danger/30 text-xs text-danger-soft">
                  {errorMsg}
                </div>
              )}

              <div>
                <label className="block text-xs font-medium text-soft mb-1">
                  Label
                </label>
                <input
                  type="text"
                  value={form.label}
                  onChange={(e) => setForm({ ...form, label: e.target.value })}
                  placeholder="e.g. Coolify 28, SpaceMonkeys"
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                />
              </div>

              <div className="grid grid-cols-3 gap-3">
                <div className="col-span-2">
                  <label className="block text-xs font-medium text-soft mb-1">
                    IP or Hostname *
                  </label>
                  <input
                    type="text"
                    required
                    value={form.address}
                    onChange={(e) =>
                      setForm({ ...form, address: e.target.value })
                    }
                    placeholder="192.168.1.10 or server.example.com"
                    className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg font-mono focus:outline-none focus:border-accent"
                  />
                </div>
                <div>
                  <label className="block text-xs font-medium text-soft mb-1">
                    Port
                  </label>
                  <input
                    type="number"
                    required
                    value={form.port}
                    onChange={(e) =>
                      setForm({ ...form, port: Number(e.target.value) || 22 })
                    }
                    className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg font-mono focus:outline-none focus:border-accent"
                  />
                </div>
              </div>

              <div className="grid grid-cols-2 gap-3">
                <div>
                  <label className="block text-xs font-medium text-soft mb-1">
                    Username
                  </label>
                  <input
                    type="text"
                    required
                    value={form.username}
                    onChange={(e) =>
                      setForm({ ...form, username: e.target.value })
                    }
                    placeholder="root / ubuntu"
                    className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg font-mono focus:outline-none focus:border-accent"
                  />
                </div>
                <div>
                  <label className="block text-xs font-medium text-soft mb-1">
                    Group
                  </label>
                  <select
                    value={form.group_id ?? ""}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        group_id: e.target.value || null,
                      })
                    }
                    className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                  >
                    <option value="">No Group</option>
                    {groups.map((g) => (
                      <option key={g.id} value={g.id}>
                        {g.name}
                      </option>
                    ))}
                  </select>
                </div>
              </div>

              {/* Credentials Section */}
              <div>
                <label className="block text-xs font-medium text-soft mb-1.5">
                  Authentication
                </label>
                <div className="grid grid-cols-2 gap-2">
                  <button
                    type="button"
                    onClick={() =>
                      setForm({ ...form, auth_method: "password" })
                    }
                    className={`py-2 px-3 rounded-lg text-xs font-medium border flex items-center justify-center gap-2 cursor-pointer ${
                      form.auth_method === "password"
                        ? "bg-raised border-accent text-fg"
                        : "bg-chrome border-line text-muted"
                    }`}
                  >
                    <Lock className="w-3.5 h-3.5" />
                    Password
                  </button>
                  <button
                    type="button"
                    onClick={() => setForm({ ...form, auth_method: "key" })}
                    className={`py-2 px-3 rounded-lg text-xs font-medium border flex items-center justify-center gap-2 cursor-pointer ${
                      form.auth_method === "key"
                        ? "bg-raised border-accent text-fg"
                        : "bg-chrome border-line text-muted"
                    }`}
                  >
                    <KeyRound className="w-3.5 h-3.5" />
                    SSH Key
                  </button>
                </div>
              </div>

              {form.auth_method === "password" ? (
                <div>
                  <label className="block text-xs font-medium text-soft mb-1">
                    Password
                  </label>
                  <input
                    type="password"
                    value={form.password ?? ""}
                    onChange={(e) =>
                      setForm({ ...form, password: e.target.value })
                    }
                    placeholder="Enter SSH password..."
                    className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                  />
                </div>
              ) : (
                <div>
                  <label className="block text-xs font-medium text-soft mb-1">
                    Key from Keychain
                  </label>
                  <select
                    value={form.ssh_key_id ?? ""}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        ssh_key_id: e.target.value || null,
                      })
                    }
                    className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                  >
                    <option value="">-- Select Key --</option>
                    {sshKeys.map((k) => (
                      <option key={k.id} value={k.id}>
                        {k.label} ({k.algorithm.toUpperCase()})
                      </option>
                    ))}
                  </select>
                </div>
              )}

              <div>
                <label className="block text-xs font-medium text-soft mb-1">
                  ProxyJump / Bastion Host
                </label>
                <select
                  value={form.jump_host_id ?? ""}
                  onChange={(e) =>
                    setForm({
                      ...form,
                      jump_host_id: e.target.value || null,
                    })
                  }
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                >
                  <option value="">Direct Connection</option>
                  {hosts
                    .filter((h) => h.id !== form.id)
                    .map((h) => (
                      <option key={h.id} value={h.id}>
                        {h.label} ({h.username}@{h.address})
                      </option>
                    ))}
                </select>
              </div>

              <div>
                <label className="block text-xs font-medium text-soft mb-1">
                  Tags
                </label>
                <input
                  type="text"
                  value={tagInput}
                  onChange={(e) => setTagInput(e.target.value)}
                  placeholder="ubuntu, coolify, prod"
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                />
              </div>

              <div>
                <label className="block text-xs font-medium text-soft mb-1">
                  Startup Snippet / Command
                </label>
                <input
                  type="text"
                  value={form.startup_command ?? ""}
                  onChange={(e) =>
                    setForm({ ...form, startup_command: e.target.value })
                  }
                  placeholder="e.g. tmux attach || tmux new"
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg font-mono focus:outline-none focus:border-accent"
                />
              </div>

              <div className="pt-4 border-t border-line flex items-center justify-end gap-2">
                <button
                  type="button"
                  onClick={() => setDrawerOpen(false)}
                  className="px-4 py-2 rounded-lg bg-surface hover:bg-raised-2 text-soft text-xs font-medium cursor-pointer"
                >
                  Cancel
                </button>
                <button
                  type="submit"
                  disabled={saving}
                  className="px-4 py-2 rounded-lg bg-accent-strong hover:bg-accent disabled:opacity-50 text-white text-xs font-medium cursor-pointer"
                >
                  {saving ? "Saving..." : "Save Host"}
                </button>
              </div>
            </form>
          </div>
        </div>
      )}

      {/* New Group Modal */}
      {groupModalOpen && (
        <div className="fixed inset-0 z-50 bg-black/60 backdrop-blur-xs flex items-center justify-center p-4">
          <div className="w-full max-w-sm rounded-xl bg-canvas border border-line p-5 shadow-xl">
            <div className="flex items-center justify-between mb-4">
              <h3 className="text-sm font-semibold text-fg">New Group</h3>
              <button
                onClick={() => setGroupModalOpen(false)}
                className="text-muted hover:text-fg cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
            <form onSubmit={handleCreateGroup} className="space-y-3">
              <div>
                <label className="block text-xs text-soft mb-1">
                  Group Name
                </label>
                <input
                  type="text"
                  required
                  value={groupName}
                  onChange={(e) => setGroupName(e.target.value)}
                  placeholder="e.g. Production Cluster"
                  className="w-full px-3 py-2 rounded-lg bg-chrome border border-line text-xs text-fg focus:outline-none focus:border-accent"
                />
              </div>
              <div>
                <label className="block text-xs text-soft mb-1">
                  Badge Color
                </label>
                <input
                  type="color"
                  value={groupColor}
                  onChange={(e) => setGroupColor(e.target.value)}
                  className="w-full h-9 rounded-lg bg-chrome border border-line cursor-pointer"
                />
              </div>
              <div className="flex justify-end gap-2 pt-2">
                <button
                  type="button"
                  onClick={() => setGroupModalOpen(false)}
                  className="px-3 py-1.5 rounded-lg bg-surface text-soft text-xs cursor-pointer"
                >
                  Cancel
                </button>
                <button
                  type="submit"
                  className="px-3.5 py-1.5 rounded-lg bg-accent-strong hover:bg-accent text-white text-xs font-medium cursor-pointer"
                >
                  Save Group
                </button>
              </div>
            </form>
          </div>
        </div>
      )}
    </div>
  );
};
