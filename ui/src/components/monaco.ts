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
    { token: "comment", foreground: "9aa6b8", fontStyle: "italic" },
    { token: "keyword", foreground: "9fc1f5" },
    { token: "string", foreground: "c9d8b0" },
    { token: "number", foreground: "e3c48f" },
    { token: "type", foreground: "a8d8d2" },
  ],
  colors: {
    "editor.background": "#13171c",
    "editorLineNumber.foreground": "#8f9bad",
    "editorLineNumber.activeForeground": "#e7ecf2",
    "editor.lineHighlightBackground": "#1c222b",
    "editorGutter.background": "#13171c",
  },
});

export { monaco };
