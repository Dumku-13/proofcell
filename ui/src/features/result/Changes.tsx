import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { diffQuery } from "../../api/queries";
import type { Finding } from "../../api/types";
import { SyncProject } from "../../components/SyncProject";
import { cx, Empty, ErrorNote, Loading, Panel, SeverityTag, Prose, FoundBy } from "../../components/ui";
import { formatDateTime } from "../../lib/format";
import { bySeverity } from "../../lib/severity";

export function Changes({ sessionId }: { sessionId: string }) {
  const diff = useQuery(diffQuery(sessionId));
  if (diff.isPending) return <Loading />;
  if (diff.isError) return <ErrorNote error={diff.error} onRetry={() => void diff.refetch()} />;
  if (!diff.data) {
    return (
      <Empty title="Nothing to compare with">
        This is the first completed run of the endpoint. Run it again after a change to see what was fixed.
      </Empty>
    );
  }
  const { before, fixed, remaining, unverified } = diff.data;
  const added = diff.data.new;
  const groups: { title: string; means: string; findings: Finding[]; run: string; tone: string }[] = [
    { title: "New", means: "Not in the earlier run.", findings: added, run: sessionId, tone: "text-high" },
    {
      title: "Not verified",
      means: "Gone, but this run did not examine the same thing well enough to call it fixed.",
      findings: unverified,
      run: before.id,
      tone: "text-medium",
    },
    { title: "Still there", means: "Found in both runs.", findings: remaining, run: sessionId, tone: "text-ink" },
    { title: "Fixed", means: "Gone, and this run examined the same thing again and found nothing.", findings: fixed, run: before.id, tone: "text-pass" },
  ];
  return (
    <div>
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-line px-4 py-2">
        <p className="mr-auto text-sm text-ink-3">
        Compared with the run of{" "}
        <Link to="/runs/$sessionId/result" params={{ sessionId: before.id }} className="link">
          {formatDateTime(before.created_at)}
        </Link>
        . Changed the code? Copy it again, then use Run again.
      </p>
      <SyncProject id={before.project_id} />
      </div>
      {groups.map((group) =>
        group.findings.length ? (
          <Panel key={group.title} title={<span className={group.tone}>{`${group.title} (${group.findings.length})`}</span>}>
            <p className="px-4 py-1.5 text-xs text-ink-3">{group.means}</p>
            <ul className="divide-y divide-line border-t border-line">
              {[...group.findings].sort(bySeverity).map((f) => (
                <li key={f.id}>
                  <Link to="/runs/$sessionId/result" params={{ sessionId: group.run }} search={{ finding: f.id }} className="row-link px-4 py-1.5">
                    <span className="flex items-center justify-between gap-2">
                      <SeverityTag severity={f.severity} className="text-xs" />
                      <FoundBy source={f.source} />
                    </span>
                    <span className={cx("block text-sm [overflow-wrap:anywhere]", group.title === "Fixed" && "line-through decoration-ink-3")}>
                      <Prose text={f.title} />
                    </span>
                  </Link>
                </li>
              ))}
            </ul>
          </Panel>
        ) : (
          <p key={group.title} className="border-b border-line px-4 py-1.5 text-sm text-ink-3">
            {group.title}: none
          </p>
        ),
      )}
    </div>
  );
}
