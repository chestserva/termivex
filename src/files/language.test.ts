import { describe, expect, it } from "vitest";
import { languageForPath } from "./language";

describe("languageForPath", () => {
  it.each([
    ["D:\\terminux\\src\\App.tsx", "tsx"],
    ["src/lib.rs", "rust"],
    ["/home/dev/Cargo.toml", "toml"],
    ["scripts/release.mjs", "js"],
    ["deploy.sh", "shell"],
    ["README.md", "markdown"],
    ["Dockerfile", "plain"],
    ["config.YAML", "yaml"],
    ["main.py", "python"],
    ["package.json", "json"],
  ])("%s -> %s", (path, id) => {
    expect(languageForPath(path).id).toBe(id);
  });

  it("gives a readable label for the status bar", () => {
    expect(languageForPath("App.tsx").label).toBe("TypeScript React");
    expect(languageForPath("notes.txt").label).toBe("Plain Text");
  });
});
