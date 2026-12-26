import {
  CheckCircleIcon,
  CircleDashedIcon,
  QuestionIcon,
  WarningOctagonIcon,
  XCircleIcon,
  type Icon,
} from "@phosphor-icons/react";
import { Fragment, useEffect, useId, useRef, type KeyboardEvent, type ReactNode, useCallback, useState } from "react";
import { ApiError } from "../api/client";
import type { CheckOutcome, NodeStatus, SessionStatus, Severity, SeverityCounts } from "../api/types";
import { isFinal, STATUS_LABEL } from "../lib/format";
import { describeWarning, startAdvice } from "../lib/failure";
import { errorHeadline, inlineCode, reveal, stripAnsi } from "../lib/text";
import { SEVERITIES, SEVERITY_LABEL, SEVERITY_TEXT, total } from "../lib/severity";
import { toolName } from "../lib/stack";

export const cx = (...parts: (string | false | null | undefined)[]) => parts.filter(Boolean).join(" ");

/** A sentence from the server or a tested app: text nodes only, with `code` spans. */
export function Prose({ text }: { text: string }) {
  return (
    <>
      {inlineCode(reveal(text)).map((span, i) =>
        span.code ? (
          <code key={i} className="rounded-sm bg-raised px-1 font-mono text-[0.92em]">
            {span.text}
          </code>
        ) : (
          span.text
        ),
      )}
    </>
  );
}

/**
 * A screen of the workbench: a title bar and a body. On a desktop the body scrolls
 * on its own, or holds panes that do; on a phone the whole page scrolls.
 */
export function Screen({
  title,
  meta,
  actions,
  back,
  mono,
  children,
  bodyClass = "lg:overflow-auto",
}: {
  title: ReactNode;
  meta?: ReactNode;
  actions?: ReactNode;
  /** A link to where this screen hangs, above the title. */
  back?: ReactNode;
  mono?: boolean;
  children: ReactNode;
  bodyClass?: string;
}) {
  return (
    <div className="flex min-h-full flex-col lg:h-full">
      <header className="flex shrink-0 flex-wrap items-end justify-between gap-x-4 gap-y-2 border-b border-line px-4 py-3">
        <div className="min-w-0">
          {back}
          <h1 className={cx("break-words", mono && "font-mono text-lg [font-stretch:100%]")}>{title}</h1>
          {meta && <div className="mt-0.5 text-sm text-ink-3">{meta}</div>}
        </div>
        {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
      </header>
      <div className={cx("min-w-0 flex-1 lg:min-h-0", bodyClass)}>{children}</div>
    </div>
  );
}

export function Page({ children, wide }: { children: ReactNode; wide?: boolean }) {
  return <div className={cx("mx-auto w-full px-3 py-4 sm:px-5", wide ? "max-w-[1600px]" : "max-w-6xl")}>{children}</div>;
}

/** A screen whose own data did not arrive: it still says which screen that was. */
export function ErrorPage({ title, error, onRetry }: { title: string; error: unknown; onRetry?: () => void }) {
  return (
    <Page>
      <h1 className="mb-3">{title}</h1>
      <ErrorNote error={error} {...(onRetry ? { onRetry } : {})} />
    </Page>
  );
}

export function PageHeader({
  title,
  meta,
  actions,
  mono,
}: {
  title: ReactNode;
  meta?: ReactNode;
  actions?: ReactNode;
  mono?: boolean;
}) {
  return (
    <header className="mb-4 flex flex-wrap items-start justify-between gap-3">
      <div className="min-w-0">
        <h1 className={cx("break-words", mono && "font-mono text-lg font-medium")}>{title}</h1>
        {meta && <div className="mt-1 text-sm text-ink-3">{meta}</div>}
      </div>
      {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
    </header>
  );
}

export function Panel({
  title,
  actions,
  children,
  className,
  bodyClass,
}: {
  title?: ReactNode;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
  bodyClass?: string;
}) {
  const id = useId();
  return (
    <section className={cx("panel flex flex-col", className)} aria-labelledby={title ? id : undefined}>
      {title && (
        <div className="panel-head">
          <h2 id={id} className="text-base">
            {title}
          </h2>
          {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
        </div>
      )}
      <div className={cx("min-h-0 min-w-0", bodyClass)}>{children}</div>
    </section>
  );
}

export function Empty({
  title,
  children,
  action,
  heading: Title = "p",
}: {
  title: string;
  children?: ReactNode;
  action?: ReactNode;
  /** `h1` when this is the whole screen. */
  heading?: "p" | "h1";
}) {
  return (
    <div className="px-4 py-8 text-center">
      <Title className="text-base font-medium">{title}</Title>
      {children && <p className="mx-auto mt-1 max-w-[52ch] text-sm text-ink-3">{children}</p>}
      {action && <div className="mt-3 flex justify-center gap-2">{action}</div>}
    </div>
  );
}

/** Why a run failed. It can carry the tested app's own stack trace: the line that matters, the rest folded. */
export function FailureNote({ message, className }: { message: string; className?: string }) {
  const full = stripAnsi(message).trim();
  const headline = errorHeadline(full, 240);
  const advice = startAdvice(full);
  return (
    <div role="alert" className={cx("rounded-md border border-danger/60 bg-danger/10 px-3 py-2 text-sm", className)}>
      <p className="flex items-start gap-2 [overflow-wrap:anywhere]">
        <WarningOctagonIcon aria-hidden className="mt-0.5 size-4 shrink-0 text-danger" />
        <span className="min-w-0">
          <Prose text={headline} />
        </span>
      </p>
      {advice && (
        <p className="mt-1 pl-6 text-ink-2 [overflow-wrap:anywhere]">
          <Prose text={advice} />
        </p>
      )}
      {headline !== full && (
        <details className="mt-1 pl-6">
          <summary className="min-h-6 w-fit cursor-pointer py-0.5 pr-2 text-ink-2">Details</summary>
          <pre
            tabIndex={0}
            aria-label="Full error"
            className="mt-1 max-h-80 overflow-auto whitespace-pre-wrap font-mono text-xs text-ink-2 [overflow-wrap:anywhere]"
          >
            {reveal(full)}
          </pre>
        </details>
      )}
    </div>
  );
}

/**
 * Everything a run's error says: why it stopped, and, in plain sight, anything
 * that went wrong while closing it.
 */
export function RunError({
  error,
  warnings,
  failed,
  className,
}: {
  error: string | null;
  warnings: string[];
  failed: boolean;
  className?: string;
}) {
  if (!warnings.length && !failed) return null;
  return (
    <div className={cx("space-y-2", className)}>
      {failed && <FailureNote message={error ?? "The run failed."} />}
      {warnings.map(describeWarning).map((warning) => (
        <div key={warning.detail} role="alert" className="rounded-md border-2 border-danger bg-danger/10 px-3 py-2 text-sm">
          <p className="flex items-center gap-2 font-semibold">
            <WarningOctagonIcon aria-hidden weight="fill" className="size-4 shrink-0 text-danger" />
            {warning.title}
          </p>
          <p className="pl-6 text-ink-2">{warning.advice}</p>
          <p className="pl-6 font-mono text-xs text-ink-3 [overflow-wrap:anywhere]">{reveal(warning.detail)}</p>
        </div>
      ))}
    </div>
  );
}

export function ErrorNote({ error, onRetry, className }: { error: unknown; onRetry?: () => void; className?: string }) {
  const message = error instanceof Error ? error.message : "Something went wrong.";
  const offline = error instanceof ApiError && error.status === 0;
  return (
    <div role="alert" className={cx("rounded-md border border-danger/60 bg-danger/10 px-3 py-2 text-sm", className)}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="flex min-w-0 items-start gap-2">
          <WarningOctagonIcon aria-hidden className="mt-0.5 size-4 shrink-0 text-danger" />
          <span className="max-h-48 min-w-0 overflow-auto whitespace-pre-wrap break-words">
            <Prose text={message} />
            {offline && " Start the server, then try again."}
          </span>
        </span>
        {onRetry && (
          <button type="button" className="btn" onClick={onRetry}>
            Try again
          </button>
        )}
      </div>
    </div>
  );
}

export function Loading({ rows = 4, label = "Loading" }: { rows?: number; label?: string }) {
  return (
    <div role="status" className="space-y-2 p-3">
      <span className="sr-only">{label}</span>
      {Array.from({ length: rows }, (_, i) => (
        <div key={i} className="skeleton h-5" style={{ width: `${[92, 74, 85, 66, 90][i % 5] ?? 80}%` }} />
      ))}
    </div>
  );
}

export function SeverityTag({ severity, className }: { severity: Severity; className?: string }) {
  return (
    <span className={cx("inline-flex items-center gap-1.5 text-sm font-semibold", SEVERITY_TEXT[severity], className)}>
      <SeverityMark severity={severity} />
      {SEVERITY_LABEL[severity]}
    </span>
  );
}

/** Four bars, filled by rank, so severity reads without colour. */
export function SeverityMark({ severity }: { severity: Severity }) {
  const filled = 4 - SEVERITIES.indexOf(severity);
  return (
    <span aria-hidden className="inline-flex h-3 items-end gap-px">
      {[1, 2, 3, 4].map((level) => (
        <span
          key={level}
          className={cx("w-[3px] rounded-[1px] bg-current", level > filled && "opacity-20")}
          style={{ height: `${25 * level}%` }}
        />
      ))}
    </span>
  );
}

export function SeveritySummary({
  counts,
  empty = "No findings",
  doubt,
  words,
}: {
  counts: SeverityCounts;
  empty?: string;
  /** Said in place of "no findings", and next to findings: they are not all there is to know. */
  doubt?: "Mostly inconclusive" | "Checks not recorded" | null;
  words?: boolean;
}) {
  if (!total(counts)) return <span className="text-sm text-ink-3">{doubt ?? empty}</span>;
  return (
    <span className="inline-flex flex-wrap items-center gap-x-2.5 gap-y-1 text-sm tabular-nums">
      {SEVERITIES.filter((s) => counts[s] > 0).map((s) => (
        <span key={s} className={cx("inline-flex items-center gap-1 whitespace-nowrap", SEVERITY_TEXT[s])} title={SEVERITY_LABEL[s]}>
          <SeverityMark severity={s} />
          <span className="font-semibold">{counts[s]}</span>
          <span className={words ? "" : "sr-only"}>{SEVERITY_LABEL[s].toLowerCase()}</span>
        </span>
      ))}
      {doubt === "Mostly inconclusive" && <span className="text-ink-3">{doubt}</span>}
    </span>
  );
}

/** A route path, which when it must wrap does so after a slash, not inside a word. */
export function RoutePath({ path }: { path: string }) {
  return path.split(/(?<=\/)/).map((part, i) => (
    <Fragment key={i}>
      {i > 0 && <wbr />}
      {part}
    </Fragment>
  ));
}

export function Method({ method }: { method: string }) {
  return (
    <span className="inline-block w-[3.75rem] shrink-0 font-mono text-xs font-semibold text-ink-2">{method}</span>
  );
}

export function StatusTag({ status }: { status: SessionStatus }) {
  const running = !isFinal(status);
  return (
    <span
      className={cx(
        "inline-flex items-center gap-1.5 whitespace-nowrap text-sm font-medium",
        running && "text-running",
        status === "completed" && "text-ink-2",
        status === "failed" && "text-danger",
        status === "cancelled" && "text-ink-3",
      )}
    >
      {running && <span aria-hidden className="running-dot size-2 rounded-full bg-running" />}
      {STATUS_LABEL[status]}
    </span>
  );
}

export const OUTCOME: Record<CheckOutcome, { label: string; icon: Icon; className: string; means: string }> = {
  failed: {
    label: "Failed",
    icon: XCircleIcon,
    className: "border-high bg-high/15 text-high",
    means: "Produced at least one finding.",
  },
  passed: {
    label: "Passed",
    icon: CheckCircleIcon,
    className: "border-pass/70 text-pass",
    means: "Ran properly and found nothing.",
  },
  inconclusive: {
    label: "Inconclusive",
    icon: QuestionIcon,
    className: "hatch border-medium border-dashed text-medium",
    means: "Ran, but the result proves nothing either way.",
  },
  skipped: {
    label: "Skipped",
    icon: CircleDashedIcon,
    className: "border-edge border-dotted text-ink-3",
    means: "Did not run.",
  },
};

export function OutcomeTag({ outcome }: { outcome: CheckOutcome }) {
  const { label, icon: IconFor, className } = OUTCOME[outcome];
  return (
    <span className={cx("inline-flex items-center gap-1 whitespace-nowrap rounded-sm border px-1.5 text-xs font-semibold", className)}>
      <IconFor aria-hidden weight={outcome === "skipped" ? "regular" : "bold"} className="size-3.5" />
      {label}
    </span>
  );
}

export const NODE_STATUS: Record<NodeStatus, { label: string; border: string; text: string; means: string }> = {
  // No "border-solid" on real: it would win over the dashes of a node that only may be used.
  real: { label: "Real", border: "border-ink-2", text: "text-ink", means: "Runs as it is in your source." },
  mocked: {
    label: "Mocked",
    border: "border-dashed border-mocked hatch",
    text: "text-mocked",
    means: "Replaced by a stand-in or a fake value.",
  },
  missing: {
    label: "Missing",
    border: "border-dotted border-danger",
    text: "text-danger",
    means: "Needed, but could not be provided.",
  },
};

export function NodeStatusTag({ status }: { status: NodeStatus }) {
  const s = NODE_STATUS[status];
  return (
    <span className={cx("inline-block rounded-sm border-2 px-1.5 text-xs font-semibold", s.border, s.text)}>{s.label}</span>
  );
}

export type TabItem<T extends string> = { id: T; label: string; count?: number | undefined };

/** WAI-ARIA tabs: arrows move between them. The panel is `role="tabpanel"`. */
/** Width of the fade in the stylesheet (2.5rem). */
const FADE = 40;

export function Tabs<T extends string>({
  tabs,
  active,
  onChange,
  label,
  id,
}: {
  tabs: TabItem<T>[];
  active: T;
  onChange: (tab: T) => void;
  label: string;
  id: string;
}) {
  const [more, setMore] = useState("");
  const watch = useCallback((strip: HTMLDivElement | null) => {
    if (!strip) return;
    const update = () => {
      const left = strip.scrollLeft > 1;
      const right = strip.scrollLeft + strip.clientWidth < strip.scrollWidth - 1;
      setMore(left && right ? "both" : left ? "left" : right ? "right" : "");
    };
    // The open tab stays clear of the fade, including after a reload on a narrow screen.
    const reveal = () => {
      const tab = strip.querySelector(`#${id}-tab-${active}`);
      if (!tab) return;
      const box = strip.getBoundingClientRect();
      const at = tab.getBoundingClientRect();
      const past = at.right + FADE - box.right;
      const before = box.left + FADE - at.left;
      if (past > 0) strip.scrollLeft += past;
      else if (before > 0) strip.scrollLeft -= before;
    };
    const observer = new ResizeObserver(() => {
      reveal();
      update();
    });
    // The tabs too: their counts arrive after the strip is first drawn.
    observer.observe(strip);
    for (const tab of strip.children) observer.observe(tab);
    strip.addEventListener("scroll", update, { passive: true });
    return () => {
      observer.disconnect();
      strip.removeEventListener("scroll", update);
    };
  }, [id, active]);
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const at = tabs.findIndex((t) => t.id === active);
    const to =
      event.key === "ArrowRight"
        ? (at + 1) % tabs.length
        : event.key === "ArrowLeft"
          ? (at - 1 + tabs.length) % tabs.length
          : event.key === "Home"
            ? 0
            : event.key === "End"
              ? tabs.length - 1
              : null;
    if (to === null) return;
    event.preventDefault();
    const next = tabs[to];
    if (!next) return;
    onChange(next.id);
    event.currentTarget.querySelector<HTMLElement>(`#${id}-tab-${next.id}`)?.focus();
  };
  return (
    <div
      ref={watch}
      data-more={more}
      role="tablist"
      aria-label={label}
      onKeyDown={onKeyDown}
      // On a phone they wrap, so that none is out of sight; wider, one line that scrolls.
      className="tabstrip flex max-w-full gap-1 overflow-x-auto overflow-y-hidden shadow-[inset_0_-1px_0_var(--color-line)] max-sm:flex-wrap"
    >
      {tabs.map((tab) => (
        <button
          key={tab.id}
          type="button"
          role="tab"
          id={`${id}-tab-${tab.id}`}
          aria-controls={`${id}-panel`}
          aria-selected={tab.id === active}
          tabIndex={tab.id === active ? 0 : -1}
          onClick={() => onChange(tab.id)}
          className={cx(
            "flex cursor-pointer items-center gap-1.5 whitespace-nowrap border-b-2 px-3 py-2 text-sm font-medium focus-visible:-outline-offset-2",
            tab.id === active ? "border-ink text-ink" : "border-transparent text-ink-3 hover:text-ink",
          )}
        >
          {tab.label}
          {tab.count !== undefined && <span className="rounded-sm bg-raised px-1 text-xs tabular-nums">{tab.count}</span>}
        </button>
      ))}
    </div>
  );
}

export function TabPanel({ id, tab, children, className }: { id: string; tab: string; children: ReactNode; className?: string }) {
  return (
    <div role="tabpanel" id={`${id}-panel`} aria-labelledby={`${id}-tab-${tab}`} className={className}>
      {children}
    </div>
  );
}

/** A modal built on `<dialog>`: focus is trapped and Escape closes it. */
export function Dialog({
  open,
  onClose,
  title,
  children,
  className,
}: {
  open: boolean;
  onClose: () => void;
  title: string;
  children: ReactNode;
  className?: string;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const id = useId();
  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    if (open && !dialog.open) dialog.showModal();
    if (!open && dialog.open) dialog.close();
  }, [open]);
  return (
    <dialog
      ref={ref}
      aria-labelledby={id}
      onClose={onClose}
      className={cx(
        "m-auto w-[min(32rem,calc(100vw-1.5rem))] rounded-md border border-edge bg-surface p-0 text-ink backdrop:bg-black/70",
        className,
      )}
    >
      {open && (
        <div className="p-4">
          <h2 id={id} className="mb-2">
            {title}
          </h2>
          {children}
        </div>
      )}
    </dialog>
  );
}

export function Field({ label, hint, children }: { label: string; hint?: string; children: (id: string) => ReactNode }) {
  const id = useId();
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <label htmlFor={id} className="text-sm font-medium text-ink-2">
        {label}
      </label>
      {children(id)}
      {hint && <p className="text-xs text-ink-3">{hint}</p>}
    </div>
  );
}

/** How a problem was found. Without it the same title twice reads as a duplicate. */
export function FoundBy({ source, tool }: { source: "dynamic" | "static"; tool?: string | undefined }) {
  return (
    <span className="text-xs text-ink-3">
      {source === "static" ? "in source" : "by request"}
      {tool && `, by ${toolName(tool)}`}
    </span>
  );
}
