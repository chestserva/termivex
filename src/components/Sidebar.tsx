import React from "react";
import {
  Server,
  KeyRound,
  ArrowRightFromLine,
  Braces,
  Fingerprint,
  Clock,
  FolderOpen,
} from "lucide-react";
import { UpdateButton } from "./UpdateButton";
import type { UpdaterState } from "../hooks/useAppUpdater";

export type NavSection =
  | "hosts"
  | "projects"
  | "sftp"
  | "keychain"
  | "port-forwarding"
  | "snippets"
  | "known-hosts"
  | "logs";

interface SidebarProps {
  activeSection: NavSection;
  onSelectSection: (section: NavSection) => void;
  activeTunnelCount: number;
  collapsed?: boolean;
  appVersion?: string;
  updater: UpdaterState;
  onInstallUpdate: () => void;
}

export const Sidebar: React.FC<SidebarProps> = ({
  activeSection,
  onSelectSection,
  activeTunnelCount,
  collapsed = false,
  appVersion,
  updater,
  onInstallUpdate,
}) => {
  if (collapsed) {
    return null;
  }

  const navItems: {
    id: NavSection;
    label: string;
    icon: React.ReactNode;
    badge?: number;
  }[] = [
    {
      id: "hosts",
      label: "Hosts",
      icon: <Server className="w-4 h-4" />,
    },
    {
      id: "projects",
      label: "Projects",
      icon: <FolderOpen className="w-4 h-4" />,
    },
    {
      id: "keychain",
      label: "Keychain",
      icon: <KeyRound className="w-4 h-4" />,
    },
    {
      id: "port-forwarding",
      label: "Port Forwarding",
      icon: <ArrowRightFromLine className="w-4 h-4" />,
      badge: activeTunnelCount > 0 ? activeTunnelCount : undefined,
    },
    {
      id: "snippets",
      label: "Snippets",
      icon: <Braces className="w-4 h-4" />,
    },
    {
      id: "known-hosts",
      label: "Known Hosts",
      icon: <Fingerprint className="w-4 h-4" />,
    },
    {
      id: "logs",
      label: "Logs",
      icon: <Clock className="w-4 h-4" />,
    },
  ];

  return (
    <aside className="w-52 bg-chrome border-r border-line-subtle flex flex-col justify-between py-2.5 px-2 shrink-0 select-none">
      <nav className="space-y-0.5">
        {navItems.map((item) => {
          const isActive = activeSection === item.id;
          return (
            <button
              key={item.id}
              onClick={() => onSelectSection(item.id)}
              className={`w-full flex items-center justify-between px-3 py-2.5 rounded-lg text-[13px] font-medium transition cursor-pointer ${
                isActive
                  ? "bg-surface text-fg shadow-xs"
                  : "text-muted hover:text-fg hover:bg-canvas"
              }`}
            >
              <div className="flex items-center gap-3">
                <span className={isActive ? "text-fg" : "text-muted"}>
                  {item.icon}
                </span>
                <span>{item.label}</span>
              </div>
              {item.badge !== undefined && (
                <span className="px-1.5 py-0.5 text-[10px] rounded-full bg-ok/20 text-ok-soft border border-ok/30">
                  {item.badge}
                </span>
              )}
            </button>
          );
        })}
      </nav>

      {/* App identity + update badge (badge only appears when an update exists) */}
      <div className="px-3 py-2 flex items-center justify-between text-[11px] text-faint">
        <div
          className="flex items-center gap-2"
          title={appVersion ? `Terminux v${appVersion}` : undefined}
        >
          <img
            src="/app-icon.png"
            alt="Terminux"
            className="w-4 h-4 rounded-xs object-cover"
            onError={(e) => {
              (e.currentTarget as HTMLImageElement).style.display = "none";
            }}
          />
          <span className="font-medium text-muted">Terminux</span>
        </div>
        <UpdateButton updater={updater} onInstall={onInstallUpdate} />
      </div>
    </aside>
  );
};
