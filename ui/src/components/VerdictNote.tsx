import { Link } from "@tanstack/react-router";
import type { Verdict } from "../lib/verdict";
import { cx, Prose } from "./ui";

export function VerdictNote({ verdict, projectId, className }: { verdict: Verdict; projectId: string; className?: string }) {
  return (
    <div className={cx("hatch rounded-md border border-dashed border-medium px-3 py-2 text-sm", className)}>
      {verdict.kind === "untested" ? (
        <p className="font-semibold text-medium">Not tested: no request was sent. What is listed here comes from reading the source.</p>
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
          <p>
            <Link to="/projects/$projectId" params={{ projectId }} search={{ tab: "settings" }} className="link link-target">
              Open the project settings
            </Link>
          </p>
        </>
      )}
    </div>
  );
}
