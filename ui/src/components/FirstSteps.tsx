/**
 * The way from an empty start to a first result: the apps with planted flaws that come with
 * Proofcell, and what each step does and how long it takes.
 */
import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { PackageIcon } from "@phosphor-icons/react";
import { findingsQuery, sampleAppsQuery, sessionsQuery, useImportProject } from "../api/queries";
import type { SampleApp } from "../api/types";
import { words } from "../lib/stack";
import { cx, ErrorNote } from "./ui";

export const FIRST_RUN_TIME =
  "The first run of an endpoint takes one to two minutes, because the app's packages are installed. Later runs take well under a minute.";

/** Nothing is shown where the server has no sample apps. */
export function SampleApps({ className }: { className?: string }) {
  const samples = useQuery(sampleAppsQuery).data;
  const importProject = useImportProject();
  const navigate = useNavigate();
  if (!samples?.length) return null;

  // Not a callback of `mutate`: on the empty overview the import itself takes this block away, and
  // React Query then drops that callback.
  const open = (sample: SampleApp) =>
    void importProject.mutateAsync({ path: sample.path }).then(
      (project) => navigate({ to: "/projects/$projectId", params: { projectId: project.id } }),
      () => {}, // Shown below.
    );

  return (
    <section aria-label="Sample apps" className={cx("min-w-0", className)}>
      <h2 className="text-lg">Or try a sample app</h2>
      <p className="mt-1 max-w-[60ch] text-sm text-ink-2">
        Small apps that come with Proofcell and have security flaws planted on purpose, so there is something to find. They only ever
        run inside the sandbox.
      </p>
      <div className="mt-2 flex flex-wrap gap-2">
        {samples.map((sample) => (
          <button key={sample.path} type="button" className="btn" disabled={importProject.isPending} onClick={() => open(sample)}>
            <PackageIcon aria-hidden />
            Import the {words(sample.stack).name} sample
          </button>
        ))}
      </div>
      {importProject.isPending && (
        <p role="status" className="mt-2 text-sm text-ink-3">
          Copying and analyzing...
        </p>
      )}
      {importProject.isError && <ErrorNote error={importProject.error} className="mt-2" />}
    </section>
  );
}

const STEPS: [string, string][] = [
  ["Import a project", "Copies the folder and lists its endpoints. A few seconds."],
  ["Scan the source", "Reads the code for dangerous patterns without running it. About 10 seconds."],
  ["Test one endpoint", `Runs the app in a Docker sandbox and sends it hostile requests. ${FIRST_RUN_TIME}`],
];

export function Steps({ className }: { className?: string }) {
  return (
    <section aria-label="Steps to a first result" className={cx("min-w-0", className)}>
      <h2 className="text-lg">What happens</h2>
      <ol className="mt-2 divide-y divide-line border-y border-line">
        {STEPS.map(([title, text], i) => (
          <li key={title} className="flex gap-3 py-2">
            <span aria-hidden className="font-mono text-sm text-ink-3">
              {i + 1}
            </span>
            <span className="min-w-0">
              <span className="block font-semibold">{title}</span>
              <span className="block max-w-[60ch] text-sm text-ink-3">{text}</span>
            </span>
          </li>
        ))}
      </ol>
    </section>
  );
}

/**
 * On a project without a finding or a run: the two ways to a first result. It does not say that nothing
 * was checked: the server keeps no record of a scan that found nothing.
 */
export function FirstResult({ projectId }: { projectId: string }) {
  const runs = useQuery(sessionsQuery()).data;
  const findings = useQuery(findingsQuery({ project: projectId })).data;
  if (!runs || !findings || findings.length || runs.some((s) => s.project_id === projectId)) return null;
  return (
    <section aria-label="First result" className="border-b border-line bg-surface px-4 py-2 text-sm">
      <p className="font-semibold">No endpoint has been tested yet</p>
      <p className="max-w-[80ch] text-ink-2">
        <Link to="/projects/$projectId" params={{ projectId }} search={{ tab: "scan" }} className="link link-target">
          Scan the source
        </Link>{" "}
        to read the code without running it. About 10 seconds. Or select an endpoint below and start a test. {FIRST_RUN_TIME}
      </p>
    </section>
  );
}
