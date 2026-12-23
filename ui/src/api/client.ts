/** One place for HTTP: every POST is JSON, every error is a readable `ApiError`. */

export class ApiError extends Error {
  /** 0 means the server could not be reached at all. */
  readonly status: number;
  constructor(message: string, status: number) {
    super(message);
    this.name = "ApiError";
    this.status = status;
  }
}

export const OFFLINE_MESSAGE = "The Proofcell server is not reachable.";

export async function errorFrom(response: Response): Promise<ApiError> {
  let message: string | null = null;
  try {
    const body: unknown = await response.json();
    if (body && typeof body === "object" && "error" in body && typeof body.error === "string") {
      message = body.error;
    }
  } catch {
    // Not JSON: fall through to the status line.
  }
  // The dev proxy answers 500/502/504 with no body when the server is down.
  if (message === null && [500, 502, 503, 504].includes(response.status)) {
    return new ApiError(OFFLINE_MESSAGE, 0);
  }
  return new ApiError(message ?? `Request failed with status ${response.status}.`, response.status);
}

type Options = { method?: "GET" | "POST" | "PUT" | "DELETE"; body?: unknown; signal?: AbortSignal | undefined };

export async function api<T>(path: string, { method = "GET", body, signal }: Options = {}): Promise<T> {
  const init: RequestInit = { method };
  if (signal) init.signal = signal;
  if (method !== "GET") {
    init.headers = { "content-type": "application/json" };
    init.body = JSON.stringify(body ?? {});
  }
  let response: Response;
  try {
    response = await fetch(path, init);
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError") throw error;
    throw new ApiError(OFFLINE_MESSAGE, 0);
  }
  if (!response.ok) throw await errorFrom(response);
  if (response.status === 204) return undefined as T;
  try {
    return (await response.json()) as T;
  } catch {
    throw new ApiError("The server sent a response that is not JSON.", response.status);
  }
}

export const enc = encodeURIComponent;
