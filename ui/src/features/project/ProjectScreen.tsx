import { useQuery } from "@tanstack/react-query";
import { useNavigate, useParams, useSearch } from "@tanstack/react-router";
import { TrashIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { endpointsQuery, projectQuery, sessionsQuery, useDeleteProject } from "../../api/queries";
import { Plate } from "../../components/Plate";
import { Dialog, ErrorNote, Loading, Page, Screen, TabPanel, Tabs, Prose } from "../../components/ui";
import { formatDateTime } from "../../lib/format";
import { useTitle } from "../../lib/useTitle";
import { SyncProject } from "../../components/SyncProject";
import { EndpointList } from "./EndpointList";
import { FileBrowser } from "./FileBrowser";
import { DependenciesTab } from "./DependenciesTab";
import { ScanTab } from "./ScanTab";

type Tab = "endpoints" | "files" | "scan" | "dependencies";

export function ProjectScreen() {
  const { projectId } = useParams({ from: "/projects/$projectId" });
  const { tab = "endpoints" } = useSearch({ from: "/projects/$projectId" });
  const navigate = useNavigate({ from: "/projects/$projectId" });
  const project = useQuery(projectQuery(projectId));
  const endpoints = useQuery(endpointsQuery(projectId));
  const sessions = useQuery({ ...sessionsQuery(), refetchInterval: 4000 });
  useTitle(project.data?.name);

  if (project.isPending) {
    return (
      <Page wide>
        <Loading rows={6} />
      </Page>
    );
  }
  if (project.isError) {
    return (
      <Page>
        <ErrorNote error={project.error} onRetry={() => void project.refetch()} />
      </Page>
    );
  }

  return (
    <Screen
      title={project.data.name}
      meta={
        <>
          <span className="font-mono [overflow-wrap:anywhere]">{project.data.source_path}</span>
          <span className="block">Copied {formatDateTime(project.data.created_at)}. The original is never changed.</span>
        </>
      }
      actions={
        <>
          <SyncProject id={projectId} />
          <DeleteProject id={projectId} name={project.data.name} />
        </>
      }
    >
      {project.data.notes.length > 0 && (
        <ul aria-label="Import notes" className="list-disc border-b border-line bg-surface py-2 pr-4 pl-9 text-sm text-ink-2">
          {project.data.notes.map((note) => (
            <li key={note} className="[overflow-wrap:anywhere]">
              <Prose text={note} />
            </li>
          ))}
        </ul>
      )}
      <section aria-label="Plate" className="border-b border-line px-4 py-3">
        {endpoints.isPending || sessions.isPending ? (
          <Loading rows={3} label="Loading the plate" />
        ) : endpoints.isError || sessions.isError ? (
          <ErrorNote
            error={endpoints.error ?? sessions.error}
            onRetry={() => void Promise.all([endpoints.refetch(), sessions.refetch()])}
          />
        ) : (
          <Plate
            projectId={projectId}
            projectName={project.data.name}
            endpoints={endpoints.data}
            sessions={sessions.data}
            copiedAt={project.data.created_at}
          />
        )}
      </section>
      <div className="px-4 pt-1">
        <Tabs<Tab>
          id="project"
          label="Project sections"
          active={tab}
          onChange={(next) => void navigate({ search: next === "endpoints" ? {} : { tab: next }, replace: true })}
          tabs={[
            { id: "endpoints", label: "Endpoints", count: endpoints.data?.length },
            { id: "files", label: "Files" },
            { id: "scan", label: "Source scan" },
            { id: "dependencies", label: "Dependencies" },
          ]}
        />
      </div>
      <TabPanel id="project" tab={tab}>
        {tab === "endpoints" && <EndpointList projectId={projectId} />}
        {tab === "files" && <FileBrowser projectId={projectId} />}
        {tab === "scan" && <ScanTab projectId={projectId} />}
        {tab === "dependencies" && <DependenciesTab projectId={projectId} />}
      </TabPanel>
    </Screen>
  );
}

function DeleteProject({ id, name }: { id: string; name: string }) {
  const [asking, setAsking] = useState(false);
  const remove = useDeleteProject();
  const navigate = useNavigate();
  return (
    <>
      <button type="button" className="btn btn-quiet" onClick={() => setAsking(true)}>
        <TrashIcon aria-hidden />
        Remove project
      </button>
      <Dialog open={asking} onClose={() => setAsking(false)} title={`Remove ${name}?`}>
        <p className="text-ink-2">
          This deletes Proofcell's copy of the code, its runs and its findings. Your original folder is not touched.
        </p>
        {remove.isError && <ErrorNote error={remove.error} className="mt-3" />}
        <div className="mt-4 flex justify-end gap-2">
          <button type="button" className="btn" onClick={() => setAsking(false)}>
            Cancel
          </button>
          <button
            type="button"
            className="btn btn-danger-solid"
            disabled={remove.isPending}
            onClick={() => remove.mutate(id, { onSuccess: () => void navigate({ to: "/projects" }) })}
          >
            Remove project
          </button>
        </div>
      </Dialog>
    </>
  );
}
