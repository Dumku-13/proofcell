import { lazy, Suspense } from "react";
import { Loading } from "./ui";

const Monaco = lazy(() => import("./MonacoViewer"));

export type CodeViewerProps = {
  path: string;
  content: string;
  /** Scrolled to and marked, 1-based. */
  line?: number | undefined;
  /** Other lines worth marking, such as where inputs are read. */
  marks?: { line: number; note: string }[];
  height?: string;
};

export function CodeViewer(props: CodeViewerProps) {
  return (
    <div style={{ height: props.height ?? "30rem" }} className="min-w-0 overflow-hidden">
      <Suspense fallback={<Loading rows={8} label="Loading code view" />}>
        <Monaco {...props} />
      </Suspense>
    </div>
  );
}
