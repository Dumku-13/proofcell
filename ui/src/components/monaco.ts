/**
 * Monaco from our own bundle: the editor core, two highlighters, find and folding.
 * No language service and no link detection, so file content stays inert text.
 */
import * as monaco from "monaco-editor/editor/editor.api";
import "monaco-editor/features/find/register";
import "monaco-editor/features/folding/register";
import "monaco-editor/languages/definitions/javascript/register";
import "monaco-editor/languages/definitions/typescript/register";
import EditorWorker from "monaco-editor/editor/editor.worker?worker";

self.MonacoEnvironment = { getWorker: () => new EditorWorker() };

monaco.editor.defineTheme("proofcell", {
  base: "vs-dark",
  inherit: true,
  rules: [
    // Light enough to read on the marked line too.
    { token: "comment", foreground: "93adae", fontStyle: "italic" },
    { token: "keyword", foreground: "8fd0ff" },
    { token: "string", foreground: "cde2b4" },
    { token: "number", foreground: "e3c48f" },
    { token: "type", foreground: "9fe3da" },
  ],
  colors: {
    "editor.background": "#0d1b1e",
    "editorLineNumber.foreground": "#8ea9aa",
    "editorLineNumber.activeForeground": "#e4eeeb",
    "editor.lineHighlightBackground": "#12252a",
    "editorGutter.background": "#0d1b1e",
  },
});

export { monaco };
