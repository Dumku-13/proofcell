import { useQuery } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { findingsQuery, projectQuery, semgrepQuery, useScanProject } from "../../api/queries";
import { FindingsBrowser } from "../../components/FindingsBrowser";
import { SemgrepSetup } from "../../components/Semgrep";
import { Empty, ErrorNote, Loading, Prose, SeveritySummary } from "../../components/ui";
import { countSeverities } from "../../lib/severity";
import { isScannerGap } from "../../lib/stack";

export function ScanTab({ projectId }: { projectId: string }) {
  const { finding } = useSearch({ from: "/projects/$projectId" });
  const navigate = useNavigate({ from: "/projects/$projectId" });
  const findings = useQuery(findingsQuery({ project: projectId }));
  const scan = useScanProject(projectId);
  const stack = useQuery(projectQuery(projectId)).data?.stack;
  const semgrep = useQuery(semgrepQuery).data?.state;
  // Semgrep is all that reads FastAPI source: without it a scan would read nothing.
  const nothingReads = stack === "fastapi" && semgrep !== undefined && semgrep !== "ready";
  // Everything found by reading the source. The server lists each open problem
  // once, so one that a run also saw carries that run, not the scan.
  const fromSource = findings.data?.filter((f) => f.source === "static") ?? [];
  // A scanner that did not run is not a problem in the code: it is said above the list, not listed in it.
  const gap = fromSource.find(isScannerGap);
  const scanned = fromSource.filter((f) => !isScannerGap(f));
  const unread = !!gap && stack === "fastapi";

  return (
    <div>
      <div className="flex flex-wrap items-center gap-3 border-b border-line px-4 py-2">
        <button type="button" className="btn btn-primary" disabled={scan.isPending || nothingReads} onClick={() => scan.mutate()}>
          {scan.isPending ? "Scanning source..." : "Scan whole project"}
        </button>
        <p className="max-w-[60ch] text-sm text-ink-3">
          {stack === "fastapi" ? "Semgrep reads" : "Reads"} every source file for input reaching dangerous calls, hard-coded secrets
          and weak settings. None of your code is run.
        </p>
      </div>
      {stack && <SemgrepSetup stack={stack} className="mx-4 my-2" />}
      {/* Said by the block above while Semgrep is missing; here for a scan that was made without it. */}
      {gap && (semgrep === "ready" || semgrep === undefined) && (
        <div className="untested mx-4 my-2 rounded-md border border-dashed border-medium py-2 pr-3 text-sm">
          <p className="font-semibold text-medium">
            {unread ? "Not tested: the last scan did not read the source." : "The last scan ran without Semgrep."}
          </p>
          <p className="max-w-[72ch] text-ink-2 [overflow-wrap:anywhere]">
            <Prose text={gap.description} />
          </p>
        </div>
      )}
      {scan.isError && <ErrorNote error={scan.error} className="mx-4 my-2" />}
      {scan.isSuccess && (
        <p role="status" className="border-b border-line px-4 py-1.5 text-sm">
          {stack === "fastapi" && scan.data.some(isScannerGap) ? (
            "Scan finished without reading the source. This says nothing about the code."
          ) : (
            <>
              Scan finished:{" "}
              <SeveritySummary words counts={countSeverities(scan.data.filter((f) => !isScannerGap(f)))} empty="no problems found in the source." />
            </>
          )}
        </p>
      )}
      {findings.isPending ? (
        <Loading />
      ) : findings.isError ? (
        <ErrorNote error={findings.error} onRetry={() => void findings.refetch()} />
      ) : !scanned.length ? (
        unread || nothingReads ? (
          <Empty title="Source not tested">Its endpoints can still be tested by sending requests to them.</Empty>
        ) : (
          <Empty title={scan.isSuccess ? "No problems found in the source" : "No scan results"}>
            {scan.isSuccess
              ? "A clean scan does not prove the app is safe. Test its endpoints as well."
              : "Run a scan to list source findings with file and line."}
          </Empty>
        )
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
