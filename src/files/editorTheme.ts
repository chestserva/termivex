import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import type { Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { tags as t } from "@lezer/highlight";

// CodeMirror's highlighter needs concrete colors. These are the terminal's ANSI palette
// (TerminalWorkspace.tsx) so code reads the same in the editor and in `cat` output.
const KEYWORD = "#b98bb0";
const STRING = "#8fae7b";
const FUNCTION = "#7f9fbf";
const TYPE = "#d6a656";
const ATOM = "#e8a387";
const COMMENT = "#7a776f";

const chrome = EditorView.theme(
  {
    "&": {
      height: "100%",
      backgroundColor: "var(--color-canvas)",
      color: "var(--color-fg)",
      fontSize: "12.5px",
    },
    ".cm-scroller": {
      fontFamily: '"JetBrains Mono", "Cascadia Code", "Fira Code", Consolas, monospace',
      lineHeight: "1.6",
    },
    ".cm-content": { caretColor: "var(--color-accent)" },
    ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--color-accent)", borderLeftWidth: "2px" },
    "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection": {
      backgroundColor: "color-mix(in srgb, var(--color-accent) 30%, transparent)",
    },
    ".cm-gutters": {
      backgroundColor: "var(--color-chrome)",
      color: "var(--color-faint)",
      border: "none",
      borderRight: "1px solid var(--color-line-subtle)",
    },
    ".cm-activeLine": { backgroundColor: "color-mix(in srgb, var(--color-raised) 45%, transparent)" },
    ".cm-activeLineGutter": { backgroundColor: "var(--color-surface)", color: "var(--color-soft)" },
    ".cm-matchingBracket": {
      backgroundColor: "color-mix(in srgb, var(--color-accent) 22%, transparent)",
      outline: "none",
    },
    ".cm-searchMatch": { backgroundColor: "color-mix(in srgb, var(--color-warn) 30%, transparent)" },
    ".cm-searchMatch.cm-searchMatch-selected": {
      backgroundColor: "color-mix(in srgb, var(--color-accent) 40%, transparent)",
    },
    ".cm-panels": { backgroundColor: "var(--color-surface)", color: "var(--color-fg)" },
    ".cm-panels.cm-panels-bottom": { borderTop: "1px solid var(--color-line)" },
    ".cm-textfield": {
      backgroundColor: "var(--color-chrome)",
      border: "1px solid var(--color-line)",
      color: "var(--color-fg)",
      borderRadius: "6px",
    },
    ".cm-button": {
      backgroundImage: "none",
      backgroundColor: "var(--color-raised)",
      border: "1px solid var(--color-line)",
      color: "var(--color-fg)",
      borderRadius: "6px",
    },
  },
  { dark: true }
);

const highlight = HighlightStyle.define([
  { tag: [t.keyword, t.modifier, t.operatorKeyword, t.controlKeyword], color: KEYWORD },
  { tag: [t.string, t.special(t.string), t.regexp], color: STRING },
  { tag: [t.function(t.variableName), t.function(t.propertyName)], color: FUNCTION },
  { tag: [t.typeName, t.className, t.namespace, t.tagName], color: TYPE },
  { tag: [t.number, t.bool, t.null, t.atom, t.attributeName], color: ATOM },
  { tag: [t.comment, t.lineComment, t.blockComment], color: COMMENT, fontStyle: "italic" },
  { tag: [t.heading], color: ATOM, fontWeight: "600" },
  { tag: [t.link, t.url], color: FUNCTION, textDecoration: "underline" },
  { tag: [t.propertyName], color: "var(--color-soft)" },
]);

export const terminuxEditorTheme: Extension = [chrome, syntaxHighlighting(highlight)];
