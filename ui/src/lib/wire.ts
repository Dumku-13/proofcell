import type { HttpRequest, HttpResponse } from "../api/types";

export type Message = { start: string; headers: [string, string][]; body: string };

export function requestMessage(request: HttpRequest): Message {
  return {
    start: `${request.method} ${request.path} HTTP/1.1`,
    headers: Object.entries(request.headers),
    body: request.body ?? "",
  };
}

export function responseMessage(response: HttpResponse): Message {
  return {
    start: `HTTP/1.1 ${response.status}`,
    headers: Object.entries(response.headers).flatMap(([name, value]) =>
      value.split("\n").map((line): [string, string] => [name, line]),
    ),
    body: response.body,
  };
}

export const messageText = ({ start, headers, body }: Message) =>
  [start, ...headers.map(([k, v]) => `${k}: ${v}`), "", body].join("\n");

/**
 * The body as it is read on screen. The line ends of a multipart body are its frame,
 * not something sent in it, so they are line breaks and not "\r" on every line.
 */
export function shownBody({ headers, body }: Message): string {
  const multipart = headers.some(([name, value]) => name.toLowerCase() === "content-type" && value.startsWith("multipart/"));
  return multipart ? body.replaceAll("\r\n", "\n") : body;
}
