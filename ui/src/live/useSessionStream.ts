import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { enc } from "../api/client";
import type { SessionEvent } from "../api/types";
import { applyEvents, emptyState, isDone, parseEvent, type LiveState } from "./reducer";

export type Connection = "connecting" | "live" | "reconnecting" | "ended";

const FLUSH_MS = 100;

/**
 * Follows `/api/sessions/{id}/stream`. A reload replays the whole session, a
 * dropped connection resumes, and the reducer ignores anything already seen.
 * Mount with `key={id}` so each session starts from nothing.
 */
export function useSessionStream(id: string): { state: LiveState; connection: Connection } {
  const [state, setState] = useState(emptyState);
  const [connection, setConnection] = useState<Connection>("connecting");
  const client = useQueryClient();

  useEffect(() => {
    let source: EventSource | null = null;
    let buffer: SessionEvent[] = [];
    let flushTimer: number | undefined;
    let retryTimer: number | undefined;
    let attempts = 0;
    let stopped = false;

    const flush = () => {
      window.clearTimeout(flushTimer);
      flushTimer = undefined;
      if (!buffer.length) return;
      const batch = buffer;
      buffer = [];
      setState((current) => applyEvents(current, batch));
    };

    const open = () => {
      source = new EventSource(`/api/sessions/${enc(id)}/stream`);
      source.onopen = () => {
        attempts = 0;
        setConnection("live");
      };
      source.onmessage = (message: MessageEvent<string>) => {
        const event = parseEvent(message.data);
        if (!event) return;
        buffer.push(event);
        if (event.kind === "status" || event.kind === "finding") {
          void client.invalidateQueries({ queryKey: ["session", id], exact: true });
        }
        if (isDone(event)) {
          stopped = true;
          source?.close();
          flush();
          setConnection("ended");
          void client.invalidateQueries({ queryKey: ["session", id] });
          void client.invalidateQueries({ queryKey: ["sessions"] });
          void client.invalidateQueries({ queryKey: ["stats"] });
          void client.invalidateQueries({ queryKey: ["findings"] });
          return;
        }
        flushTimer ??= window.setTimeout(flush, FLUSH_MS);
      };
      source.onerror = () => {
        if (stopped) return;
        setConnection("reconnecting");
        // An HTTP error closes an EventSource for good; open a new one ourselves.
        if (source?.readyState === EventSource.CLOSED) {
          attempts += 1;
          retryTimer = window.setTimeout(open, Math.min(1000 * 2 ** (attempts - 1), 10_000));
        }
      };
    };

    open();
    return () => {
      stopped = true;
      window.clearTimeout(flushTimer);
      window.clearTimeout(retryTimer);
      source?.close();
    };
  }, [id, client]);

  return { state, connection };
}
