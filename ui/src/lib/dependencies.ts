/** What a dependency report does and does not say. "No advisory" is only "fine" for a package that was looked up. */
import type { Advisory, Dependency, DependencyReport, Severity } from "../api/types";

export type PackageRow = Dependency & {
  key: string;
  /** Worst first. */
  advisories: Advisory[];
  /** Why this package was not looked up. */
  skipped: string | null;
  result: "found" | "none" | "unchecked";
};

export type CheckState = "no-lockfile" | "never" | "clean" | "partial" | "found";

/** No rating is unknown, not harmless: it sorts above medium. */
const RANK: Record<Severity | "unrated", number> = { critical: 0, high: 1, unrated: 2, medium: 3, low: 4, info: 5 };
const rank = (a: Advisory) => RANK[a.severity ?? "unrated"];

/** How the server names a package: without the "@" when the lockfile gives no version. */
const id = (name: string, version: string) => (version ? `${name}@${version}` : name);

/**
 * How many name and version pairs a check sends. One installed twice, once from the registry
 * and once from elsewhere, has one entry in `not_checked` and is still sent.
 */
export function sentCount(report: DependencyReport): number {
  const copies = new Map<string, number>();
  for (const p of report.packages) copies.set(id(p.name, p.version), (copies.get(id(p.name, p.version)) ?? 0) + 1);
  for (const [name] of report.not_checked) if (copies.has(name)) copies.set(name, (copies.get(name) ?? 0) - 1);
  return [...copies.values()].filter((left) => left > 0).length;
}

export function packageRows(report: DependencyReport): PackageRow[] {
  const found = new Map<string, Advisory[]>();
  for (const advisory of report.advisories) {
    const at = id(advisory.package, advisory.version);
    found.set(at, [...(found.get(at) ?? []), advisory]);
  }
  const skipped = new Map(report.not_checked);
  const seen = new Map<string, number>();
  const rows = report.packages.map((p): PackageRow => {
    const at = id(p.name, p.version);
    const copy = seen.get(at) ?? 0;
    seen.set(at, copy + 1);
    const advisories = [...(found.get(at) ?? [])].sort((a, b) => rank(a) - rank(b));
    const reason = skipped.get(at) ?? null;
    return {
      ...p,
      key: `${at}#${copy}`,
      advisories,
      skipped: reason,
      result: advisories.length ? "found" : report.checked_at && reason === null ? "none" : "unchecked",
    };
  });
  const worst = (row: PackageRow) => (row.advisories[0] ? rank(row.advisories[0]) : 9);
  return rows.sort((a, b) => worst(a) - worst(b) || Number(b.direct) - Number(a.direct) || a.name.localeCompare(b.name));
}

export function checkState(report: DependencyReport): CheckState {
  if (report.lockfile === null) return "no-lockfile";
  if (report.checked_at === null) return "never";
  if (report.advisories.length) return "found";
  return report.not_checked.length ? "partial" : "clean";
}

export type PackageFilter = { q: string; use: "all" | "direct" | "transitive"; scope: "all" | "runtime" | "dev"; result: "all" | "found" | "unchecked" };

export function filterPackages(rows: PackageRow[], { q, use, scope, result }: PackageFilter): PackageRow[] {
  const needle = q.trim().toLowerCase();
  return rows.filter(
    (row) =>
      (use === "all" || row.direct === (use === "direct")) &&
      (scope === "all" || row.dev === (scope === "dev")) &&
      (result === "all" || row.result === result) &&
      (!needle ||
        [row.name, row.version, row.license ?? "", ...row.advisories.flatMap((a) => [a.id, ...a.aliases])].some((text) =>
          text.toLowerCase().includes(needle),
        )),
  );
}

/** Only an https address becomes a link; anything else is shown as text. */
export function advisoryLink(url: string): string | null {
  try {
    return new URL(url).protocol === "https:" ? url : null;
  } catch {
    return null;
  }
}
