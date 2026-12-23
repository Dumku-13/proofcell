import { CheckIcon, XIcon } from "@phosphor-icons/react";
import { cx } from "../../components/ui";
import { formatDuration, STATUS_LABEL } from "../../lib/format";
import type { Phase } from "../../lib/phases";

export function PhaseTrack({ phases }: { phases: Phase[] }) {
  return (
    <ol aria-label="Run progress" className="grid shrink-0 grid-cols-3 border-b border-line sm:grid-cols-6">
      {phases.map((phase) => (
        <li
          key={phase.id}
          aria-current={phase.state === "active" ? "step" : undefined}
          className={cx(
            "relative min-w-0 px-4 py-1.5",
            phase.state === "active" && "bg-running/10",
            phase.state === "stopped" && "bg-danger/10",
          )}
        >
          <span
            aria-hidden
            className={cx(
              "absolute inset-x-0 top-0 h-0.5",
              phase.state === "done" && "bg-ink-2",
              phase.state === "active" && "running-dot bg-running",
              phase.state === "stopped" && "bg-danger",
              phase.state === "pending" && "bg-line",
            )}
          />
          <span
            className={cx(
              "flex items-center gap-1 text-sm",
              phase.state === "pending" && "text-ink-3",
              phase.state === "active" && "font-semibold text-running",
              phase.state === "stopped" && "font-semibold text-danger",
            )}
          >
            {phase.state === "done" && <CheckIcon aria-hidden weight="bold" className="size-3 shrink-0" />}
            {phase.state === "stopped" && <XIcon aria-hidden weight="bold" className="size-3 shrink-0" />}
            <span className="truncate">{STATUS_LABEL[phase.id]}</span>
          </span>
          <span className="block text-xs tabular-nums text-ink-3">
            {phase.ms !== null ? formatDuration(phase.ms) : "\u00a0"}
            <span className="sr-only">{`, ${phase.state === "stopped" ? "stopped here" : phase.state}`}</span>
          </span>
        </li>
      ))}
    </ol>
  );
}
