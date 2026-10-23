import type { FileContent, FileStat } from "../types/models";

/** One file open in the editor. `savedText` mirrors disk; `draft` is what the user sees. */
export interface OpenFile {
  path: string;
  savedText: string;
  draft: string;
  mtimeMs: number | null;
  size: number;
  lineEnding: "lf" | "crlf";
  status: "clean" | "dirty" | "conflict" | "deleted";
  /** Set by "Keep mine": the next save overwrites whatever is on disk. */
  overwriteOnSave: boolean;
}

export type OpenFilesAction =
  | { type: "opened"; file: FileContent & { path: string } }
  | { type: "edited"; path: string; draft: string }
  /** `text` is what was written; the draft may have moved on while the save ran */
  | { type: "saved"; path: string; text: string; stat: FileStat }
  | { type: "diskChanged"; path: string; content: FileContent }
  | { type: "diskDeleted"; path: string }
  | { type: "keepMine"; path: string }
  | { type: "reload"; path: string; content: FileContent }
  | { type: "renamed"; from: string; to: string }
  | { type: "closed"; path: string };

/** Why Ctrl+S must not write right now, or null when saving is fine. */
export function saveBlockedReason(f: OpenFile): string | null {
  return f.status === "conflict"
    ? "This file changed on disk — choose Reload or Keep mine before saving."
    : null;
}

/** Unsaved typing that closing the editor would lose. A clean file deleted on disk isn't dirty. */
export function isDirty(f: OpenFile): boolean {
  return f.draft !== f.savedText || f.status === "conflict";
}

function fromDisk(f: OpenFile, content: FileContent): OpenFile {
  return {
    ...f,
    savedText: content.text,
    draft: content.text,
    mtimeMs: content.mtime_ms ?? null,
    size: content.size,
    lineEnding: content.line_ending,
    status: "clean",
    overwriteOnSave: false,
  };
}

function update(state: OpenFile[], path: string, fn: (f: OpenFile) => OpenFile): OpenFile[] {
  return state.map((f) => (f.path === path ? fn(f) : f));
}

function movedPath(path: string, from: string, to: string): string {
  if (path === from) return to;
  for (const s of ["\\", "/"]) {
    if (path.startsWith(from + s)) return to + path.slice(from.length);
  }
  return path;
}

export function openFilesReducer(state: OpenFile[], action: OpenFilesAction): OpenFile[] {
  switch (action.type) {
    case "opened": {
      if (state.some((f) => f.path === action.file.path)) return state;
      const blank: OpenFile = {
        path: action.file.path,
        savedText: "",
        draft: "",
        mtimeMs: null,
        size: 0,
        lineEnding: "lf",
        status: "clean",
        overwriteOnSave: false,
      };
      return [...state, fromDisk(blank, action.file)];
    }

    case "edited":
      return update(state, action.path, (f) => ({
        ...f,
        draft: action.draft,
        status:
          f.status === "conflict" || f.status === "deleted"
            ? f.status
            : action.draft === f.savedText
            ? "clean"
            : "dirty",
      }));

    case "saved":
      return update(state, action.path, (f) => ({
        ...f,
        savedText: action.text,
        mtimeMs: action.stat.mtime_ms ?? null,
        size: action.stat.size,
        status: f.draft === action.text ? "clean" : "dirty",
        overwriteOnSave: false,
      }));

    case "diskChanged":
      return update(state, action.path, (f) => {
        const c = action.content;
        // Our own save (or a no-op touch): nothing new on disk.
        if (f.status !== "deleted" && (c.mtime_ms ?? null) === f.mtimeMs && c.size === f.size) {
          return f;
        }
        if (f.draft === f.savedText || c.text === f.draft) return fromDisk(f, c);
        return {
          ...f,
          savedText: c.text,
          mtimeMs: c.mtime_ms ?? null,
          size: c.size,
          lineEnding: c.line_ending,
          status: "conflict",
          overwriteOnSave: false,
        };
      });

    case "diskDeleted":
      return update(state, action.path, (f) => ({ ...f, status: "deleted", mtimeMs: null }));

    case "keepMine":
      return update(state, action.path, (f) => ({ ...f, status: "dirty", overwriteOnSave: true }));

    case "reload":
      return update(state, action.path, (f) => fromDisk(f, action.content));

    case "renamed":
      return state.map((f) => ({ ...f, path: movedPath(f.path, action.from, action.to) }));

    case "closed":
      return state.filter((f) => f.path !== action.path);
  }
}
