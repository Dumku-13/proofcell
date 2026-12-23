import type { Endpoint } from "../api/types";

/**
 * Where to read the handler. A route is often registered in one file and written
 * in another; `file` and `line` are where it is registered.
 */
export function handlerPlace(endpoint: Endpoint): { file: string; line: number } {
  return endpoint.handler_file
    ? { file: endpoint.handler_file, line: endpoint.handler_line ?? 1 }
    : { file: endpoint.file, line: endpoint.line };
}

/** Whether the handler is written somewhere else than the route is registered. */
export function registeredElsewhere(endpoint: Endpoint): boolean {
  const place = handlerPlace(endpoint);
  return place.file !== endpoint.file || place.line !== endpoint.line;
}

/** The first segment of the path, such as `/users`. Rows of a plate. */
export function segmentOf(path: string): string {
  return `/${path.split("/").filter(Boolean)[0] ?? ""}`;
}
