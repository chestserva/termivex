export interface HostGroup {
  id: string;
  name: string;
  icon: string;
  color: string;
  created_at: string;
}

export interface HostConfig {
  id: string;
  label: string;
  address: string;
  port: number;
  username: string;
  auth_method: "password" | "key";
  password?: string | null;
  ssh_key_id?: string | null;
  jump_host_id?: string | null;
  group_id?: string | null;
  tags: string[];
  startup_command?: string | null;
  created_at: string;
  last_connected_at?: string | null;
}

export interface HostInput {
  id?: string | null;
  label: string;
  address: string;
  port: number;
  username: string;
  auth_method: "password" | "key";
  password?: string | null;
  ssh_key_id?: string | null;
  jump_host_id?: string | null;
  group_id?: string | null;
  tags: string[];
  startup_command?: string | null;
}

export interface SshKeyRecord {
  id: string;
  label: string;
  algorithm: string;
  public_key: string;
  fingerprint: string;
  has_passphrase: boolean;
  created_at: string;
}

export interface PortForwardRule {
  id: string;
  label: string;
  host_id: string;
  forward_type: "local" | "remote" | "dynamic";
  bind_address: string;
  bind_port: number;
  target_address: string;
  target_port: number;
  created_at: string;
}

export interface PortForwardStatus {
  rule_id: string;
  active: boolean;
  connections: number;
  bytes_transferred: number;
  error?: string | null;
}

export interface SnippetRecord {
  id: string;
  label: string;
  command: string;
  category: string;
  created_at: string;
}

export type LocalShell = "powershell" | "cmd" | "wsl";

export interface ProjectRecord {
  id: string;
  name: string;
  path: string;
  shell: LocalShell;
  created_at: string;
  last_opened_at?: string | null;
}

export interface ProjectInput {
  id?: string | null;
  name: string;
  path: string;
  shell: LocalShell;
}

export interface SftpEntry {
  name: string;
  path: string;
  is_dir: boolean;
  size: number;
  modified_at?: string | null;
  permissions?: string | null;
}

export interface SshConfigHost {
  alias: string;
  hostname: string;
  user?: string | null;
  port: number;
  identity_file?: string | null;
  proxy_command?: string | null;
  is_cloudflare: boolean;
  config_path: string;
}

export interface WorkspaceTab {
  id: string; // session_id or temporary connecting tab id
  title: string;
  customTitle?: string; // user-chosen name (double-click tab to rename); title stays the original
  subtitle?: string;
  kind: "ssh" | "local" | "sftp";
  shellType?: LocalShell; // local tabs only
  hostId?: string;
  address?: string;
  port?: number;
  username?: string;
  connected: boolean;
  status?: "connecting" | "connected" | "disconnected" | "error";
  progressPercent?: number;
  logs?: string[];
  errorMsg?: string | null;
}
