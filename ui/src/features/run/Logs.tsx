import { useVirtualizer } from "@tanstack/react-virtual";
import { useState } from "react";
import { Panel, TabPanel, Tabs } from "../../components/ui";
import { formatTime } from "../../lib/format";
import { reveal, stripAnsi } from "../../lib/text";
import { useFollowTail } from "../../lib/useFollowTail";
import { LOG_STREAMS, type LiveState, type LogStream } from "../../live/reducer";

const NAMES: Record<LogStream, string> = { build: "Build", app: "Application", system: "Proofcell" };

export function Logs({ logs, dropped }: { logs: LiveState["logs"]; dropped: LiveState["logsDropped"] }) {
  const [picked, setPicked] = useState<LogStream | null>(null);
  // Until the reader chooses, show the stream where things are happening.
  const stream = picked ?? (logs.app.length ? "app" : logs.build.length ? "build" : "system");
  return (
    <Panel title="Logs">
      <Tabs<LogStream>
        id="logs"
        label="Log source"
        active={stream}
        onChange={setPicked}
        tabs={LOG_STREAMS.map((id) => ({ id, label: NAMES[id], count: logs[id].length }))}
      />
      <TabPanel id="logs" tab={stream}>
        <LogLines key={stream} lines={logs[stream]} dropped={dropped[stream]} />
      </TabPanel>
    </Panel>
  );
}

function LogLines({ lines, dropped }: { lines: LiveState["logs"]["app"]; dropped: number }) {
  const { ref, onScroll } = useFollowTail(lines.length + dropped);
  const virtual = useVirtualizer({ count: lines.length, getScrollElement: () => ref.current, estimateSize: () => 20, overscan: 20 });
  return (
    <div ref={ref} onScroll={onScroll} tabIndex={0} role="log" aria-live="off" aria-label="Log lines" className="h-56 overflow-auto bg-bg py-1 font-mono text-xs focus-visible:-outline-offset-2">
      {dropped > 0 && <p className="px-3 text-ink-3">{dropped.toLocaleString("en-US")} earlier lines are not kept here.</p>}
      {!lines.length && <p className="px-3 py-2 font-sans text-sm text-ink-3">Nothing logged.</p>}
      <div style={{ height: virtual.getTotalSize(), position: "relative" }}>
        {virtual.getVirtualItems().map((item) => {
          const line = lines[item.index];
          if (!line) return null;
          return (
            <div
              key={line.seq}
              className="flex w-max min-w-full gap-3 whitespace-pre px-3 leading-5"
              style={{ position: "absolute", top: 0, left: 0, height: 20, transform: `translateY(${item.start}px)` }}
            >
              <span className="text-ink-3">{formatTime(line.ts)}</span>
              <span>{reveal(stripAnsi(line.line))}</span>
            </div>
          );
        })}
      </div>
    </div>
  );
}
