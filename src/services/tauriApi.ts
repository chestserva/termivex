import { invoke } from "@tauri-apps/api/core";
import { listen, UnlistenFn } from "@tauri-apps/api/event";
import type {
  DeleteOutcome,
  FileContent,
  FileEntry,
  FilesChangedEvent,
  FilesContext,
  FilesTarget,
  FileStat,
  HostConfig,
  HostGroup,
  HostInput,
  PortForwardRule,
  PortForwardStatus,
  ProjectInput,
  ProjectRecord,
  SftpEntry,
  SnippetRecord,
  SshConfigHost,
  SshKeyRecord,
} from "../types/models";

export interface TerminalOutputEvent {
  session_id: string;
  data: string;
}

export interface TerminalExitEvent {
  session_id: string;
  reason: string;
}

export interface VaultTransferSummary {
  groups: number;
  hosts: number;
  ssh_keys: number;
  port_forwards: number;
  snippets: number;
  projects: number;
  skipped: number;
}

export const tauriApi = {
  // Groups
  listGroups: () => invoke<HostGroup[]>("list_groups"),
  saveGroup: (payload: { id?: string | null; name: string; icon: string; color: string }) =>
    invoke<HostGroup>("save_group", payload),
  deleteGroup: (id: string) => invoke<void>("delete_group", { id }),

  // Hosts
  listHosts: () => invoke<HostConfig[]>("list_hosts"),
  saveHost: (input: HostInput) => invoke<HostConfig>("save_host", { input }),
  deleteHost: (id: string) => invoke<void>("delete_host", { id }),

  // SSH Keys (Keychain)
  listSshKeys: () => invoke<SshKeyRecord[]>("list_ssh_keys"),
  generateSshKey: (label: string, algorithm: string, comment: string) =>
    invoke<SshKeyRecord>("generate_ssh_key", { label, algorithm, comment }),
  importSshKey: (label: string, privateKeyPem: string, passphrase?: string | null) =>
    invoke<SshKeyRecord>("import_ssh_key", {
      label,
      privateKeyPem,
      passphrase: passphrase || null,
    }),
  deleteSshKey: (id: string) => invoke<void>("delete_ssh_key", { id }),
  // Whole-vault backup (one passphrase-encrypted file)
  exportVault: (path: string, passphrase: string) =>
    invoke<VaultTransferSummary>("export_vault", { path, passphrase }),
  importVault: (path: string, passphrase: string) =>
    invoke<VaultTransferSummary>("import_vault", { path, passphrase }),

  /** Writes `path` (private) and `path.pub`; resolves to the .pub path */
  exportSshKey: (id: string, path: string, passphrase: string | null) =>
    invoke<string>("export_ssh_key", { id, path, passphrase }),
  backupSshKeys: (dir: string, passphrase: string | null) =>
    invoke<{ folder: string; count: number }>("backup_ssh_keys", { dir, passphrase }),

  // Terminal Sessions (Local PTY, SSH Config / Cloudflare Tunnel, & Remote SSH)
  listSshConfigHosts: () => invoke<SshConfigHost[]>("list_ssh_config_hosts"),
  spawnSshConfigHost: (hostAlias: string, cols: number, rows: number) =>
    invoke<string>("spawn_ssh_config_host", { hostAlias, cols, rows }),
  spawnLocalShell: (shellType: string | null, cols: number, rows: number) =>
    invoke<string>("spawn_local_shell", { shellType, cols, rows }),
  // Projects (one-click local terminal in a saved folder)
  listProjects: () => invoke<ProjectRecord[]>("list_projects"),
  saveProject: (input: ProjectInput) => invoke<ProjectRecord>("save_project", { input }),
  deleteProject: (id: string) => invoke<void>("delete_project", { id }),
  openProject: (id: string, cols: number, rows: number) =>
    invoke<string>("open_project", { id, cols, rows }),

  connectSshSession: (hostId: string, cols: number, rows: number) =>
    invoke<string>("connect_ssh_session", { hostId, cols, rows }),
  writeTerminalSession: (sessionId: string, data: string) =>
    invoke<void>("write_terminal_session", { sessionId, data }),
  resizeTerminalSession: (sessionId: string, cols: number, rows: number) =>
    invoke<void>("resize_terminal_session", { sessionId, cols, rows }),
  closeTerminalSession: (sessionId: string) =>
    invoke<void>("close_terminal_session", { sessionId }),

  // SFTP Dual-Pane Operations
  listLocalDir: (path?: string | null) =>
    invoke<{ current_path: string; entries: SftpEntry[] }>("list_local_dir", {
      path: path || null,
    }),
  localDeleteEntry: (localPath: string, isDir: boolean) =>
    invoke<void>("local_delete_entry", { localPath, isDir }),
  localCreateDir: (localPath: string) =>
    invoke<void>("local_create_dir", { localPath }),
  localRenameEntry: (oldPath: string, newPath: string) =>
    invoke<void>("local_rename_entry", { oldPath, newPath }),
  connectSftp: (hostId: string) =>
    invoke<{ sftp_id: string; remote_home: string }>("connect_sftp", { hostId }),
  listRemoteDir: (sftpId: string, path: string) =>
    invoke<{ current_path: string; entries: SftpEntry[] }>("list_remote_dir", {
      sftpId,
      path,
    }),
  sftpUploadFile: (sftpId: string, localPath: string, remotePath: string) =>
    invoke<void>("sftp_upload_file", { sftpId, localPath, remotePath }),
  sftpDownloadFile: (sftpId: string, remotePath: string, localPath: string) =>
    invoke<void>("sftp_download_file", { sftpId, remotePath, localPath }),
  sftpCreateDir: (sftpId: string, remotePath: string) =>
    invoke<void>("sftp_create_dir", { sftpId, remotePath }),
  sftpDeleteEntry: (sftpId: string, remotePath: string, isDir: boolean) =>
    invoke<void>("sftp_delete_entry", { sftpId, remotePath, isDir }),
  sftpRenameEntry: (sftpId: string, oldPath: string, newPath: string) =>
    invoke<void>("sftp_rename_entry", { sftpId, oldPath, newPath }),
  closeSftp: (sftpId: string) => invoke<void>("close_sftp", { sftpId }),

  // Port Forwarding
  listPortForwards: () => invoke<PortForwardRule[]>("list_port_forwards"),
  savePortForward: (input: {
    id?: string | null;
    label: string;
    host_id: string;
    forward_type: string;
    bind_address: string;
    bind_port: number;
    target_address: string;
    target_port: number;
  }) => invoke<PortForwardRule>("save_port_forward", { input }),
  deletePortForward: (id: string) => invoke<void>("delete_port_forward", { id }),
  listPortForwardStatuses: () => invoke<PortForwardStatus[]>("list_port_forward_statuses"),
  startPortForward: (ruleId: string) => invoke<PortForwardStatus>("start_port_forward", { ruleId }),
  stopPortForward: (ruleId: string) => invoke<void>("stop_port_forward", { ruleId }),

  // Snippets
  listSnippets: () => invoke<SnippetRecord[]>("list_snippets"),
  saveSnippet: (payload: {
    id?: string | null;
    label: string;
    command: string;
    category: string;
  }) => invoke<SnippetRecord>("save_snippet", payload),
  deleteSnippet: (id: string) => invoke<void>("delete_snippet", { id }),

  // Clipboard & Drag-Drop Screenshot Support (Greenshot / Claude TUI)
  readClipboardForTerminal: () =>
    invoke<{ kind: string; content: string; saved_path?: string | null }>(
      "read_clipboard_for_terminal"
    ),
  saveDroppedFileBytes: (fileName: string, bytes: number[]) =>
    invoke<string>("save_dropped_file_bytes", { fileName, bytes }),

  // Window Controls
  windowMinimize: () => invoke<void>("window_minimize"),
  windowToggleMaximize: () => invoke<void>("window_toggle_maximize"),
  windowClose: () => invoke<void>("window_close"),

  // Files panel (src-tauri/src/files/commands.rs)
  filesContext: (target: FilesTarget) => invoke<FilesContext>("files_context", { target }),
  filesList: (target: FilesTarget, path: string) =>
    invoke<FileEntry[]>("files_list", { target, path }),
  filesRead: (target: FilesTarget, path: string) =>
    invoke<FileContent>("files_read", { target, path }),
  filesWrite: (
    target: FilesTarget,
    path: string,
    text: string,
    lineEnding: "lf" | "crlf",
    expectedMtimeMs: number | null
  ) => invoke<FileStat>("files_write", { target, path, text, lineEnding, expectedMtimeMs }),
  filesCreate: (target: FilesTarget, path: string, isDir: boolean) =>
    invoke<void>("files_create", { target, path, isDir }),
  filesRename: (target: FilesTarget, from: string, to: string) =>
    invoke<void>("files_rename", { target, from, to }),
  filesDelete: (target: FilesTarget, path: string, isDir: boolean) =>
    invoke<DeleteOutcome>("files_delete", { target, path, isDir }),
  filesStat: (target: FilesTarget, paths: string[]) =>
    invoke<FileStat[]>("files_stat", { target, paths }),
  filesWatch: (target: FilesTarget, dirs: string[], files: string[]) =>
    invoke<void>("files_watch", { target, dirs, files }),
  filesReveal: (target: FilesTarget, path: string) =>
    invoke<void>("files_reveal", { target, path }),
  onFilesChanged: (cb: (ev: FilesChangedEvent) => void): Promise<UnlistenFn> =>
    listen<FilesChangedEvent>("files-changed", (e) => cb(e.payload)),

  // Event Listeners
  onTerminalOutput: (cb: (ev: TerminalOutputEvent) => void): Promise<UnlistenFn> =>
    listen<TerminalOutputEvent>("terminal-output", (e) => cb(e.payload)),
  onTerminalExit: (cb: (ev: TerminalExitEvent) => void): Promise<UnlistenFn> =>
    listen<TerminalExitEvent>("terminal-exit", (e) => cb(e.payload)),
};

