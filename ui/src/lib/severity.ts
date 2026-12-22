import type { Finding, Severity, SeverityCounts } from "../api/types";

/** Most severe first. */
export const SEVERITIES: Severity[] = ["critical", "high", "medium", "low", "info"];

export const SEVERITY_LABEL: Record<Severity, string> = {
  critical: "Critical",
  high: "High",
  medium: "Medium",
  low: "Low",
  info: "Info",
};

export const SEVERITY_TEXT: Record<Severity, string> = {
  critical: "text-critical",
  high: "text-high",
  medium: "text-medium",
  low: "text-low",
  info: "text-info",
};

export const rank = (severity: Severity) => SEVERITIES.indexOf(severity);

export const bySeverity = (a: Finding, b: Finding) =>
  rank(a.severity) - rank(b.severity) || a.title.localeCompare(b.title);

export function countSeverities(findings: Pick<Finding, "severity">[]): SeverityCounts {
  const counts: SeverityCounts = { critical: 0, high: 0, medium: 0, low: 0, info: 0 };
  for (const finding of findings) counts[finding.severity] += 1;
  return counts;
}

export const total = (counts: SeverityCounts) =>
  counts.critical + counts.high + counts.medium + counts.low + counts.info;
