/** Every request as it happens. Virtualized, so thousands stay smooth. */
import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowDownIcon } from "@phosphor-icons/react";
import { useMemo, useState, type KeyboardEvent } from "react";
import type { Suite } from "../../api/types";
import { HttpMessage } from "../../components/HttpMessage";
import { cx, Empty, Panel } from "../../components/ui";
import { formatTime, suiteLabel, SUITES } from "../../lib/format";
import { proofNeedles } from "../../lib/proof";
import { reveal } from "../../lib/text";
import { useFollowTail } from "../../lib/useFollowTail";
import { requestMessage, responseMessage } from "../../lib/wire";
import type { Exchange } from "../../live/reducer";
import { matchesExchange, type ExchangeClass } from "./exchangeFilter";

const ROW = 26;
const COLUMNS = "grid grid-cols-[3.25rem_minmax(0,1fr)_2.75rem_3.5rem] sm:grid-cols-[3.25rem_5.5rem_minmax(0,1fr)_2.75rem_3.5rem] items-center gap-2 px-4";

export function RequestStream({
  exchanges,
  running,
  rule,
  onClearRule,
}: {
  exchanges: Exchange[];
  running: boolean;
  /** Only this check's requests, chosen from its lane. */
  rule?: string | undefined;
  onClearRule?: () => void;
}) {
  const [suite, setSuite] = useState<Suite | "">("");
  const [kind, setKind] = useState<ExchangeClass>("all");
  const [selected, setSelected] = useState<number | null>(null);
  const shown = useMemo(
    () => exchanges.filter((e) => matchesExchange(e, suite, kind) && (!rule || e.rule_id === rule)),
    [exchanges, suite, kind, rule],
  );
  const { ref, follow, setFollow, onScroll } = useFollowTail(shown.length);
  const virtual = useVirtualizer({ count: shown.length, getScrollElement: () => ref.current, estimateSize: () => ROW, overscan: 12 });
  const chosenAt = selected === null ? -1 : shown.findIndex((e) => e.n === selected);
  const chosen = selected === null ? undefined : exchanges.find((e) => e.n === selected);

  const pick = (at: number) => {
    const next = shown[Math.max(0, Math.min(at, shown.length - 1))];
    if (!next) return;
    setSelected(next.n);
    setFollow(false);
    virtual.scrollToIndex(Math.max(0, Math.min(at, shown.length - 1)));
  };

  const onKeyDown = (event: KeyboardEvent) => {
    const from = chosenAt === -1 ? shown.length : chosenAt;
    const to =
      event.key === "ArrowDown"
        ? from + 1
        : event.key === "ArrowUp"
          ? from - 1
          : event.key === "Home"
            ? 0
            : event.key === "End"
              ? shown.length - 1
              : event.key === "PageDown"
                ? from + 12
                : event.key === "PageUp"
                  ? from - 12
                  : null;
    if (to === null) return;
    event.preventDefault();
    pick(to);
  };

  return (
    <>
      <Panel
        title={
          <>
            Requests <span className="font-normal tabular-nums text-ink-3">{exchanges.length.toLocaleString("en-US")}</span>
          </>
        }
        actions={
          <>
            <select className="input w-auto" aria-label="Suite" value={suite} onChange={(e) => setSuite(e.target.value as Suite | "")}>
              <option value="">All suites</option>
              {SUITES.filter((s) => s.id !== "static").map((s) => (
                <option key={s.id} value={s.id}>
                  {s.label}
                </option>
              ))}
            </select>
            <select className="input w-auto" aria-label="Response" value={kind} onChange={(e) => setKind(e.target.value as ExchangeClass)}>
              <option value="all">Any response</option>
              <option value="2xx">2xx</option>
              <option value="4xx">4xx</option>
              <option value="5xx">5xx</option>
              <option value="none">No response</option>
            </select>
            <button type="button" className="btn" aria-pressed={follow} onClick={() => setFollow(!follow)}>
              <ArrowDownIcon aria-hidden />
              {follow ? "Following" : "Follow"}
            </button>
          </>
        }
      >
        {rule && (
          <p className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-1 text-sm">
            Showing the requests of <span className="font-mono">{rule}</span> only.
            <button type="button" className="btn min-h-6" onClick={onClearRule}>
              Show all requests
            </button>
          </p>
        )}
        <div aria-hidden className={cx(COLUMNS, "overflow-hidden border-b border-line py-1 text-xs text-ink-3 [scrollbar-gutter:stable]")}>
          <span>#</span>
          <span className="hidden sm:block">As</span>
          <span>Request</span>
          <span>Status</span>
          <span className="text-right">Time</span>
        </div>
        <div
          ref={ref}
          onScroll={onScroll}
          onKeyDown={onKeyDown}
          tabIndex={0}
          // A list with nothing in it has no options to be a listbox of.
          role={shown.length ? "listbox" : "group"}
          aria-label="Requests sent. Use the arrow keys to inspect one."
          aria-activedescendant={chosenAt >= 0 ? `request-${selected}` : undefined}
          className="h-[22rem] overflow-auto [scrollbar-gutter:stable] focus-visible:-outline-offset-2"
        >
          {!shown.length ? (
            <Empty title={exchanges.length ? "No request matches the filter" : running ? "No requests yet" : "No requests were sent"}>
              {!exchanges.length && running ? "They appear here once the app answers inside the sandbox." : null}
            </Empty>
          ) : (
            <div style={{ height: virtual.getTotalSize(), position: "relative" }}>
              {virtual.getVirtualItems().map((item) => {
                const e = shown[item.index];
                if (!e) return null;
                return (
                  <div
                    key={e.n}
                    id={`request-${e.n}`}
                    role="option"
                    aria-selected={e.n === selected}
                    aria-posinset={item.index + 1}
                    aria-setsize={shown.length}
                    onClick={() => pick(item.index)}
                    style={{ position: "absolute", top: 0, left: 0, right: 0, height: ROW, transform: `translateY(${item.start}px)` }}
                    className={cx(COLUMNS, "cursor-pointer font-mono text-xs hover:bg-raised", e.n === selected && "bg-raised outline outline-1 -outline-offset-1 outline-focus")}
                  >
                    <span className="tabular-nums text-ink-3">{e.n}</span>
                    <span className="hidden truncate font-sans text-ink-3 sm:block">{e.identity ?? "anonymous"}</span>
                    <span className="truncate">
                      <span className="font-semibold">{e.request.method}</span> <Path path={reveal(e.request.path)} />
                    </span>
                    <Status exchange={e} />
                    <span className="text-right tabular-nums text-ink-3">{e.response ? `${e.response.duration_ms} ms` : ""}</span>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </Panel>
      {chosen ? (
        <Inspector exchange={chosen} onClose={() => setSelected(null)} />
      ) : (
        exchanges.length > 0 && <p className="border-b border-line px-4 py-2 text-sm text-ink-3">Select a request to read it and its response.</p>
      )}
    </>
  );
}

/** On a phone the route is the same on every row and the payload is what differs. */
function Path({ path }: { path: string }) {
  const at = path.indexOf("?");
  if (at < 0) return path;
  return (
    <>
      <span className="max-sm:hidden">{path.slice(0, at)}</span>
      {path.slice(at)}
    </>
  );
}

function Status({ exchange }: { exchange: Exchange }) {
  if (exchange.error) return <span className="font-medium text-danger">err</span>;
  if (!exchange.response) return <span className="text-ink-3">...</span>;
  const { status } = exchange.response;
  return <span className={cx("font-medium tabular-nums", status >= 500 ? "text-high" : status >= 400 ? "text-ink-3" : "text-ink")}>{status}</span>;
}

function Inspector({ exchange, onClose }: { exchange: Exchange; onClose: () => void }) {
  const needles = proofNeedles({ request: exchange.request, response: exchange.response, trace: [], highlights: [], note: null });
  return (
    <Panel
      title={`Request ${exchange.n}`}
      actions={
        <button type="button" className="btn" onClick={onClose}>
          Close
        </button>
      }
      className="border-b border-line"
      bodyClass="space-y-2 px-4 py-2.5"
    >
      <p className="text-sm text-ink-3">
        {suiteLabel(exchange.suite)}, check <span className="font-mono">{exchange.rule_id}</span>, as {exchange.identity ?? "anonymous"}, at{" "}
        {formatTime(exchange.ts)}
      </p>
      <div className="grid gap-2 2xl:grid-cols-2">
        <HttpMessage title="Request" message={requestMessage(exchange.request)} maxHeight="20rem" />
        {exchange.response ? (
          <HttpMessage
            title="Response"
            note={`${exchange.response.duration_ms} ms${exchange.response.truncated ? ", cut off at 256 KiB" : ""}`}
            message={responseMessage(exchange.response)}
            needles={needles}
            maxHeight="20rem"
          />
        ) : (
          <p className="rounded-md border border-line p-2.5 text-sm">
            {exchange.error ? reveal(exchange.error) : "Waiting for the response."}
          </p>
        )}
      </div>
      {needles.length > 0 && exchange.response?.body && (
        <p className="text-xs text-ink-3">Marked text is input from this request that came back in the response.</p>
      )}
    </Panel>
  );
}
