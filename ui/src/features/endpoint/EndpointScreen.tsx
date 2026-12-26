import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate, useParams, useSearch } from "@tanstack/react-router";
import { PlayIcon } from "@phosphor-icons/react";
import { Fragment, useMemo, useRef, useState } from "react";
import { configQuery, endpointsQuery, graphQuery, healthQuery, projectQuery, semgrepQuery, sessionsQuery, useStartSession } from "../../api/queries";
import type { Endpoint, GraphNode, Session, Suite } from "../../api/types";
import { FIRST_RUN_TIME } from "../../components/FirstSteps";
import { SampleButton } from "../../components/SampleDialog";
import { SemgrepOffer } from "../../components/Semgrep";
import { SessionLink } from "../../components/SessionTable";
import { cx, Empty, ErrorNote, ErrorPage, Loading, Page, Panel, Screen, SeveritySummary, StatusTag } from "../../components/ui";
import { handlerPlace, registeredElsewhere } from "../../lib/endpoint";
import { formatAgo, SUITES, paramPlace } from "../../lib/format";
import { useMediaQuery } from "../../lib/useMediaQuery";
import { useTitle } from "../../lib/useTitle";
import { words } from "../../lib/stack";
import { doubtOf } from "../../lib/verdict";
import { FileView } from "../project/FileBrowser";
import { DependencyView } from "./DependencyMap";
import { Switcher } from "./Switcher";

export function EndpointScreen() {
  const { projectId } = useParams({ from: "/projects/$projectId/endpoint" });
  const { id } = useSearch({ from: "/projects/$projectId/endpoint" });
  const endpoints = useQuery(endpointsQuery(projectId));
  const endpoint = endpoints.data?.find((e) => e.id === id);
  const project = useQuery(projectQuery(projectId));
  // Beside the panes when the map between them still fits, above them otherwise. Narrower
  // than this, a list there cuts the dependency map off at its sides.
  const beside = useMediaQuery("(min-width: 1360px)");
  useTitle(id);

  if (endpoints.isPending) {
    return (
      <Page wide>
        <Loading rows={8} />
      </Page>
    );
  }
  if (endpoints.isError) {
    return (
      <ErrorPage title="This endpoint could not be loaded" error={endpoints.error} onRetry={() => void endpoints.refetch()} />
    );
  }
  if (!endpoint) {
    return (
      <Page>
        <Empty
          heading="h1"
          title="This endpoint is not in the project"
          action={
            <Link to="/projects/$projectId" params={{ projectId }} className="btn">
              Back to endpoints
            </Link>
          }
        >
          {id || "No endpoint was named."}
        </Empty>
      </Page>
    );
  }
  const switcher = (
    <Switcher projectId={projectId} endpoints={endpoints.data} current={endpoint.id} copiedAt={project.data?.copied_at} beside={beside} />
  );
  return (
    <div className={cx("flex min-h-full", beside ? "h-full flex-row" : "flex-col")}>
      {beside ? (
        <div className="flex min-h-0 w-64 shrink-0 flex-col border-r border-line">{switcher}</div>
      ) : (
        <details className="border-b border-line">
          <summary className="cursor-pointer px-4 py-2 text-sm font-medium">Switch endpoint ({endpoints.data.length})</summary>
          {switcher}
        </details>
      )}
      <div className={cx("min-w-0 flex-1", beside && "min-h-0")}>
        <EndpointView key={`${projectId}:${endpoint.id}`} projectId={projectId} endpoint={endpoint} />
      </div>
    </div>
  );
}

function EndpointView({ projectId, endpoint }: { projectId: string; endpoint: Endpoint }) {
  const project = useQuery(projectQuery(projectId));
  const graph = useQuery(graphQuery(projectId, endpoint.id));
  const [node, setNode] = useState<GraphNode | null>(null);
  const handler = handlerPlace(endpoint);
  const [file, setFile] = useState<{ path: string; line: number | undefined }>({ path: handler.file, line: handler.line });
  // Side by side from here up. Below it the screen is one column, with the test first.
  const columns = useMediaQuery("(min-width: 1024px)");
  // A phone has no room for a code viewer in the middle of the page until a file is wanted.
  const roomy = useMediaQuery("(min-width: 640px)");
  const [opened, setOpened] = useState(false);
  const viewer = useRef<HTMLDivElement>(null);
  const [off, setOff] = useState<Set<Suite>>(new Set());
  const showSource = roomy || opened;
  const marks = useMemo(
    () => endpoint.params.filter((p) => p.file === file.path).map((p) => ({ line: p.line })),
    [endpoint.params, file.path],
  );

  const select = (next: GraphNode) => {
    setNode(next);
    if (!next.file) return;
    setFile({ path: next.file, line: next.file === handler.file ? handler.line : undefined });
    if (!roomy) {
      setOpened(true);
      // The viewer is below the list the file was chosen from.
      requestAnimationFrame(() => viewer.current?.scrollIntoView({ block: "start" }));
    }
  };

  const run = <RunPanel projectId={projectId} endpoint={endpoint} off={off} onOff={setOff} />;

  return (
    <Screen
      mono
      title={endpoint.id}
      back={
        <Link to="/projects/$projectId" params={{ projectId }} className="link link-target text-sm">
          {project.data?.name ?? "Project"}
        </Link>
      }
      meta={
        <span className="[overflow-wrap:anywhere]">
          <span className="font-mono">
            {handler.file}:{handler.line}
          </span>
          {endpoint.handler && (
            <>
              {", handler "}
              <span className="font-mono">{endpoint.handler}</span>
            </>
          )}
          {registeredElsewhere(endpoint) && (
            <>
              {", registered at "}
              <span className="font-mono">
                {endpoint.file}:{endpoint.line}
              </span>
            </>
          )}
          {project.data?.stack === "fastapi" ? ", depends on " : ", middleware "}
          <Middleware names={endpoint.middlewares} />
        </span>
      }
      bodyClass="lg:grid lg:grid-cols-[minmax(0,1fr)_19rem] lg:grid-rows-[minmax(0,1fr)] lg:overflow-hidden"
    >
      {!columns && run}
      <div className="min-w-0 lg:overflow-auto" role="region" aria-label="Map and source" tabIndex={0}>
        <Panel title="Dependency map" className="border-b border-line">
          {graph.isPending ? (
            <Loading rows={6} label="Tracing dependencies" />
          ) : graph.isError ? (
            <ErrorNote className="m-3" error={graph.error} onRetry={() => void graph.refetch()} />
          ) : (
            <DependencyView graph={graph.data} packages={words(project.data?.stack).packages} map selected={node?.id ?? null} onSelect={select} />
          )}
        </Panel>
        <div ref={viewer} className="max-lg:border-b max-lg:border-line">
          <Panel
            title={<span className="font-mono text-sm font-semibold [overflow-wrap:anywhere]">{file.path}</span>}
            actions={
              <>
                {showSource && file.path !== handler.file && (
                  <button type="button" className="btn" onClick={() => setFile({ path: handler.file, line: handler.line })}>
                    Back to handler
                  </button>
                )}
                {!roomy && (
                  <button type="button" className="btn" aria-expanded={opened} onClick={() => setOpened(!opened)}>
                    {opened ? "Close source" : "Show source"}
                  </button>
                )}
              </>
            }
          >
            {showSource && <FileView projectId={projectId} path={file.path} line={file.line} marks={marks} height="26rem" />}
          </Panel>
        </div>
      </div>
      <div className="min-w-0 border-line lg:overflow-auto lg:border-l">
        {columns && run}
        <Inputs endpoint={endpoint} />
        <Identities projectId={projectId} />
      </div>
    </Screen>
  );
}

/** A real app can run twenty of these before the handler: the first few, the rest on request. */
function Middleware({ names }: { names: string[] }) {
  const [all, setAll] = useState(false);
  if (!names.length) return "none";
  // Never "and 1 more": the name is shorter than saying so.
  const long = names.length > MIDDLEWARE + 1;
  const shown = long && !all ? names.slice(0, MIDDLEWARE) : names;
  return (
    <>
      {shown.map((name, i) => (
        <Fragment key={`${i}:${name}`}>
          {i > 0 && ", then "}
          <span className="font-mono">{name}</span>
        </Fragment>
      ))}
      {long && (
        <>
          {all ? " " : ", and "}
          <button type="button" className="link link-target cursor-pointer" aria-expanded={all} onClick={() => setAll(!all)}>
            {all ? "Show fewer" : `${names.length - MIDDLEWARE} more`}
          </button>
        </>
      )}
    </>
  );
}

const MIDDLEWARE = 3;

/** What the newest run of this endpoint said, with the way to it. */
function LastRun({ last }: { last: Session }) {
  return (
    <p className="flex flex-wrap items-center gap-x-3 border-b border-line px-4 py-1.5 text-sm">
      <SessionLink session={last} className="link link-target">
        Last run {formatAgo(last.created_at)}
      </SessionLink>
      <StatusTag status={last.status} />
      <SeveritySummary counts={last.counts} doubt={doubtOf(last)} empty={last.status === "completed" ? "No findings" : ""} />
    </p>
  );
}

function RunPanel({
  projectId,
  endpoint,
  off,
  onOff,
}: {
  projectId: string;
  endpoint: Endpoint;
  /** Suites the user has unticked; kept by the caller, which moves this panel on narrow windows. */
  off: Set<Suite>;
  onOff: (off: Set<Suite>) => void;
}) {
  const health = useQuery(healthQuery);
  const start = useStartSession();
  const navigate = useNavigate();
  const stack = useQuery(projectQuery(projectId)).data?.stack;
  const semgrep = useQuery(semgrepQuery).data?.state;
  const python = stack === "fastapi";
  const unread = python && semgrep !== undefined && semgrep !== "ready";
  // Source analysis only reads files, so it is the one suite that runs without Docker. Not for
  // FastAPI, whose source is read by Semgrep in a sandbox of its own.
  const noDocker = !health.isError && health.data?.docker === false;
  const usable = (suite: Suite) => !noDocker || (suite === "static" && !python);
  const suites = SUITES.map((s) => s.id).filter((s) => !off.has(s) && usable(s));
  const sessions = useQuery(sessionsQuery());
  const last = (sessions.data ?? [])
    .filter((s) => s.project_id === projectId && s.endpoint_id === endpoint.id)
    .sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at))[0];

  const blocker = health.isError
    ? "The server is not reachable."
    : health.data?.kill_switch
      ? "The kill switch is engaged."
      : noDocker && python
        ? "Start Docker: every test of a FastAPI project runs in it."
        : !suites.length
          ? noDocker
            ? "Only source analysis can run without Docker. Select it to start."
            : "Choose at least one suite."
          : null;

  const toggle = (suite: Suite) => {
    const next = new Set(off);
    if (!next.delete(suite)) next.add(suite);
    onOff(next);
  };

  return (
    <Panel title="Test this endpoint" className="border-b border-line">
      {last && <LastRun last={last} />}
      <fieldset className="divide-y divide-line">
        <legend className="sr-only">Test suites</legend>
        {SUITES.map((suite) => (
          <label key={suite.id} className="flex cursor-pointer gap-2.5 px-4 py-1.5 hover:bg-raised">
            <input
              type="checkbox"
              className="mt-0.5 size-4 shrink-0 accent-[var(--color-ink)]"
              checked={!off.has(suite.id) && usable(suite.id)}
              disabled={!usable(suite.id)}
              onChange={() => toggle(suite.id)}
            />
            <span>
              <span className="block text-sm font-medium">{suite.label}</span>
              <span className="block text-xs text-ink-3">
                {suite.id === "static" && python ? "Semgrep reads the files this endpoint uses for dangerous calls." : suite.does}
              </span>
              {suite.id === "static" && unread && <span className="block text-xs font-semibold text-medium">Will not be tested.</span>}
            </span>
          </label>
        ))}
      </fieldset>
      <div className="border-t border-line px-4 py-3">
        <button
          type="button"
          className="btn btn-primary w-full"
          disabled={!!blocker || start.isPending}
          onClick={() =>
            start.mutate(
              { project_id: projectId, endpoint_id: endpoint.id, suites },
              { onSuccess: (session) => void navigate({ to: "/runs/$sessionId", params: { sessionId: session.id } }) },
            )
          }
        >
          <PlayIcon aria-hidden weight="fill" />
          {start.isPending ? "Starting..." : "Start test"}
        </button>
        {start.isError && <ErrorNote error={start.error} className="mt-2" />}
        <SampleButton
          className="mt-2 w-full"
          projectId={projectId}
          endpointId={endpoint.id}
          refusedRun={last && doubtOf(last) === "Mostly inconclusive" ? last.id : null}
          suites={suites}
          again={!!last}
        />
        <p role="status" className="mt-2 text-xs text-ink-3">
          {blocker ??
            (noDocker
              ? "Only source analysis can run without Docker."
              : "Builds a temporary sandbox with no internet route and removes it afterwards.")}
        </p>
        {!blocker && !noDocker && sessions.isSuccess && !last && <p className="mt-1 text-xs text-ink-3">{FIRST_RUN_TIME}</p>}
      </div>
      {/* Below the start button, which it does not hold up: the other suites run without it. */}
      {unread && <SemgrepOffer className="border-t border-line px-4 py-3" />}
    </Panel>
  );
}

function Inputs({ endpoint }: { endpoint: Endpoint }) {
  return (
    <Panel title="Inputs the handler reads" className="border-b border-line">
      {!endpoint.params.length ? (
        <Empty title="None found">Analysis could not see the handler reading request input.</Empty>
      ) : (
        <table className="data">
          <thead>
            <tr>
              <th scope="col">Name</th>
              <th scope="col">From</th>
              <th scope="col">Line</th>
            </tr>
          </thead>
          <tbody>
            {endpoint.params.map((p) => (
              <tr key={`${p.location}-${p.name}-${p.line}`}>
                <td className="font-mono text-xs [overflow-wrap:anywhere]">{p.name}</td>
                <td>{paramPlace(p.location)}</td>
                <td className="font-mono text-xs">{p.line}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </Panel>
  );
}

function Identities({ projectId }: { projectId: string }) {
  const config = useQuery(configQuery(projectId));
  return (
    <Panel title="Test identities">
      {config.isPending ? (
        <Loading rows={3} />
      ) : config.isError ? (
        <ErrorNote className="m-3" error={config.error} onRetry={() => void config.refetch()} />
      ) : !config.data.identities.length ? (
        <p className="px-4 py-3 text-sm text-ink-3">
          None configured, so only anonymous requests can be sent. To test who can reach what,{" "}
          <Link to="/projects/$projectId" params={{ projectId }} search={{ tab: "settings" }} className="link">
            add identities in the project's settings
          </Link>
          .
        </p>
      ) : (
        <ul className="divide-y divide-line">
          {config.data.identities.map((identity) => (
            <li key={identity.role} className="flex flex-wrap justify-between gap-2 px-4 py-1.5 text-sm">
              <span className="font-medium">{identity.role}</span>
              <span className="font-mono text-xs text-ink-3">
                {Object.entries(identity.owns)
                  .map(([name, value]) => `owns ${name}=${value}`)
                  .join(", ") || (Object.keys(identity.headers).length ? "signed in" : "no credentials")}
              </span>
            </li>
          ))}
        </ul>
      )}
    </Panel>
  );
}
