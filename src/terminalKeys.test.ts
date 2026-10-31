import { describe, expect, it } from "vitest";
import { isShiftEnter, SHIFT_ENTER_SEQUENCE } from "./terminalKeys";

const key = (init: Partial<KeyboardEvent>) =>
  ({ key: "Enter", shiftKey: false, ctrlKey: false, altKey: false, metaKey: false, isComposing: false, ...init }) as KeyboardEvent;

describe("isShiftEnter", () => {
  it("matches Shift+Enter only", () => {
    expect(isShiftEnter(key({ shiftKey: true }))).toBe(true);
    expect(isShiftEnter(key({}))).toBe(false);
    expect(isShiftEnter(key({ shiftKey: true, key: "a" }))).toBe(false);
  });

  it("leaves other modifier combinations alone", () => {
    expect(isShiftEnter(key({ shiftKey: true, ctrlKey: true }))).toBe(false);
    expect(isShiftEnter(key({ shiftKey: true, altKey: true }))).toBe(false);
    expect(isShiftEnter(key({ shiftKey: true, metaKey: true }))).toBe(false);
  });

  it("doesn't take the Enter that confirms IME input", () => {
    expect(isShiftEnter(key({ shiftKey: true, isComposing: true }))).toBe(false);
  });
});

describe("SHIFT_ENTER_SEQUENCE", () => {
  it("is ESC + CR, which CLIs read as a new line rather than submit", () => {
    expect(SHIFT_ENTER_SEQUENCE).toBe("\x1b\r");
  });
});
