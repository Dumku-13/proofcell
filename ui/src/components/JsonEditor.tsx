import { lazy, Suspense } from "react";
import { Loading } from "./ui";

const Monaco = lazy(() => import("./MonacoEditor"));

export type JsonEditorProps = { value: string; onChange: (value: string) => void; label: string };

export function JsonEditor(props: JsonEditorProps) {
  return (
    // A fixed height while stacked, and all that is left of the pane beside the reading.
    <div className="relative h-[28rem] min-w-0 overflow-hidden lg:h-auto lg:min-h-0 lg:flex-1">
      <div className="absolute inset-0">
        <Suspense fallback={<Loading rows={8} label="Loading the editor" />}>
          <Monaco {...props} />
        </Suspense>
      </div>
    </div>
  );
}
