import { ArrowsClockwiseIcon } from "@phosphor-icons/react";
import { useSyncProject } from "../api/queries";
import { ErrorNote } from "./ui";

/** Copies the original folder again, so changed code can be tested and compared. */
export function SyncProject({ id }: { id: string }) {
  const sync = useSyncProject(id);
  return (
    <>
      <button type="button" className="btn" disabled={sync.isPending} onClick={() => sync.mutate()}>
        <ArrowsClockwiseIcon aria-hidden />
        {sync.isPending ? "Copying..." : "Copy again"}
      </button>
      <span role="status" className="text-sm text-ink-3">
        {sync.isSuccess && "Copied. Run the endpoint to test the new code."}
      </span>
      {sync.isError && <ErrorNote error={sync.error} />}
    </>
  );
}
