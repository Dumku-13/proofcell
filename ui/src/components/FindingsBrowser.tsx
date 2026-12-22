/** Findings on the left, the chosen one on the right. On a phone, one at a time. */
import { ArrowLeftIcon } from "@phosphor-icons/react";
import type { KeyboardEvent } from "react";
import type { Finding } from "../api/types";
import { bySeverity } from "../lib/severity";
import { FindingDetail } from "./FindingDetail";
import { cx, SeverityTag, Prose } from "./ui";

export function FindingsBrowser({
  findings,
  selected,
  onSelect,
  context,
}: {
  findings: Finding[];
  selected: string | undefined;
  onSelect: (id: string | undefined) => void;
  /** Extra line per row, such as the project name. */
  context?: (finding: Finding) => string | undefined;
}) {
  const sorted = [...findings].sort(bySeverity);
  const chosen = sorted.find((f) => f.id === selected);
  const current = chosen ?? sorted[0];

  const move = (event: KeyboardEvent<HTMLUListElement>) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const rows = [...event.currentTarget.querySelectorAll<HTMLButtonElement>("button")];
    const at = rows.indexOf(document.activeElement as HTMLButtonElement);
    const next = rows[at + (event.key === "ArrowDown" ? 1 : -1)];
    if (!next) return;
    event.preventDefault();
    next.focus();
    next.click();
  };

  return (
    <div className="grid items-start gap-3 lg:grid-cols-[minmax(17rem,22rem)_minmax(0,1fr)]">
      <ul
        onKeyDown={move}
        aria-label="Findings"
        className={cx("panel divide-y divide-line overflow-y-auto lg:sticky lg:top-14 lg:max-h-[calc(100dvh-4.5rem)]", chosen && "hidden lg:block")}
      >
        {sorted.map((finding) => (
          <li key={finding.id}>
            <button
              type="button"
              aria-current={finding.id === current?.id ? "true" : undefined}
              onClick={() => onSelect(finding.id)}
              className={cx(
                "block w-full cursor-pointer border-l-2 border-transparent px-3 py-2 text-left hover:bg-raised focus-visible:-outline-offset-2",
                finding.id === current?.id && "lg:border-ink lg:bg-raised",
              )}
            >
              <span className="flex items-center justify-between gap-2">
                <SeverityTag severity={finding.severity} className="text-xs" />
                <span className="text-xs text-ink-3">{finding.source === "static" ? "in source" : "by request"}</span>
              </span>
              <span className="block text-sm font-medium [overflow-wrap:anywhere]"><Prose text={finding.title} /></span>
              <span className="block truncate font-mono text-xs text-ink-3">
                {finding.endpoint_id ?? (finding.file ? `${finding.file}:${finding.line ?? 1}` : finding.rule_id)}
              </span>
              {context?.(finding) && <span className="block truncate text-xs text-ink-3">{context(finding)}</span>}
            </button>
          </li>
        ))}
      </ul>
      {current && (
        <div className={cx("panel p-3 sm:p-4", !chosen && "hidden lg:block")}>
          <button type="button" className="btn mb-3 lg:hidden" onClick={() => onSelect(undefined)}>
            <ArrowLeftIcon aria-hidden />
            All findings
          </button>
          <FindingDetail key={current.id} finding={current} />
        </div>
      )}
    </div>
  );
}
