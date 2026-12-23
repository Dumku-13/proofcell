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
  fill,
}: {
  findings: Finding[];
  selected: string | undefined;
  onSelect: (id: string | undefined) => void;
  /** Extra line per row, such as the project name. */
  context?: (finding: Finding) => string | undefined;
  /** Take the height there is and scroll list and detail each on their own. */
  fill?: boolean;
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
    <div
      className={cx(
        "grid lg:grid-cols-[minmax(16rem,21rem)_minmax(0,1fr)]",
        fill ? "lg:h-full lg:min-h-0 lg:grid-rows-[minmax(0,1fr)]" : "items-start",
      )}
    >
      <ul
        onKeyDown={move}
        aria-label="Findings"
        className={cx(
          "dense divide-y divide-line border-line lg:overflow-y-auto lg:border-r",
          fill ? "lg:min-h-0" : "border-b lg:sticky lg:top-0 lg:max-h-[80dvh]",
          chosen && "hidden lg:block",
        )}
      >
        {sorted.map((finding) => (
          <li key={finding.id}>
            <button
              type="button"
              aria-current={finding.id === current?.id ? "true" : undefined}
              onClick={() => onSelect(finding.id)}
              className={cx(
                "block w-full cursor-pointer border-l-2 border-transparent px-4 py-2 text-left hover:bg-raised focus-visible:-outline-offset-2",
                finding.id === current?.id && "lg:border-bone lg:bg-raised",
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
        <div
          {...(fill ? { tabIndex: 0, role: "region", "aria-label": "Selected finding" } : {})}
          className={cx("min-w-0 px-4 py-3 focus-visible:-outline-offset-2", fill && "lg:min-h-0 lg:overflow-y-auto", !chosen && "hidden lg:block")}
        >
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
