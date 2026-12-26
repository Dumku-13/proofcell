import { createRootRoute, createRoute, createRouter, lazyRouteComponent, Link } from "@tanstack/react-router";
import type { SessionStatus } from "../api/types";
import { Empty, ErrorPage, Page } from "../components/ui";
import { AuditScreen } from "../features/audit/AuditScreen";
import { FindingsScreen } from "../features/findings/FindingsScreen";
import { HistoryScreen } from "../features/history/HistoryScreen";
import { ImportScreen } from "../features/import/ImportScreen";
import { OverviewScreen } from "../features/overview/OverviewScreen";
import { ProjectScreen } from "../features/project/ProjectScreen";
import { ProjectsScreen } from "../features/projects/ProjectsScreen";
import { RunScreen } from "../features/run/RunScreen";
import { oneOf, severityList, str } from "../lib/filters";
import { STATUS_LABEL } from "../lib/format";
import { RESULT_TABS } from "../lib/resultTabs";
import { Shell } from "./Shell";

const notFound = () => (
  <Page>
    <Empty heading="h1" title="There is no screen at this address" action={<Link to="/" className="btn">Go to overview</Link>} />
  </Page>
);

const root = createRootRoute({ component: Shell, notFoundComponent: notFound });

const overview = createRoute({ getParentRoute: () => root, path: "/", component: OverviewScreen });
const importRoute = createRoute({ getParentRoute: () => root, path: "/import", component: ImportScreen });
const projects = createRoute({ getParentRoute: () => root, path: "/projects", component: ProjectsScreen });

export const projectRoute = createRoute({
  getParentRoute: () => root,
  path: "/projects/$projectId",
  component: ProjectScreen,
  validateSearch: (s: Record<string, unknown>): { tab?: "files" | "scan" | "dependencies" | "settings"; view?: "plate"; q?: string; file?: string; line?: number; finding?: string } => ({
    ...optional("tab", oneOf(s.tab, ["files", "scan", "dependencies", "settings"] as const)),
    ...optional("view", oneOf(s.view, ["plate"] as const)),
    ...optional("q", str(s.q)),
    ...optional("file", str(s.file)),
    ...optional("line", positive(s.line)),
    ...optional("finding", str(s.finding)),
  }),
});

export const endpointRoute = createRoute({
  getParentRoute: () => root,
  path: "/projects/$projectId/endpoint",
  // React Flow and the graph layout load only when a map is first shown.
  component: lazyRouteComponent(() => import("../features/endpoint/EndpointScreen"), "EndpointScreen"),
  validateSearch: (s: Record<string, unknown>): { id: string } => ({ id: str(s.id) ?? "" }),
});

export const runRoute = createRoute({
  getParentRoute: () => root,
  path: "/runs/$sessionId",
  component: RunScreen,
});

export const resultRoute = createRoute({
  getParentRoute: () => root,
  path: "/runs/$sessionId/result",
  component: lazyRouteComponent(() => import("../features/result/ResultScreen"), "ResultScreen"),
  validateSearch: (s: Record<string, unknown>): { tab?: (typeof RESULT_TABS)[number]; finding?: string } => ({
    ...optional("tab", oneOf(s.tab, RESULT_TABS)),
    ...optional("finding", str(s.finding)),
  }),
});

export const findingsRoute = createRoute({
  getParentRoute: () => root,
  path: "/findings",
  component: FindingsScreen,
  validateSearch: (
    s: Record<string, unknown>,
  ): { severity?: ReturnType<typeof severityList>; source?: "dynamic" | "static"; project?: string; q?: string; finding?: string } => ({
    ...optional("severity", severityList(s.severity)),
    ...optional("source", oneOf(s.source, ["dynamic", "static"] as const)),
    ...optional("project", str(s.project)),
    ...optional("q", str(s.q)),
    ...optional("finding", str(s.finding)),
  }),
});

export const historyRoute = createRoute({
  getParentRoute: () => root,
  path: "/history",
  component: HistoryScreen,
  validateSearch: (s: Record<string, unknown>): { project?: string; status?: SessionStatus; q?: string } => ({
    ...optional("project", str(s.project)),
    ...optional("status", oneOf(s.status, Object.keys(STATUS_LABEL) as SessionStatus[])),
    ...optional("q", str(s.q)),
  }),
});

export const auditRoute = createRoute({
  getParentRoute: () => root,
  path: "/audit",
  component: AuditScreen,
  validateSearch: (s: Record<string, unknown>): { q?: string; refused?: boolean } => ({
    ...optional("q", str(s.q)),
    ...optional("refused", s.refused === true || s.refused === "true" ? true : undefined),
  }),
});

/** Leaves absent parameters out of the URL instead of writing `?q=undefined`. */
function optional<K extends string, V>(key: K, value: V | undefined): { [P in K]?: V } {
  // The key is always set: the router merges this over the raw address, so leaving
  // it out would let an unrecognised value such as `?tab=nope` through.
  return { [key]: value } as { [P in K]?: V };
}

function positive(value: unknown): number | undefined {
  const n = Number(value);
  return Number.isInteger(n) && n > 0 ? n : undefined;
}

export const router = createRouter({
  routeTree: root.addChildren([
    overview,
    importRoute,
    projects,
    projectRoute,
    endpointRoute,
    runRoute,
    resultRoute,
    findingsRoute,
    historyRoute,
    auditRoute,
  ]),
  defaultErrorComponent: ({ error, reset }) => (
    <ErrorPage title="This screen could not be shown" error={error} onRetry={reset} />
  ),
  defaultNotFoundComponent: notFound,
  scrollRestoration: true,
});

declare module "@tanstack/react-router" {
  interface Register {
    router: typeof router;
  }
}
