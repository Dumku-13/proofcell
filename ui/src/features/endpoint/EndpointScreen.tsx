import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate, useParams, useSearch } from "@tanstack/react-router";
import { PlayIcon } from "@phosphor-icons/react";
import { Fragment, useMemo, useState } from "react";
import { configQuery, endpointsQuery, graphQuery, healthQuery, projectQuery, useStartSession } from "../../api/queries";
import type { Endpoint, GraphNode, Suite } from "../../api/types";
import { Empty, ErrorNote, Loading, Page, PageHeader, Panel } from "../../components/ui";
import { handlerPlace, registeredElsewhere } from "../../lib/endpoint";
import { SUITES } from "../../lib/format";
import { useTitle } from "../../lib/useTitle";
import { FileView } from "../project/FileBrowser";
import { DependencyView } from "./DependencyMap";

export function EndpointScreen() {
  const { projectId } = useParams({ from: "/projects/$projectId/endpoint" });
  const { id } = useSearch({ from: "/projects/$projectId/endpoint" });
  const endpoints = useQuery(endpointsQuery(projectId));
  const endpoint = endpoints.data?.find((e) => e.id === id);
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
      <Page>
        <ErrorNote error={endpoints.error} onRetry={() => void endpoints.refetch()} />
      </Page>
    );
  }
  if (!endpoint) {
    return (
      <Page>
        <Empty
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
  return <EndpointView key={`${projectId}:${endpoint.id}`} projectId={projectId} endpoint={endpoint} />;
}

function EndpointView({ projectId, endpoint }: { projectId: string; endpoint: Endpoint }) {
  const project = useQuery(projectQuery(projectId));
  const graph = useQuery(graphQuery(projectId, endpoint.id));
  const [node, setNode] = useState<GraphNode | null>(null);
  const handler = handlerPlace(endpoint);
  const [file, setFile] = useState<{ path: string; line: number | undefined }>({ path: handler.file, line: handler.line });
  const marks = useMemo(
    () => endpoint.params.filter((p) => p.file === file.path).map((p) => ({ line: p.line })),
    [endpoint.params, file.path],
  );

  const select = (next: GraphNode) => {
    setNode(next);
    if (next.file) setFile({ path: next.file, line: next.file === handler.file ? handler.line : undefined });
  };

  return (
    <Page wide>
      <Link to="/projects/$projectId" params={{ projectId }} className="link link-target text-sm">
        {project.data?.name ?? "Project"}
      </Link>
      <div className="mt-1" />
      <PageHeader
        mono
        title={endpoint.id}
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
            {", middleware "}
            {!endpoint.middlewares.length && "none"}
            {endpoint.middlewares.map((name, i) => (
              <Fragment key={`${i}:${name}`}>
                {i > 0 && ", then "}
                <span className="font-mono">{name}</span>
              </Fragment>
            ))}
          </span>
        }
      />
      <div className="grid items-start gap-4 xl:grid-cols-[minmax(0,1fr)_22rem]">
        <div className="min-w-0 space-y-4">
          <Panel title="Dependency map">
            {graph.isPending ? (
              <Loading rows={6} label="Tracing dependencies" />
            ) : graph.isError ? (
              <ErrorNote className="m-3" error={graph.error} onRetry={() => void graph.refetch()} />
            ) : (
              <DependencyView graph={graph.data} map selected={node?.id ?? null} onSelect={select} />
            )}
          </Panel>
          <Panel
            title={<span className="font-mono text-sm font-medium [overflow-wrap:anywhere]">{file.path}</span>}
            actions={
              file.path !== handler.file && (
                <button type="button" className="btn" onClick={() => setFile({ path: handler.file, line: handler.line })}>
                  Back to handler
                </button>
              )
            }
          >
            <FileView projectId={projectId} path={file.path} line={file.line} marks={marks} height="26rem" />
          </Panel>
        </div>
        <div className="min-w-0 space-y-4 max-xl:order-first">
          <RunPanel projectId={projectId} endpoint={endpoint} />
          <Inputs endpoint={endpoint} />
          <Identities projectId={projectId} />
        </div>
      </div>
    </Page>
  );
}

function RunPanel({ projectId, endpoint }: { projectId: string; endpoint: Endpoint }) {
  const health = useQuery(healthQuery);
  const start = useStartSession();
  const navigate = useNavigate();
  const [off, setOff] = useState<Set<Suite>>(new Set());
  // Source analysis only reads files, so it is the one suite that runs without Docker.
  const noDocker = !health.isError && health.data?.docker === false;
  const usable = (suite: Suite) => !noDocker || suite === "static";
  const suites = SUITES.map((s) => s.id).filter((s) => !off.has(s) && usable(s));

  const blocker = health.isError
    ? "The server is not reachable."
    : health.data?.kill_switch
      ? "The kill switch is engaged."
      : !suites.length
          ? noDocker
          ? "Only source analysis can run without Docker. Select it to start."
          : "Choose at least one suite."
          : null;

  const toggle = (suite: Suite) => {
    const next = new Set(off);
    if (!next.delete(suite)) next.add(suite);
    setOff(next);
  };

  return (
    <Panel title="Test this endpoint">
      <fieldset className="divide-y divide-line">
        <legend className="sr-only">Test suites</legend>
        {SUITES.map((suite) => (
          <label key={suite.id} className="flex cursor-pointer gap-2.5 px-3 py-2 hover:bg-raised">
            <input
              type="checkbox"
              className="mt-0.5 size-4 shrink-0 accent-[var(--color-ink)]"
              checked={!off.has(suite.id) && usable(suite.id)}
              disabled={!usable(suite.id)}
              onChange={() => toggle(suite.id)}
            />
            <span>
              <span className="block text-sm font-medium">{suite.label}</span>
              <span className="block text-xs text-ink-3">{suite.does}</span>
            </span>
          </label>
        ))}
      </fieldset>
      <div className="border-t border-line p-3">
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
        <p role="status" className="mt-2 text-xs text-ink-3">
          {blocker ??
            (noDocker
              ? "Only source analysis can run without Docker."
              : "Builds a temporary sandbox with no internet route and removes it afterwards.")}
        </p>
      </div>
    </Panel>
  );
}

function Inputs({ endpoint }: { endpoint: Endpoint }) {
  return (
    <Panel title="Inputs the handler reads">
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
                <td>{p.location}</td>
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
        <p className="p-3 text-sm text-ink-3">
          None configured, so only anonymous requests can be sent. Add identities in <span className="font-mono">proofcell.json</span> to
          test who can reach what.
        </p>
      ) : (
        <ul className="divide-y divide-line">
          {config.data.identities.map((identity) => (
            <li key={identity.role} className="flex flex-wrap justify-between gap-2 px-3 py-1.5 text-sm">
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
