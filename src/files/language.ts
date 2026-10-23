import type { Extension } from "@codemirror/state";

export interface LanguageInfo {
  id: string;
  /** Shown in the editor status bar */
  label: string;
  /** Loaded on first use so unused languages never reach the startup bundle */
  load: () => Promise<Extension>;
}

const none = async (): Promise<Extension> => [];

const LANGUAGES: Record<string, LanguageInfo> = {
  tsx: {
    id: "tsx",
    label: "TypeScript React",
    load: async () => (await import("@codemirror/lang-javascript")).javascript({ jsx: true, typescript: true }),
  },
  ts: {
    id: "ts",
    label: "TypeScript",
    load: async () => (await import("@codemirror/lang-javascript")).javascript({ typescript: true }),
  },
  jsx: {
    id: "jsx",
    label: "JavaScript React",
    load: async () => (await import("@codemirror/lang-javascript")).javascript({ jsx: true }),
  },
  js: {
    id: "js",
    label: "JavaScript",
    load: async () => (await import("@codemirror/lang-javascript")).javascript(),
  },
  rust: { id: "rust", label: "Rust", load: async () => (await import("@codemirror/lang-rust")).rust() },
  json: { id: "json", label: "JSON", load: async () => (await import("@codemirror/lang-json")).json() },
  css: { id: "css", label: "CSS", load: async () => (await import("@codemirror/lang-css")).css() },
  html: { id: "html", label: "HTML", load: async () => (await import("@codemirror/lang-html")).html() },
  markdown: {
    id: "markdown",
    label: "Markdown",
    load: async () => (await import("@codemirror/lang-markdown")).markdown(),
  },
  python: {
    id: "python",
    label: "Python",
    load: async () => (await import("@codemirror/lang-python")).python(),
  },
  yaml: { id: "yaml", label: "YAML", load: async () => (await import("@codemirror/lang-yaml")).yaml() },
  toml: {
    id: "toml",
    label: "TOML",
    load: async () => {
      const [{ StreamLanguage }, { toml }] = await Promise.all([
        import("@codemirror/language"),
        import("@codemirror/legacy-modes/mode/toml"),
      ]);
      return StreamLanguage.define(toml);
    },
  },
  shell: {
    id: "shell",
    label: "Shell",
    load: async () => {
      const [{ StreamLanguage }, { shell }] = await Promise.all([
        import("@codemirror/language"),
        import("@codemirror/legacy-modes/mode/shell"),
      ]);
      return StreamLanguage.define(shell);
    },
  },
  plain: { id: "plain", label: "Plain Text", load: none },
};

const BY_EXTENSION: Record<string, string> = {
  tsx: "tsx",
  ts: "ts",
  mts: "ts",
  cts: "ts",
  jsx: "jsx",
  js: "js",
  mjs: "js",
  cjs: "js",
  rs: "rust",
  json: "json",
  jsonc: "json",
  css: "css",
  scss: "css",
  html: "html",
  htm: "html",
  md: "markdown",
  markdown: "markdown",
  py: "python",
  yml: "yaml",
  yaml: "yaml",
  toml: "toml",
  sh: "shell",
  bash: "shell",
  zsh: "shell",
};

export function languageForPath(path: string): LanguageInfo {
  const name = path.split(/[\\/]/).pop() ?? path;
  const dot = name.lastIndexOf(".");
  const ext = dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
  return LANGUAGES[BY_EXTENSION[ext] ?? "plain"];
}
