/** Contract types. The generated files are the source of truth; this only gathers them. */
export type { Access } from "./generated/Access";
export type { Advisory } from "./generated/Advisory";
export type { AuthzMatrix } from "./generated/AuthzMatrix";
export type { CheckCounts } from "./generated/CheckCounts";
export type { CheckOutcome } from "./generated/CheckOutcome";
export type { CheckResult } from "./generated/CheckResult";
export type { Confidence } from "./generated/Confidence";
export type { Dependency } from "./generated/Dependency";
export type { DependencyGraph } from "./generated/DependencyGraph";
export type { DependencyReport } from "./generated/DependencyReport";
export type { Endpoint } from "./generated/Endpoint";
export type { EventKind } from "./generated/EventKind";
export type { Evidence } from "./generated/Evidence";
export type { Finding } from "./generated/Finding";
export type { FindingSource } from "./generated/FindingSource";
export type { GraphEdge } from "./generated/GraphEdge";
export type { GraphNode } from "./generated/GraphNode";
export type { HttpRequest } from "./generated/HttpRequest";
export type { HttpResponse } from "./generated/HttpResponse";
export type { Identity } from "./generated/Identity";
export type { MatrixCell } from "./generated/MatrixCell";
export type { NodeKind } from "./generated/NodeKind";
export type { NodeStatus } from "./generated/NodeStatus";
export type { Param } from "./generated/Param";
export type { ParamLocation } from "./generated/ParamLocation";
export type { Project } from "./generated/Project";
export type { ProjectConfig } from "./generated/ProjectConfig";
export type { Role } from "./generated/Role";
export type { Sample } from "./generated/Sample";
export type { SandboxInfo } from "./generated/SandboxInfo";
export type { SandboxMetrics } from "./generated/SandboxMetrics";
export type { Session } from "./generated/Session";
export type { SessionDiff } from "./generated/SessionDiff";
export type { SessionEvent } from "./generated/SessionEvent";
export type { SessionResult } from "./generated/SessionResult";
export type { SessionStatus } from "./generated/SessionStatus";
export type { Severity } from "./generated/Severity";
export type { SeverityCounts } from "./generated/SeverityCounts";
export type { Stack } from "./generated/Stack";
export type { Suite } from "./generated/Suite";
export type { TraceStep } from "./generated/TraceStep";

import type { HttpRequest } from "./generated/HttpRequest";
import type { HttpResponse } from "./generated/HttpResponse";

/** Response shapes that API.md defines inline and `pc-core` does not generate. */
export type Health = {
  ok: boolean;
  version: string;
  docker: boolean;
  docker_version: string | null;
  kill_switch: boolean;
  /** Only the development mock server sends this. */
  mock?: boolean;
};
export type Stats = {
  projects: number;
  sessions: number;
  findings: import("./generated/SeverityCounts").SeverityCounts;
  recent_sessions: import("./generated/Session").Session[];
};
export type FsListing = {
  path: string;
  parent: string | null;
  /** Drives on Windows, `/` elsewhere. */
  roots: string[];
  dirs: { name: string; path: string; is_project: boolean }[];
};
export type SemgrepStatus = {
  state: "missing" | "installing" | "ready" | "unavailable";
  /** Name, version and digest of the image. */
  image: string;
  download_mb: number;
  /** Why the last installation failed. */
  error: string | null;
};
/** An app with planted flaws that comes with Proofcell. */
export type SampleApp = { name: string; stack: import("./generated/Stack").Stack; path: string };
export type TreeEntry = { path: string; dir: boolean; size: number };
export type FileContent = { path: string; content: string };
export type AuditLine = {
  ts: string;
  sandbox: string | null;
  action: string;
  allowed: boolean;
  reason: string | null;
};
export type Replay = { request: HttpRequest; response: HttpResponse | null; reproduced: boolean | null };
