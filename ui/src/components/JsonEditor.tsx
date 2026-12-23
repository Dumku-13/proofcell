import { lazy, Suspense } from "react";
import { Loading } from "./ui";

const Monaco = lazy(() => import("./MonacoEditor"));

export type JsonEditorProps = { value: string; onChange: (value: string) => void; label: string };

export function JsonEditor(props: JsonEditorProps) {
  return (
    <div className="h-[28rem] min-w-0 overflow-hidden">
      <Suspense fallback={<Loading rows={8} label="Loading the editor" />}>
        <Monaco {...props} />
      </Suspense>
    </div>
  );
}
