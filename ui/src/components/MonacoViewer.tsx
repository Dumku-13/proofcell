import { useEffect, useRef } from "react";
import { inlineCode, reveal } from "../lib/text";
import type { CodeViewerProps } from "./CodeViewer";
import { monaco } from "./monaco";

const language = (path: string) => (/\.(c|m)?tsx?$/.test(path) ? "typescript" : /\.((c|m)?jsx?|json)$/.test(path) ? "javascript" : "plaintext");

export default function MonacoViewer({ path, content, line, marks }: CodeViewerProps) {
  const host = useRef<HTMLDivElement>(null);
  const editor = useRef<ReturnType<typeof monaco.editor.create> | null>(null);
  const decorations = useRef<ReturnType<NonNullable<typeof editor.current>["createDecorationsCollection"]> | null>(null);

  useEffect(() => {
    if (!host.current) return;
    const instance = monaco.editor.create(host.current, {
      theme: "proofcell",
      readOnly: true,
      domReadOnly: true,
      automaticLayout: true,
      minimap: { enabled: false },
      links: false,
      contextmenu: false,
      scrollBeyondLastLine: false,
      fontFamily: '"IBM Plex Mono", Consolas, monospace',
      fontSize: 12.5,
      lineHeight: 20,
      lineNumbersMinChars: 3,
      renderLineHighlight: "line",
      // A read-only view must not swallow Tab: keyboard users need to leave it.
      tabFocusMode: true,
      ariaLabel: "Source code, read only",
      unicodeHighlight: { ambiguousCharacters: true, invisibleCharacters: true },
    });
    editor.current = instance;
    decorations.current = instance.createDecorationsCollection();
    return () => {
      instance.getModel()?.dispose();
      instance.dispose();
      editor.current = null;
    };
  }, []);

  useEffect(() => {
    const instance = editor.current;
    if (!instance) return;
    const previous = instance.getModel();
    const model = monaco.editor.createModel(content, language(path));
    instance.setModel(model);
    previous?.dispose();
  }, [path, content]);

  useEffect(() => {
    const instance = editor.current;
    if (!instance) return;
    const all = [
      ...(marks ?? []).map((m) => ({ line: m.line, note: m.note, main: false })),
      ...(line ? [{ line, note: "", main: true }] : []),
    ];
    decorations.current?.set(
      all.map((m) => ({
        range: new monaco.Range(m.line, 1, m.line, 1),
        options: {
          isWholeLine: true,
          className: m.main ? "code-line-main" : "code-line-mark",
          linesDecorationsClassName: m.main ? "code-gutter-main" : "code-gutter-mark",
          ...(m.note ? { hoverMessage: { value: hoverText(m.note) } } : {}),
        },
      })),
    );
    if (line) {
      instance.setPosition({ lineNumber: line, column: 1 });
      instance.revealLineInCenter(line);
    }
  }, [path, content, line, marks]);

  return <div ref={host} className="h-full w-full" />;
}

/** Markdown for a note: its inline code stays code, everything else is literal text. */
const hoverText = (note: string) =>
  inlineCode(reveal(note))
    .map((span) => (span.code ? `\`${span.text}\`` : span.text.replace(/[\\`*_[\]<>]/g, "\\$&")))
    .join("");
