import { useQuery } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { CheckIcon, ProhibitIcon } from "@phosphor-icons/react";
import { auditQuery } from "../../api/queries";
import { cx, Empty, ErrorNote, Loading, Page, PageHeader, Panel, Prose } from "../../components/ui";
import { formatDateTime, formatTime, plural } from "../../lib/format";
import { reveal } from "../../lib/text";
import { useTitle } from "../../lib/useTitle";

const LIMIT = 500;

export function AuditScreen() {
  useTitle("Audit log");
  const { q = "", refused = false } = useSearch({ from: "/audit" });
  const navigate = useNavigate({ from: "/audit" });
  const audit = useQuery(auditQuery(LIMIT));
  const set = (next: { q?: string; refused?: boolean }) =>
    void navigate({ search: { ...(next.q ? { q: next.q } : {}), ...(next.refused ? { refused: true } : {}) }, replace: true });

  const all = audit.data ?? [];
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  const shown = all.filter(
    (line) =>
      (!refused || !line.allowed) &&
      words.every((w) => `${line.action} ${line.reason ?? ""} ${line.sandbox ?? ""}`.toLowerCase().includes(w)),
  );

  return (
    <Page>
      <PageHeader
        title="Audit log"
        meta={`Every run, request scope decision and kill switch change, newest first. ${audit.data && all.length >= LIMIT ? `Showing the latest ${LIMIT}.` : ""}`}
      />
      <div className="mb-3 flex flex-wrap items-center gap-3">
        <input type="search" className="input w-full sm:w-72" aria-label="Search the audit log" placeholder="Action, reason or sandbox" value={q} onChange={(e) => set({ q: e.target.value, refused })} />
        <label className="flex cursor-pointer items-center gap-2 text-sm">
          <input type="checkbox" className="size-4 accent-[var(--color-ink)]" checked={refused} onChange={(e) => set({ q, refused: e.target.checked })} />
          Refused only
        </label>
        {audit.data && <p className="text-sm text-ink-3">{plural(shown.length, "entry", "entries")}</p>}
      </div>
      <Panel>
        {audit.isPending ? (
          <Loading rows={8} />
        ) : audit.isError && !audit.data ? (
          <ErrorNote className="m-3" error={audit.error} onRetry={() => void audit.refetch()} />
        ) : !shown.length ? (
          <Empty title={all.length ? "Nothing matches" : "Nothing recorded yet"} />
        ) : (
          <div className="overflow-x-auto">
            <table className="data">
              <thead>
                <tr>
                  <th scope="col">Time</th>
                  <th scope="col">Decision</th>
                  <th scope="col">Action</th>
                  <th scope="col" className="hidden md:table-cell">
                    Sandbox
                  </th>
                </tr>
              </thead>
              <tbody>
                {shown.map((line, i) => (
                  <tr key={`${line.ts}-${i}`} className={cx(!line.allowed && "bg-danger/10")}>
                    <td className="w-px whitespace-nowrap font-mono text-xs text-ink-3">
                      <time dateTime={line.ts} title={formatDateTime(line.ts)}>
                        {formatTime(line.ts)}
                      </time>
                    </td>
                    <td className="w-px whitespace-nowrap">
                      {line.allowed ? (
                        <span className="flex items-center gap-1 text-ink-2">
                          <CheckIcon aria-hidden /> Allowed
                        </span>
                      ) : (
                        <span className="flex items-center gap-1 font-semibold text-danger">
                          <ProhibitIcon aria-hidden weight="bold" /> Refused
                        </span>
                      )}
                    </td>
                    <td className="[overflow-wrap:anywhere]">
                      <span className="font-mono text-xs">{reveal(line.action)}</span>
                      {line.reason && <span className="block text-sm text-ink-3"><Prose text={line.reason} /></span>}
                    </td>
                    <td className="hidden font-mono text-xs text-ink-3 md:table-cell">{line.sandbox?.slice(0, 8) ?? "-"}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Panel>
    </Page>
  );
}
