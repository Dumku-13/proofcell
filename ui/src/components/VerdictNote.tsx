import { Link } from "@tanstack/react-router";
import type { ReactNode } from "react";
import type { Verdict } from "../lib/verdict";
import { cx, Prose } from "./ui";

export function VerdictNote({
  verdict,
  projectId,
  action,
  className,
  sourceUnread,
}: {
  verdict: Verdict;
  /** Source analysis was part of the run and read nothing. */
  sourceUnread?: boolean;
  projectId: string;
  /** What can be done about checks that could not tell, from here. */
  action?: ReactNode;
  className?: string;
}) {
  return (
    <div className={cx("untested rounded-md border border-dashed border-medium py-2 pr-3 text-sm", className)}>
      {verdict.kind === "untested" ? (
        <p className="font-semibold text-medium">
          Not tested: no request was sent{sourceUnread ? "." : ". What is listed here comes from reading the source."}
        </p>
      ) : (
        <>
          <p className="font-semibold text-medium">
            Most checks could not tell: {verdict.inconclusive} of {verdict.ran} that ran are inconclusive. This is not a clean result.
          </p>
          {verdict.reason && (
            <p className="text-ink-2">
              <Prose text={verdict.reason} />
            </p>
          )}
          <div className="mt-1 flex flex-wrap items-center gap-x-4 gap-y-1">
            {action}
            <Link to="/projects/$projectId" params={{ projectId }} search={{ tab: "settings" }} className="link link-target">
              Open the project settings
            </Link>
          </div>
        </>
      )}
    </div>
  );
}
