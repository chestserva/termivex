import React, { useEffect, useRef } from "react";
import { Compartment, EditorState } from "@codemirror/state";
import {
  drawSelection,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  keymap,
  lineNumbers,
} from "@codemirror/view";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { bracketMatching, indentOnInput } from "@codemirror/language";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { languageForPath } from "../../files/language";
import { terminuxEditorTheme } from "../../files/editorTheme";

interface CodeEditorProps {
  path: string;
  value: string;
  onChange: (text: string) => void;
  onSave: () => void;
  onCursor?: (line: number, col: number) => void;
}

/**
 * One CodeMirror view; switching `path` swaps in that file's own EditorState so undo
 * history and cursor survive tab switches. External `value` changes (disk reloads)
 * replace the document without echoing back through `onChange`.
 */
export const CodeEditor: React.FC<CodeEditorProps> = ({ path, value, onChange, onSave, onCursor }) => {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const viewRef = useRef<EditorView | null>(null);
  const statesRef = useRef<Map<string, EditorState>>(new Map());
  const pathRef = useRef(path);
  const languageRef = useRef(new Compartment());
  const applyingExternalRef = useRef(false);
  const callbacksRef = useRef({ onChange, onSave, onCursor });
  callbacksRef.current = { onChange, onSave, onCursor };

  const makeState = (doc: string) =>
    EditorState.create({
      doc,
      extensions: [
        lineNumbers(),
        highlightActiveLineGutter(),
        highlightActiveLine(),
        drawSelection(),
        history(),
        indentOnInput(),
        bracketMatching(),
        highlightSelectionMatches(),
        search({ top: false }),
        keymap.of([
          {
            key: "Mod-s",
            preventDefault: true,
            run: () => {
              callbacksRef.current.onSave();
              return true;
            },
          },
          indentWithTab,
          ...defaultKeymap,
          ...historyKeymap,
          ...searchKeymap,
        ]),
        languageRef.current.of([]),
        terminuxEditorTheme,
        EditorView.updateListener.of((update) => {
          if (update.docChanged && !applyingExternalRef.current) {
            callbacksRef.current.onChange(update.state.doc.toString());
          }
          if (update.selectionSet || update.docChanged) {
            const head = update.state.selection.main.head;
            const line = update.state.doc.lineAt(head);
            callbacksRef.current.onCursor?.(line.number, head - line.from + 1);
          }
        }),
      ],
    });

  const loadLanguage = (forPath: string) => {
    languageForPath(forPath)
      .load()
      .then((ext) => {
        const view = viewRef.current;
        if (view && pathRef.current === forPath) {
          view.dispatch({ effects: languageRef.current.reconfigure(ext) });
        }
      })
      .catch(() => {});
  };

  // Create the view once
  useEffect(() => {
    if (!hostRef.current) return;
    const view = new EditorView({ state: makeState(value), parent: hostRef.current });
    viewRef.current = view;
    loadLanguage(path);
    return () => {
      view.destroy();
      viewRef.current = null;
    };
  }, []);

  // Switch files: park the old state, restore (or create) the new one
  useEffect(() => {
    const view = viewRef.current;
    if (!view || pathRef.current === path) return;
    statesRef.current.set(pathRef.current, view.state);
    pathRef.current = path;
    const cached = statesRef.current.get(path);
    view.setState(cached && cached.doc.toString() === value ? cached : makeState(value));
    loadLanguage(path);
    view.focus();
  }, [path]);

  // Disk reloads / "Reload": replace the document when it differs from what the user sees
  useEffect(() => {
    const view = viewRef.current;
    if (!view || pathRef.current !== path) return;
    const current = view.state.doc.toString();
    if (current === value) return;
    applyingExternalRef.current = true;
    view.dispatch({
      changes: { from: 0, to: current.length, insert: value },
      selection: { anchor: Math.min(view.state.selection.main.head, value.length) },
    });
    applyingExternalRef.current = false;
  }, [path, value]);

  return <div ref={hostRef} className="h-full w-full overflow-hidden" />;
};
