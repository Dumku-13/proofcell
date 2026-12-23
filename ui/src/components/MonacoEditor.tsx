import { useEffect, useRef } from "react";
import type { JsonEditorProps } from "./JsonEditor";
import { monaco } from "./monaco";

export default function MonacoEditor({ value, onChange, label }: JsonEditorProps) {
  const host = useRef<HTMLDivElement>(null);
  const editor = useRef<ReturnType<typeof monaco.editor.create> | null>(null);
  const changed = useRef(onChange);
  useEffect(() => {
    changed.current = onChange;
  }, [onChange]);

  useEffect(() => {
    if (!host.current) return;
    const instance = monaco.editor.create(host.current, {
      theme: "proofcell",
      // JSON is coloured well enough as JavaScript, without a language service.
      language: "javascript",
      automaticLayout: true,
      minimap: { enabled: false },
      links: false,
      scrollBeyondLastLine: false,
      fontFamily: '"Commit Mono", Consolas, monospace',
      fontSize: 12.5,
      lineHeight: 20,
      lineNumbersMinChars: 3,
      tabSize: 2,
      // Tab moves on, so the editor is no keyboard trap; Ctrl+M switches that.
      tabFocusMode: true,
      ariaLabel: label,
      unicodeHighlight: { ambiguousCharacters: true, invisibleCharacters: true },
    });
    editor.current = instance;
    const listener = instance.onDidChangeModelContent(() => changed.current(instance.getValue()));
    return () => {
      listener.dispose();
      instance.getModel()?.dispose();
      instance.dispose();
      editor.current = null;
    };
  }, [label]);

  useEffect(() => {
    const instance = editor.current;
    if (instance && instance.getValue() !== value) instance.setValue(value);
  }, [value]);

  return <div ref={host} className="h-full w-full" />;
}
