/** What Shift+Enter sends: ESC + CR, which CLIs read as a new line rather than submit. */
export const SHIFT_ENTER_SEQUENCE = "\x1b\r";

export function isShiftEnter(ev: KeyboardEvent): boolean {
  return (
    ev.key === "Enter" &&
    ev.shiftKey &&
    !ev.ctrlKey &&
    !ev.altKey &&
    !ev.metaKey &&
    !ev.isComposing
  );
}
