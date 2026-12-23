import { useQuery } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { findingsQuery, useScanProject } from "../../api/queries";
import { FindingsBrowser } from "../../components/FindingsBrowser";
import { Empty, ErrorNote, Loading, SeveritySummary } from "../../components/ui";
import { countSeverities } from "../../lib/severity";

export function ScanTab({ projectId }: { projectId: string }) {
  const { finding } = useSearch({ from: "/projects/$projectId" });
  const navigate = useNavigate({ from: "/projects/$projectId" });
  const findings = useQuery(findingsQuery({ project: projectId }));
  const scan = useScanProject(projectId);
  // Everything found by reading the source. The server lists each open problem
  // once, so one that a run also saw carries that run, not the scan.
  const scanned = findings.data?.filter((f) => f.source === "static") ?? [];

  return (
    <div>
      <div className="flex flex-wrap items-center gap-3 border-b border-line px-4 py-2">
        <button type="button" className="btn btn-primary" disabled={scan.isPending} onClick={() => scan.mutate()}>
          {scan.isPending ? "Scanning source..." : "Scan whole project"}
        </button>
        <p className="max-w-[60ch] text-sm text-ink-3">
          Reads every source file for input reaching dangerous calls, hard-coded secrets and weak settings. Nothing is run.
        </p>
      </div>
      {scan.isError && <ErrorNote error={scan.error} className="mx-4 my-2" />}
      {scan.isSuccess && (
        <p role="status" className="border-b border-line px-4 py-1.5 text-sm">
          Scan finished: <SeveritySummary words counts={countSeverities(scan.data)} empty="no problems found in the source." />
        </p>
      )}
      {findings.isPending ? (
        <Loading />
      ) : findings.isError ? (
        <ErrorNote error={findings.error} onRetry={() => void findings.refetch()} />
      ) : !scanned.length ? (
        <Empty title={scan.isSuccess ? "No problems found in the source" : "No scan results"}>
          {scan.isSuccess
            ? "A clean scan does not prove the app is safe. Test its endpoints as well."
            : "Run a scan to list source findings with file and line."}
        </Empty>
      ) : (
        <FindingsBrowser
          findings={scanned}
          selected={finding}
          onSelect={(id) => void navigate({ search: id ? { tab: "scan", finding: id } : { tab: "scan" }, replace: true })}
        />
      )}
    </div>
  );
}
