import { describe, expect, it } from "vitest";
import type { Endpoint, ParamLocation, Sample, SessionEvent } from "../api/types";
import { formFor, refusedRequest, toSample } from "./sample";

const endpoint = (method: string, path: string, params: [string, ParamLocation, string[]?][]): Endpoint => ({
  id: `${method} ${path}`,
  method,
  path,
  file: "server.js",
  line: 1,
  handler: null,
  handler_file: null,
  handler_line: null,
  middlewares: [],
  params: params.map(([name, location, examples]) => ({ name, location, file: "server.js", line: 2, ...(examples && { examples }) })),
});

const request = (path: string, headers: Record<string, string> = {}, body: string | null = null) => ({ method: "GET", path, headers, body });
const values = (rows: { name: string; value: string }[]) => rows.map((r) => [r.name, r.value]);
const saved = (part: Partial<Sample>): Sample => ({ params: {}, query: {}, headers: {}, body: null, ...part });

describe("the request the form starts from", () => {
  const files = endpoint("GET", "/v2/files/:id", [
    ["id", "path"],
    ["kind", "query", ["txt", "pdf"]],
    ["X-Tenant", "header"],
    ["Authorization", "header"],
    ["X-Api-Key", "header"],
  ]);
  const sent = request("/v2/files/a%20b?kind=1&extra=2", { "x-tenant": "one", authorization: "Bearer real", "x-api-key": "k", cookie: "s=1" });

  it("takes the inputs apart, and leaves every sign-in out", () => {
    const form = formFor(files, null, sent, ["x-api-key"]);
    expect(values(form.params)).toEqual([["id", "a b"]]);
    expect(values(form.query)).toEqual([["kind", "1"]]);
    expect(values(form.headers)).toEqual([["X-Tenant", "one"]]);
    expect(form.query[0]?.examples).toEqual(["txt", "pdf"]);
    expect(form.takesBody).toBe(false);
    expect(JSON.stringify(form)).not.toContain("Bearer");
  });

  it("prefers what is saved, field by field, and shows what else is saved", () => {
    const form = formFor(files, saved({ query: { kind: "pdf", page: "2" }, headers: { accept: "text/plain" } }), sent, []);
    expect(values(form.params)).toEqual([["id", "a b"]]);
    expect(values(form.query)).toEqual([["kind", "pdf"], ["page", "2"]]);
    expect(form.headers.map((r) => r.name)).toContain("accept");
  });

  it("is empty where nothing is known", () => {
    expect(values(formFor(files, null, null, []).params)).toEqual([["id", ""]]);
  });

  it("shows the body of a JSON request, and nothing of one that is not JSON", () => {
    const post = endpoint("POST", "/users", [["name", "body"]]);
    expect(formFor(post, null, request("/users", {}, '{"name":"a"}'), []).body).toBe('{\n  "name": "a"\n}');
    expect(formFor(post, null, request("/users", {}, "--boundary"), []).body).toBe("");
    expect(formFor(post, saved({ body: { name: "b" } }), request("/users", {}, '{"name":"a"}'), []).body).toContain('"b"');
  });

  it("is the first ordinary request of the run, with its answer", () => {
    const event = (seq: number, kind: SessionEvent["kind"], data: unknown): SessionEvent => ({ seq, session_id: "s", ts: "", kind, data });
    const events = [
      event(1, "request", { n: 1, rule_id: "sqli.boolean", request: request("/probe") }),
      event(2, "request", { n: 2, rule_id: "baseline", request: request("/first") }),
      event(3, "request", { n: 3, rule_id: "baseline", request: request("/second") }),
      event(4, "response", { n: 2, response: { status: 404 } }),
    ];
    expect(refusedRequest(events)).toEqual({ request: request("/first"), status: 404 });
    expect(refusedRequest(events.slice(0, 1))).toBeNull();
  });
});

describe("the sample that is saved", () => {
  const form = formFor(endpoint("POST", "/a/:id", [["q", "query"]]), null, null, []);

  it("leaves empty fields to Proofcell", () => {
    expect(toSample(form)).toEqual({ sample: saved({}), empty: true });
    const filled = { ...form, params: [{ name: "id", value: "7", examples: [] }], headers: [{ name: " x-a ", value: "1", examples: [] }, { name: "", value: "lost", examples: [] }] };
    expect(toSample(filled)).toEqual({ sample: saved({ params: { id: "7" }, headers: { "x-a": "1" } }), empty: false });
  });

  it("refuses a body that is not JSON", () => {
    expect(JSON.stringify(toSample({ ...form, body: "{name" }))).toContain("The body is not valid JSON");
    expect(toSample({ ...form, body: " [1] " })).toMatchObject({ sample: { body: [1] } });
  });
});
