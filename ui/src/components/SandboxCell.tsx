/**
 * The sandbox drawn as what it is: a sealed cell. The wall is the point, so the
 * frame says what cannot get through it.
 */
import { LockIcon, LockOpenIcon } from "@phosphor-icons/react";
import type { SandboxInfo, SandboxMetrics } from "../api/types";
import { formatBytes, plural } from "../lib/format";
import { cx, Prose } from "./ui";
import { splitStandIns } from "../lib/verdict";

const STATE: Record<SandboxInfo["state"], string> = {
  building: "Building",
  starting: "Starting",
  ready: "Sealed and running",
  destroyed: "Destroyed. Containers and network removed.",
  failed: "Failed to start",
};

/** What can be said about the sandbox now. "Destroyed" only where removing it is known to have worked. */
function stateText(sandbox: SandboxInfo, over: boolean, left: boolean): string {
  if (left) return "Not removed. Its containers or network may still exist.";
  if (over && sandbox.state !== "destroyed" && sandbox.state !== "failed") return "Not known whether it was removed.";
  return STATE[sandbox.state];
}

export function SandboxCell({
  sandbox,
  metrics,
  over,
  left,
}: {
  sandbox: SandboxInfo | null;
  metrics?: SandboxMetrics[];
  /** The run has ended. */
  over: boolean;
  /** Removing it failed. */
  left: boolean;
}) {
  if (!sandbox) {
    return (
      <section aria-label="Sandbox" className="m-3 rounded-md border-2 border-dashed border-line p-3 text-sm text-ink-3">
        {left ? "It could not be removed, and may still exist." : over ? "No sandbox was reported for this run." : "No sandbox yet."}
      </section>
    );
  }
  const live = sandbox.state === "ready" && !over;
  const current = live ? metrics?.[metrics.length - 1] : undefined;
  // Isolation and limits are read back from Docker once the containers exist.
  // Until then they are unknown, and saying anything about them would be a guess.
  const measured = sandbox.memory_limit_bytes > 0;

  return (
    <section
      aria-label="Sandbox"
      className={cx(
        "m-3 min-w-0 rounded-md border-2 p-1",
        sandbox.internet_access || left ? "border-danger" : live ? "border-ink-2" : "border-dashed border-edge",
      )}
    >
      <div className="rounded-sm border border-line bg-surface">
        <div className="border-b border-line px-2.5 py-1.5">
          <h2 className="text-base">Sandbox</h2>
          <p className={cx("text-sm", left || sandbox.state === "failed" ? "font-semibold text-danger" : live ? "text-running" : "text-ink-3")}>
            {stateText(sandbox, over, left)}
          </p>
        </div>
        {!measured && (
          <p className="border-b border-line px-2.5 py-1.5 text-sm text-ink-3">
            {sandbox.state === "destroyed" || sandbox.state === "failed"
              ? "It was removed before its isolation and limits could be read."
              : "Isolation and limits are checked once the containers exist."}
          </p>
        )}
        <p
          hidden={!measured}
          className={cx(
            "flex items-center gap-2 border-b border-line px-2.5 py-1.5 text-sm font-medium",
            !measured && "hidden",
            sandbox.internet_access && "bg-danger/15 text-danger",
          )}
        >
          {sandbox.internet_access ? (
            <>
              <LockOpenIcon aria-hidden className="size-4" /> Internet is reachable. Stop this run.
            </>
          ) : (
            <>
              <LockIcon aria-hidden className="size-4" /> No route to the internet or your network
            </>
          )}
        </p>

        {current && (
          <div className="grid grid-cols-3 gap-px border-b border-line bg-line">
            <Meter label="CPU" value={`${current.cpu_percent.toFixed(0)}%`} series={metrics?.map((m) => m.cpu_percent)} max={sandbox.cpu_limit * 100} />
            <Meter
              label="Memory"
              value={formatBytes(current.memory_bytes)}
              series={metrics?.map((m) => m.memory_bytes)}
              max={sandbox.memory_limit_bytes}
            />
            <Meter label="Processes" value={String(current.pids)} series={metrics?.map((m) => m.pids)} max={sandbox.pids_limit} />
          </div>
        )}

        <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-0.5 px-2.5 py-2 text-xs">
          {measured && (
            <>
              <Fact name="Limits" value={`${sandbox.cpu_limit} CPU, ${formatBytes(sandbox.memory_limit_bytes)}, ${sandbox.pids_limit} processes`} />
              <Fact name="User" value={sandbox.user} />
              <Fact name="Root filesystem" value={sandbox.read_only_root ? "read only" : "writable"} />
            </>
          )}
          <Fact
            name="Source"
            value={`${plural(sandbox.files_included, "file")} copied, ${sandbox.files_excluded} left out`}
          />
          {sandbox.stubbed.length > 0 && <Fact name="Stubbed routers" value={sandbox.stubbed.join(", ")} mono />}
          {sandbox.image && <Fact name="Image" value={sandbox.image} mono />}
          {sandbox.network && <Fact name="Network" value={sandbox.network} mono />}
        </dl>
        <StandIns mocked={sandbox.mocked} />
        {sandbox.containers.length > 0 && (
          <ul className="divide-y divide-line border-t border-line">
            {sandbox.containers.map((c) => (
              <li key={c.name} className="flex justify-between gap-2 px-2.5 py-1 text-xs">
                <span className="font-medium">{c.role}</span>
                <span className="min-w-0 truncate font-mono text-ink-3" title={`${c.name}, ${c.image}`}>
                  {c.name}
                </span>
              </li>
            ))}
          </ul>
        )}
      </div>
    </section>
  );
}

/** What runs in place of the original: a result that relied on it says less. */
export function StandIns({ mocked }: { mocked: string[] | undefined }) {
  const { parts, values } = splitStandIns(mocked);
  return (
    <>
      <Mocked title={`${plural(parts.length, "stand-in")}, not the originals`} label="Stand-ins" entries={parts} />
      <Mocked title="Environment values made up for the sandbox" label="Made-up values" entries={values} />
    </>
  );
}

function Mocked({ title, label, entries }: { title: string; label: string; entries: string[] }) {
  if (!entries.length) return null;
  return (
    <div className="border-t border-line px-2.5 py-1.5 text-xs">
      <h3 className="text-xs text-mocked">{title}</h3>
      <ul aria-label={label} className="mt-0.5 space-y-0.5">
        {entries.map((entry) => (
          <li key={entry} className="text-ink-2 first-letter:uppercase [overflow-wrap:anywhere]">
            <Prose text={entry} />
          </li>
        ))}
      </ul>
    </div>
  );
}

function Fact({ name, value, mono }: { name: string; value: string; mono?: boolean }) {
  return (
    <>
      <dt className="text-ink-3">{name}</dt>
      <dd className={cx("min-w-0 [overflow-wrap:anywhere]", mono && "font-mono")}>{value}</dd>
    </>
  );
}

/** Current value with its recent history, scaled to the sandbox limit. */
function Meter({ label, value, series = [], max }: { label: string; value: string; series: number[] | undefined; max: number }) {
  const peak = Math.max(max, 1);
  const points = series
    .map((v, i) => `${series.length > 1 ? (i / (series.length - 1)) * 100 : 100},${20 - Math.min(v / peak, 1) * 19}`)
    .join(" ");
  return (
    <div className="min-w-0 bg-surface px-2.5 py-1.5">
      <p className="text-xs text-ink-3">{label}</p>
      <p className="truncate text-sm font-semibold tabular-nums">{value}</p>
      <svg viewBox="0 0 100 20" preserveAspectRatio="none" className="h-4 w-full text-running" aria-hidden>
        <polyline points={points} fill="none" stroke="currentColor" strokeWidth="1.5" vectorEffect="non-scaling-stroke" />
      </svg>
    </div>
  );
}
