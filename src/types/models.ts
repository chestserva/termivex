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

/** "system" is the user's login shell on Linux */
export type LocalShell = "powershell" | "cmd" | "wsl" | "system";

// --- Files panel (mirrors src-tauri/src/files/mod.rs) ---
export type PathStyle = "windows" | "posix";

export interface FilesTarget {
  session_id: string;
  host_id?: string | null;
}

export interface FileEntry {
  name: string;
  path: string;
  is_dir: boolean;
  is_symlink: boolean;
  size: number;
  mtime_ms?: number | null;
}

export interface FileContent {
  text: string; // LF-normalized
  line_ending: "lf" | "crlf";
  size: number;
  mtime_ms?: number | null;
}

export interface FileStat {
  path: string;
  exists: boolean;
  is_dir: boolean;
  size: number;
  mtime_ms?: number | null;
}

export interface DeleteOutcome {
  recycled: boolean;
}

export interface FilesContext {
  kind: "local" | "wsl" | "ssh" | "unsupported" | "nested";
  cwd?: string | null;
  home?: string | null;
  path_style: PathStyle;
  reason?: string | null;
}

export interface FilesChangedEvent {
  session_id: string;
  paths: string[];
}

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
  /** Stable identity for per-tab UI state (Files panel). `id` changes when a dropped SSH
   *  tab reconnects; this doesn't. Defaults to the first id the tab had. */
  filesKey?: string;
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
