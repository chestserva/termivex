import { describe, expect, it } from "vitest";
import type { FileContent } from "../types/models";
import { isDirty, openFilesReducer, saveBlockedReason, type OpenFile } from "./openFiles";

const PATH = "D:\\proj\\a.ts";

function content(text: string, mtime: number, size = text.length): FileContent {
  return { text, line_ending: "lf", size, mtime_ms: mtime };
}

function opened(text = "one", mtime = 100): OpenFile[] {
  return openFilesReducer([], { type: "opened", file: { ...content(text, mtime), path: PATH } });
}

describe("openFilesReducer", () => {
  it("reloads a clean file silently when the disk changes", () => {
    const state = openFilesReducer(opened(), {
      type: "diskChanged",
      path: PATH,
      content: content("two", 200),
    });
    expect(state[0]).toMatchObject({ savedText: "two", draft: "two", status: "clean", mtimeMs: 200 });
  });

  it("treats a disk change equal to the draft as clean, not a conflict", () => {
    let state = openFilesReducer(opened(), { type: "edited", path: PATH, draft: "two" });
    state = openFilesReducer(state, { type: "diskChanged", path: PATH, content: content("two", 200) });
    expect(state[0]).toMatchObject({ status: "clean", savedText: "two", mtimeMs: 200 });
    expect(isDirty(state[0])).toBe(false);
  });

  it("marks a conflict when the disk changes under unsaved edits, keeping the draft", () => {
    let state = openFilesReducer(opened(), { type: "edited", path: PATH, draft: "mine" });
    state = openFilesReducer(state, { type: "diskChanged", path: PATH, content: content("theirs", 200) });
    expect(state[0]).toMatchObject({ status: "conflict", draft: "mine", savedText: "theirs" });
    expect(isDirty(state[0])).toBe(true);
  });

  it("keepMine makes the next save overwrite; saving clears it", () => {
    let state = openFilesReducer(opened(), { type: "edited", path: PATH, draft: "mine" });
    state = openFilesReducer(state, { type: "diskChanged", path: PATH, content: content("theirs", 200) });
    state = openFilesReducer(state, { type: "keepMine", path: PATH });
    expect(state[0]).toMatchObject({ status: "dirty", overwriteOnSave: true });

    state = openFilesReducer(state, {
      type: "saved",
      path: PATH,
      text: "mine",
      stat: { path: PATH, exists: true, is_dir: false, size: 4, mtime_ms: 300 },
    });
    expect(state[0]).toMatchObject({ status: "clean", overwriteOnSave: false, mtimeMs: 300, savedText: "mine" });
  });

  it("keeps the draft of a dirty file deleted on disk", () => {
    let state = openFilesReducer(opened(), { type: "edited", path: PATH, draft: "mine" });
    state = openFilesReducer(state, { type: "diskDeleted", path: PATH });
    expect(state[0]).toMatchObject({ status: "deleted", draft: "mine", mtimeMs: null });
    expect(isDirty(state[0])).toBe(true);
  });

  it("marks a clean file deleted on disk without making it dirty", () => {
    const state = openFilesReducer(opened(), { type: "diskDeleted", path: PATH });
    expect(state[0].status).toBe("deleted");
    expect(isDirty(state[0])).toBe(false);
  });

  it("does not report our own save as a disk change", () => {
    let state = openFilesReducer(opened(), { type: "edited", path: PATH, draft: "mine" });
    state = openFilesReducer(state, {
      type: "saved",
      path: PATH,
      text: "mine",
      stat: { path: PATH, exists: true, is_dir: false, size: 4, mtime_ms: 300 },
    });
    const after = openFilesReducer(state, {
      type: "diskChanged",
      path: PATH,
      content: content("mine", 300, 4),
    });
    expect(after[0]).toMatchObject({ status: "clean", draft: "mine", mtimeMs: 300 });
  });

  it("reload replaces the draft with the disk version", () => {
    let state = openFilesReducer(opened(), { type: "edited", path: PATH, draft: "mine" });
    state = openFilesReducer(state, { type: "diskChanged", path: PATH, content: content("theirs", 200) });
    state = openFilesReducer(state, { type: "reload", path: PATH, content: content("theirs", 200) });
    expect(state[0]).toMatchObject({ status: "clean", draft: "theirs", savedText: "theirs" });
  });

  it("follows renames and removes closed files", () => {
    let state = openFilesReducer(opened(), { type: "renamed", from: PATH, to: "D:\\proj\\b.ts" });
    expect(state[0].path).toBe("D:\\proj\\b.ts");
    state = openFilesReducer(state, { type: "closed", path: "D:\\proj\\b.ts" });
    expect(state).toEqual([]);
  });

  // Final review #5: keystrokes typed while a save is in flight are not on disk yet
  it("keeps edits typed during a save marked unsaved", () => {
    let state = openFilesReducer(opened(), { type: "edited", path: PATH, draft: "two" });
    // save of "two" starts; the user keeps typing
    state = openFilesReducer(state, { type: "edited", path: PATH, draft: "two!" });
    state = openFilesReducer(state, {
      type: "saved",
      path: PATH,
      text: "two",
      stat: { path: PATH, exists: true, is_dir: false, size: 3, mtime_ms: 300 },
    });
    expect(state[0]).toMatchObject({ savedText: "two", draft: "two!", status: "dirty" });
    expect(isDirty(state[0])).toBe(true);
  });

  // Final review #6: Ctrl+S must not overwrite a disk change the user hasn't resolved
  it("blocks saving while a conflict is unresolved", () => {
    let state = openFilesReducer(opened(), { type: "edited", path: PATH, draft: "mine" });
    expect(saveBlockedReason(state[0])).toBeNull();
    state = openFilesReducer(state, { type: "diskChanged", path: PATH, content: content("theirs", 200) });
    expect(saveBlockedReason(state[0])).toMatch(/Reload or Keep mine/);
    state = openFilesReducer(state, { type: "keepMine", path: PATH });
    expect(saveBlockedReason(state[0])).toBeNull();
  });
});
