import type { PathStyle } from "../types/models";

const HEAVY_FOLDERS = new Set(["node_modules", ".git", "target", "dist"]);

const sep = (style: PathStyle) => (style === "windows" ? "\\" : "/");

function trimTrailing(style: PathStyle, path: string): string {
  if (isRoot(style, path)) return path;
  return path.replace(style === "windows" ? /\\+$/ : /\/+$/, "");
}

/** `C:\`, `\\wsl.localhost\Distro\` style share roots, or `/`. */
function isRoot(style: PathStyle, path: string): boolean {
  if (style === "posix") return path === "/";
  return /^[A-Za-z]:\\?$/.test(path) || /^\\\\[^\\]+\\[^\\]+\\?$/.test(path);
}

export function joinPath(style: PathStyle, dir: string, name: string): string {
  const s = sep(style);
  return dir.endsWith(s) ? `${dir}${name}` : `${dir}${s}${name}`;
}

export function parentPath(style: PathStyle, path: string): string | null {
  const clean = trimTrailing(style, path);
  if (isRoot(style, clean)) return null;
  const s = sep(style);
  const idx = clean.lastIndexOf(s);
  if (idx < 0) return null;
  const parent = clean.slice(0, idx);
  if (style === "posix") return parent === "" ? "/" : parent;
  // "C:" -> "C:\"
  return /^[A-Za-z]:$/.test(parent) ? `${parent}\\` : parent;
}

export function baseName(style: PathStyle, path: string): string {
  const clean = trimTrailing(style, path);
  const idx = clean.lastIndexOf(sep(style));
  return idx < 0 ? clean : clean.slice(idx + 1);
}

/** Listed, but never auto-expanded or watched (can hold thousands of entries). */
export function isHeavyFolder(name: string): boolean {
  return HEAVY_FOLDERS.has(name);
}
