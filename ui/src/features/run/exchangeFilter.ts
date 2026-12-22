import type { Suite } from "../../api/types";
import type { Exchange } from "../../live/reducer";

export type ExchangeClass = "all" | "2xx" | "4xx" | "5xx" | "none";

export function matchesExchange(exchange: Exchange, suite: Suite | "", kind: ExchangeClass): boolean {
  if (suite && exchange.suite !== suite) return false;
  if (kind === "all") return true;
  if (kind === "none") return !exchange.response;
  return !!exchange.response && `${Math.floor(exchange.response.status / 100)}xx` === kind;
}
