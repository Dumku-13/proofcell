import { useQuery } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { findingsQuery, projectsQuery } from "../../api/queries";
import type { Finding, Severity } from "../../api/types";
import { FindingsBrowser } from "../../components/FindingsBrowser";
import { cx, Empty, ErrorNote, Loading, Screen, SeverityMark } from "../../components/ui";
import { filterFindings, onePerProblem } from "../../lib/filters";
import { plural } from "../../lib/format";
import { countSeverities, SEVERITIES, SEVERITY_LABEL, SEVERITY_TEXT } from "../../lib/severity";
import { useTitle } from "../../lib/useTitle";

export function FindingsScreen() {
  useTitle("Findings");
  const search = useSearch({ from: "/findings" });
  const navigate = useNavigate({ from: "/findings" });
  const findings = useQuery(findingsQuery());
  const projects = useQuery(projectsQuery);
  const names = new Map((projects.data ?? []).map((p) => [p.id, p.name]));

  /** Changing a filter keeps the others and drops the selection. */
  const set = (change: Partial<typeof search>) => {
    const next = { ...search, finding: undefined, ...change };
    const clean = Object.fromEntries(Object.entries(next).filter(([, v]) => v !== undefined && v !== ""));
    void navigate({ search: clean, replace: true });
  };
  const toggle = (severity: Severity) => {
    const on = new Set(search.severity ?? []);
    if (!on.delete(severity)) on.add(severity);
    set({ severity: on.size ? SEVERITIES.filter((s) => on.has(s)) : undefined });
  };

  const all: Finding[] = onePerProblem(findings.data ?? []);
  const shown = filterFindings(all, search);
  // Severity buttons count what the other filters leave.
  const counts = countSeverities(filterFindings(all, { ...search, severity: undefined }));
  const filtered = !!(search.severity ?? search.source ?? search.project ?? search.q);

  return (
    <Screen
      title="Findings"
      meta={
        findings.data &&
        all.length > 0 &&
        `${filtered ? `${shown.length} of ` : ""}${plural(all.length, "open problem")}. Each stays here until a later run or scan proves it fixed.`
      }
      bodyClass="flex flex-col lg:overflow-hidden"
    >
      <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-line px-4 py-2">
        <div role="group" aria-label="Severity" className="flex flex-wrap gap-1">
          {SEVERITIES.map((severity) => {
            const on = search.severity?.includes(severity) ?? false;
            return (
              <button
                key={severity}
                type="button"
                aria-pressed={on}
                onClick={() => toggle(severity)}
                className={cx("btn", on && "border-ink bg-raised")}
              >
                <span className={SEVERITY_TEXT[severity]}>
                  <SeverityMark severity={severity} />
                </span>
                {SEVERITY_LABEL[severity]}
                <span className="tabular-nums text-ink-3">{counts[severity]}</span>
              </button>
            );
          })}
        </div>
        <select className="input w-auto" aria-label="Found by" value={search.source ?? ""} onChange={(e) => set({ source: (e.target.value || undefined) as typeof search.source })}>
          <option value="">Any source</option>
          <option value="dynamic">Proven by request</option>
          <option value="static">Found in source</option>
        </select>
        <select className="input w-auto max-w-56" aria-label="Project" value={search.project ?? ""} onChange={(e) => set({ project: e.target.value || undefined })}>
          <option value="">All projects</option>
          {(projects.data ?? []).map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </select>
        <input
          type="search"
          className="input w-full sm:w-56"
          aria-label="Search findings"
          placeholder="Title, file, CWE, rule"
          value={search.q ?? ""}
          onChange={(e) => set({ q: e.target.value })}
        />
        {filtered && (
          <button type="button" className="btn btn-quiet" onClick={() => void navigate({ search: {}, replace: true })}>
            Clear filters
          </button>
        )}
      </div>
      {findings.isPending ? (
        <Loading rows={8} />
      ) : findings.isError ? (
        <ErrorNote className="m-4" error={findings.error} onRetry={() => void findings.refetch()} />
      ) : !shown.length ? (
        <Empty title={all.length ? "No finding matches these filters" : "No findings to show"}>
          {all.length
            ? null
            : "This says nothing about what was not tested or scanned. Test an endpoint or scan a project's source: findings from every project appear here."}
        </Empty>
      ) : (
        <div className="min-h-0 flex-1">
          <FindingsBrowser
            fill
            findings={shown}
            selected={search.finding}
            onSelect={(id) => void navigate({ search: { ...search, ...(id ? { finding: id } : { finding: undefined }) }, replace: true })}
            context={(f) => names.get(f.project_id)}
          />
        </div>
      )}
    </Screen>
  );
}
