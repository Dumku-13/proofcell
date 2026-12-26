import { Link } from "@tanstack/react-router";
import type { Project, Session } from "../api/types";
import { errorHeadline } from "../lib/text";
import { formatAgo, formatDateTime, isFinal } from "../lib/format";
import { describeWarning } from "../lib/failure";
import { doubtOf } from "../lib/verdict";
import { Prose, SeveritySummary, StatusTag } from "./ui";

export function SessionLink({ session, children, className }: { session: Session; children: React.ReactNode; className?: string }) {
  return isFinal(session.status) ? (
    <Link to="/runs/$sessionId/result" params={{ sessionId: session.id }} className={className}>
      {children}
    </Link>
  ) : (
    <Link to="/runs/$sessionId" params={{ sessionId: session.id }} className={className}>
      {children}
    </Link>
  );
}

export function SessionTable({ sessions, projects, showProject = true }: { sessions: Session[]; projects: Project[]; showProject?: boolean }) {
  const names = new Map(projects.map((p) => [p.id, p.name]));
  return (
    <div className="overflow-x-auto">
      <table className="data">
        <thead>
          <tr>
            <th scope="col">Endpoint</th>
            {showProject && <th scope="col" className="hidden md:table-cell">Project</th>}
            <th scope="col">Status</th>
            <th scope="col">Findings</th>
            <th scope="col" className="hidden sm:table-cell">Started</th>
          </tr>
        </thead>
        <tbody>
          {sessions.map((session) => (
            <tr key={session.id}>
              <td>
                <SessionLink session={session} className="link link-target font-mono [overflow-wrap:anywhere]">
                  {session.endpoint_id}
                </SessionLink>
                {/* The columns a narrow screen leaves out: the same endpoint can be in two projects. */}
                <p className="text-xs text-ink-3 md:hidden">
                  {showProject && <span>{names.get(session.project_id) ?? "Deleted project"}</span>}
                  <span className="sm:hidden">
                    {showProject && ", "}
                    {formatAgo(session.created_at)}
                  </span>
                </p>
                {session.error && (
                  <p className="mt-0.5 max-w-[60ch] text-xs text-danger [overflow-wrap:anywhere]"><Prose text={errorHeadline(session.error)} /></p>
                )}
                {session.warnings.map(describeWarning).map((warning) => (
                  <p key={warning.detail} className="mt-0.5 text-xs font-semibold text-danger">
                    {warning.title}
                  </p>
                ))}
              </td>
              {showProject && <td className="hidden md:table-cell">{names.get(session.project_id) ?? "Deleted project"}</td>}
              <td>
                <StatusTag status={session.status} />
              </td>
              <td className="[&>span]:flex-nowrap">
                <SeveritySummary counts={session.counts} doubt={doubtOf(session)} empty={session.status === "completed" ? "None" : "-"} />
              </td>
              <td className="hidden whitespace-nowrap text-ink-3 sm:table-cell">
                <time dateTime={session.created_at} title={formatDateTime(session.created_at)}>
                  {formatAgo(session.created_at)}
                </time>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
