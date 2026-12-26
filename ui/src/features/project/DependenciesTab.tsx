/** What the lockfile installs, and what is publicly known about it. */
import { useMutationState, useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowSquareOutIcon, DownloadSimpleIcon } from "@phosphor-icons/react";
import { useMemo, useRef, useState, type KeyboardEvent } from "react";
import { ApiError, enc } from "../../api/client";
import { checkKey, dependenciesQuery, projectQuery, useCheckDependencies } from "../../api/queries";
import type { Advisory, DependencyReport, Stack } from "../../api/types";
import { cx, Dialog, Empty, ErrorNote, Loading, Panel, SeverityTag } from "../../components/ui";
import { advisoryLink, checkState, filterPackages, packageRows, sentCount, type PackageFilter, type PackageRow } from "../../lib/dependencies";
import { formatDateTime, plural } from "../../lib/format";
import { reveal } from "../../lib/text";
import { words } from "../../lib/stack";

export function DependenciesTab({ projectId }: { projectId: string }) {
  const report = useQuery(dependenciesQuery(projectId));
  const stack = useQuery(projectQuery(projectId)).data?.stack;
  if (report.isPending) return <Loading rows={6} label="Reading the lockfile" />;
  if (report.isError) return <ErrorNote error={report.error} onRetry={() => void report.refetch()} />;
  if (report.data.lockfile === null) return <NoLockfile stack={stack} unreadable={report.data.not_checked[0]} />;
  return <Report projectId={projectId} stack={stack} report={report.data} />;
}

/** `unreadable` is a lockfile that is there and gave no list, with the reason. */
function NoLockfile({ stack, unreadable }: { stack: Stack | undefined; unreadable: [string, string] | undefined }) {
  return (
    <div>
      {unreadable ? (
        <Empty title="The lockfile could not be read, so nothing can be checked">
          <span className="font-mono text-xs">{reveal(unreadable[0])}</span>: {reveal(unreadable[1])}. Fix or replace it in your
          project, then use Copy again.
        </Empty>
      ) : (
        <Empty title="No lockfile, so nothing can be checked">
          The installed versions are read from {words(stack).lockfiles}, and this copy has none of them. Add one to your
          project, then use Copy again.
        </Empty>
      )}
    </div>
  );
}

function Report({ projectId, stack, report }: { projectId: string; stack: Stack | undefined; report: DependencyReport }) {
  const rows = useMemo(() => packageRows(report), [report]);
  // A requirements file is one flat list: it does not tell what the project uses itself from what that brings along.
  const flat = report.lockfile === "requirements.txt";
  return (
    <div>
      <Status projectId={projectId} stack={stack} report={report} rows={rows} />
      {report.not_checked.length > 0 && <NotChecked entries={report.not_checked} />}
      {rows.length ? (
        <Packages rows={rows} checked={report.checked_at !== null} flat={flat} noLicense={stack === "fastapi" ? "Not read" : "No license stated"} />
      ) : (
        <Empty title="The lockfile lists no packages" />
      )}
    </div>
  );
}

/** The headline never says "none found" without saying how many were not looked up. */
function headline(report: DependencyReport, rows: PackageRow[]): { text: string; tone: string } {
  // The server's own list, so an entry that matches no row still counts.
  const skipped = report.not_checked.length;
  const looked = sentCount(report);
  if (rows.length && looked === 0) return { text: "None of these packages can be checked", tone: "text-medium" };
  switch (checkState(report)) {
    case "never":
      return { text: "Not checked for known vulnerabilities", tone: "text-ink" };
    case "clean":
      return { text: `No known vulnerabilities in ${plural(rows.length, "package")}`, tone: "text-pass" };
    case "partial":
      return {
        text: `No known vulnerabilities in the ${plural(looked, "package")} checked, ${skipped} not checked`,
        tone: "text-medium",
      };
    default: {
      const affected = rows.filter((r) => r.result === "found").length;
      const count = report.advisories.length;
      return {
        text: `${count} known ${count === 1 ? "vulnerability" : "vulnerabilities"} in ${plural(affected, "package")}${skipped ? `, ${skipped} not checked` : ""}`,
        tone: "text-high",
      };
    }
  }
}

function Status({
  projectId,
  stack,
  report,
  rows,
}: {
  projectId: string;
  stack: Stack | undefined;
  report: DependencyReport;
  rows: PackageRow[];
}) {
  const [asking, setAsking] = useState(false);
  const check = useCheckDependencies(projectId);
  // From the cache, so a check started before a tab change is still shown as running.
  const last = useMutationState({ filters: { mutationKey: checkKey(projectId), exact: true }, select: (m) => m.state }).at(-1);
  const pending = last?.status === "pending";
  const failure = last?.status === "error" ? last.error : null;
  const { text, tone } = headline(report, rows);
  const lockfile = reveal(report.lockfile ?? "");
  const sent = sentCount(report);
  return (
    <>
      <section aria-labelledby="deps-state" className="flex flex-wrap items-center justify-between gap-3 border-b border-line px-4 py-2.5">
        <div role="status" className="min-w-0">
          <h2 id="deps-state" className={cx("text-base", tone)}>
            {pending ? `Looking up ${plural(sent, "package")} at api.osv.dev` : text}
          </h2>
          <p className="text-sm text-ink-3">
            {report.checked_at
              ? `Checked ${formatDateTime(report.checked_at)} against published advisories. ${plural(rows.length, "package")} in ${lockfile}.`
              : `${plural(rows.length, "package")} in ${lockfile}. ${sent ? "Opening this list sends nothing." : "Nothing can be sent to look them up."}`}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {sent > 0 && (
            <button type="button" className="btn btn-primary" disabled={pending} onClick={() => setAsking(true)}>
              {pending ? "Checking..." : "Check for known vulnerabilities"}
            </button>
          )}
          <a className="btn" href={`/api/projects/${enc(projectId)}/sbom`} download>
            <DownloadSimpleIcon aria-hidden />
            Download SBOM (CycloneDX)
          </a>
        </div>
      </section>
      {failure &&
        (failure instanceof ApiError && failure.status === 502 ? (
          <div role="alert" className="mx-4 my-2 rounded-md border border-danger/60 bg-danger/10 px-3 py-2 text-sm">
            <p className="font-medium">The vulnerability service could not be reached. Nothing was checked.</p>
            <p className="break-words text-ink-2">{reveal(failure.message)}</p>
            {report.checked_at && <p className="text-ink-2">The results shown are from the check of {formatDateTime(report.checked_at)}.</p>}
          </div>
        ) : (
          <ErrorNote className="mx-4 my-2" error={failure} />
        ))}
      <Dialog open={asking} onClose={() => setAsking(false)} title="Send the package list to api.osv.dev?">
        <p className="text-ink-2">
          Proofcell will send the names and versions of {plural(sent, "package")} from {lockfile} to api.osv.dev, a public
          vulnerability database. No source code, file paths or settings are sent.
        </p>
        {stack === "fastapi" ? (
          <p className="mt-2 text-ink-2">
            Only packages that come from pypi.org are included. Packages from another index, Git, an address or a folder are
            never sent.
          </p>
        ) : (
          <p className="mt-2 text-ink-2">
            Only packages from registry.npmjs.org, or its other address registry.yarnpkg.com, are included. Where the
            lockfile names no source and the project's .npmrc sets up no other registry, npm's is assumed. Private packages
            hosted there cannot be told apart from public ones, so their names are sent too. Packages from other registries,
            Git and folders are never sent.
          </p>
        )}
        <div className="mt-4 flex justify-end gap-2">
          <button type="button" className="btn" onClick={() => setAsking(false)}>
            Cancel
          </button>
          <button
            type="button"
            className="btn btn-primary"
            onClick={() => {
              setAsking(false);
              check.mutate();
            }}
          >
            Send and check
          </button>
        </div>
      </Dialog>
    </>
  );
}

function NotChecked({ entries }: { entries: [string, string][] }) {
  return (
    <details open={entries.length <= 5} className="border-b border-medium/60 px-4 py-1 text-sm">
      <summary className="cursor-pointer py-1 font-medium text-medium">Why {plural(entries.length, "package")} could not be checked</summary>
      <ul className="max-h-48 overflow-auto pb-1" tabIndex={0} aria-label="Packages not checked">
        {entries.map(([name, reason], i) => (
          <li key={i} className="[overflow-wrap:anywhere]">
            <span className="font-mono text-xs">{reveal(name)}</span> <span className="text-ink-2">{reveal(reason)}</span>
          </li>
        ))}
      </ul>
    </details>
  );
}

const COLUMNS = "lg:grid lg:grid-cols-[minmax(0,2fr)_6rem_6rem_4.5rem_7rem_minmax(0,4fr)] lg:items-start lg:gap-3";
const HEADINGS = ["Package", "Version", "Dependency", "Dev only", "License", "Advisories"];

function Packages({ rows, checked, flat, noLicense }: { rows: PackageRow[]; checked: boolean; flat: boolean; noLicense: string }) {
  const [filter, setFilter] = useState<PackageFilter>({ q: "", use: "all", scope: "all", result: "all" });
  const set = (part: Partial<PackageFilter>) => {
    setFilter((f) => ({ ...f, ...part }));
    scroller.current?.scrollTo({ top: 0 });
  };
  // A result filter means nothing once a new copy has not been checked.
  const shown = useMemo(() => filterPackages(rows, checked ? filter : { ...filter, result: "all" }), [rows, filter, checked]);
  const scroller = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({
    count: shown.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => 40,
    getItemKey: (i) => shown[i]?.key ?? i,
    overscan: 10,
  });
  /** Rows are measured as they appear, so the browser's own End would stop short. */
  const jump = (event: KeyboardEvent) => {
    if (event.key !== "Home" && event.key !== "End") return;
    event.preventDefault();
    virtual.scrollToIndex(event.key === "Home" ? 0 : shown.length - 1, { align: event.key === "Home" ? "start" : "end" });
  };
  return (
    <>
      <div className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-2">
        <input
          type="search"
          className="input w-full sm:w-auto sm:max-w-sm sm:flex-1"
          aria-label="Filter packages"
          placeholder="Name, version, license or advisory id"
          value={filter.q}
          onChange={(e) => set({ q: e.target.value })}
        />
        {!flat && (
          <select className="input w-auto" aria-label="Dependency" value={filter.use} onChange={(e) => set({ use: e.target.value as PackageFilter["use"] })}>
            <option value="all">Direct and transitive</option>
            <option value="direct">Direct only</option>
            <option value="transitive">Transitive only</option>
          </select>
        )}
        <select className="input w-auto" aria-label="Scope" value={filter.scope} onChange={(e) => set({ scope: e.target.value as PackageFilter["scope"] })}>
          <option value="all">Runtime and development</option>
          <option value="runtime">Runtime only</option>
          <option value="dev">Development only</option>
        </select>
        {checked && (
          <select className="input w-auto" aria-label="Result" value={filter.result} onChange={(e) => set({ result: e.target.value as PackageFilter["result"] })}>
            <option value="all">Any result</option>
            <option value="found">With advisories</option>
            <option value="unchecked">Not checked</option>
          </select>
        )}
        <p role="status" className="text-sm text-ink-3">
          {shown.length === rows.length ? plural(rows.length, "package") : `${shown.length} of ${plural(rows.length, "package")}`}
        </p>
      </div>
      <Panel>
        <div role="table" aria-label="Dependencies" aria-rowcount={shown.length + 1}>
          <div role="rowgroup" className="max-lg:sr-only">
            <div role="row" aria-rowindex={1} className={cx(COLUMNS, "overflow-hidden border-b border-line px-4 py-1.5 text-sm text-ink-3 [scrollbar-gutter:stable]")}>
              {HEADINGS.map((heading) => (
                <span key={heading} role="columnheader">
                  {heading}
                </span>
              ))}
            </div>
          </div>
          <div
            ref={scroller}
            role="rowgroup"
            tabIndex={0}
            onKeyDown={jump}
            className="max-h-[min(36rem,70vh)] overflow-auto [scrollbar-gutter:stable] focus-visible:-outline-offset-2"
          >
            <div role="presentation" style={{ height: virtual.getTotalSize(), position: "relative" }}>
              {virtual.getVirtualItems().map((item) => {
                const row = shown[item.index];
                if (!row) return null;
                return (
                  <div
                    key={row.key}
                    ref={virtual.measureElement}
                    data-index={item.index}
                    role="row"
                    aria-rowindex={item.index + 2}
                    style={{ position: "absolute", top: 0, left: 0, right: 0, transform: `translateY(${item.start}px)` }}
                    className={cx(COLUMNS, "flex flex-wrap items-baseline gap-x-3 gap-y-0.5 border-b border-line px-4 py-1.5 text-sm")}
                  >
                    <Cells row={row} flat={flat} noLicense={noLicense} />
                  </div>
                );
              })}
            </div>
          </div>
        </div>
        {!shown.length && <Empty title="No package matches the filters" />}
      </Panel>
    </>
  );
}

/** `flat`: the list does not say which packages are direct. `noLicense`: a requirements file carries no licences, so their absence says nothing about the package. */
function Cells({ row, flat, noLicense }: { row: PackageRow; flat: boolean; noLicense: string }) {
  return (
    <>
      <span role="cell" className="min-w-0 font-mono font-medium [overflow-wrap:anywhere]">
        {reveal(row.name)}
      </span>
      <span role="cell" className="min-w-0 font-mono text-xs [overflow-wrap:anywhere]">
        {reveal(row.version)}
      </span>
      <span role="cell" className={row.direct && !flat ? "text-ink" : "text-ink-3"}>
        {flat ? "Listed" : row.direct ? "Direct" : "Transitive"}
      </span>
      <span role="cell">
        <span className={cx("max-lg:hidden", row.dev ? "text-ink" : "text-ink-3")}>{row.dev ? "Yes" : "No"}</span>
        {row.dev && <span className="text-ink-2 lg:hidden">development only</span>}
      </span>
      <span role="cell" className="min-w-0 text-ink-2 [overflow-wrap:anywhere]">
        {row.license === null ? <span className="text-ink-3">{noLicense}</span> : reveal(row.license)}
      </span>
      <div role="cell" className="min-w-0 basis-full">
        {row.advisories.length > 0 ? (
          <ul className="space-y-2">
            {row.advisories.map((advisory) => (
              <Entry key={advisory.id} advisory={advisory} />
            ))}
          </ul>
        ) : row.skipped !== null ? (
          <span className="text-medium">Not checked: {reveal(row.skipped)}</span>
        ) : (
          <span className="text-ink-3">{row.result === "none" ? "None found" : "Not checked"}</span>
        )}
      </div>
    </>
  );
}

function Entry({ advisory }: { advisory: Advisory }) {
  const link = advisoryLink(advisory.url);
  return (
    <li className="min-w-0 [overflow-wrap:anywhere]">
      <span className="flex flex-wrap items-center gap-x-2.5">
        {advisory.severity ? (
          <SeverityTag severity={advisory.severity} />
        ) : (
          <span className="rounded-sm border border-dashed border-edge px-1.5 text-xs font-semibold text-ink-2">Not rated</span>
        )}
        {link ? (
          <a href={link} target="_blank" rel="noopener noreferrer" className="link link-target font-mono text-xs">
            {reveal(advisory.id)}
            <ArrowSquareOutIcon aria-hidden className="ml-1 inline size-3 align-[-1px]" />
            <span className="sr-only"> (opens in a new tab)</span>
          </a>
        ) : (
          <span className="font-mono text-xs">{reveal(advisory.id)}</span>
        )}
        {advisory.aliases.length > 0 && <span className="font-mono text-xs text-ink-3">{reveal(advisory.aliases.join(", "))}</span>}
      </span>
      <span className="block">{reveal(advisory.summary)}</span>
      <span className="block text-xs text-ink-3">
        {advisory.fixed_in.length ? `Fixed in ${reveal(advisory.fixed_in.join(", "))}` : "No fixed version listed"}
      </span>
    </li>
  );
}
