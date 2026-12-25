import { QueryClient, queryOptions, useMutation, useQueryClient } from "@tanstack/react-query";
import { api, ApiError, enc } from "./client";
import type {
  AuditLine,
  DependencyGraph,
  DependencyReport,
  Endpoint,
  FileContent,
  Finding,
  FsListing,
  Health,
  Project,
  ProjectConfig,
  Replay,
  Sample,
  Session,
  SessionDiff,
  SessionEvent,
  SampleApp,
  SemgrepStatus,
  SessionResult,
  Stats,
  Suite,
  TreeEntry,
} from "./types";

export const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 5_000,
      // A 4xx will not fix itself; anything else gets one more try.
      retry: (failures, error) =>
        failures < 1 && !(error instanceof ApiError && error.status >= 400 && error.status < 500),
    },
  },
});

export const healthQuery = queryOptions({
  queryKey: ["health"],
  queryFn: ({ signal }) => api<Health>("/api/health", { signal }),
  // A refused session cannot recover by asking again: only the start link fixes it.
  refetchInterval: (query) => (query.state.error instanceof ApiError && query.state.error.status === 401 ? false : 5_000),
  refetchOnWindowFocus: (query) => !(query.state.error instanceof ApiError && query.state.error.status === 401),
  retry: false,
});

/** The apps that come with Proofcell. An older server answers 404, and then none are offered. */
export const sampleAppsQuery = queryOptions({
  queryKey: ["sample-apps"],
  queryFn: async ({ signal }) => (await api<{ samples: SampleApp[] }>("/api/samples", { signal })).samples,
});

/** Whether the second source scanner is installed. Asked again while that is changing. */
export const semgrepQuery = queryOptions({
  queryKey: ["semgrep"],
  queryFn: ({ signal }) => api<SemgrepStatus>("/api/semgrep", { signal }),
  refetchInterval: (query) =>
    query.state.data?.state === "installing" ? 1_500 : query.state.data?.state === "unavailable" ? 5_000 : false,
});

/** Downloads Semgrep's image. Only ever call it from a click on a button that says so. */
export function useInstallSemgrep() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => api<SemgrepStatus>("/api/semgrep/install", { method: "POST", body: { allow_network: true } }),
    onSuccess: (status) => {
      client.setQueryData(semgrepQuery.queryKey, status);
    },
  });
}

export const statsQuery = queryOptions({
  queryKey: ["stats"],
  queryFn: ({ signal }) => api<Stats>("/api/stats", { signal }),
  refetchInterval: 10_000,
});

export const fsQuery = (path: string | null) =>
  queryOptions({
    queryKey: ["fs", path],
    queryFn: ({ signal }) =>
      api<FsListing>(path === null ? "/api/fs" : `/api/fs?path=${enc(path)}`, { signal }),
  });

export const projectsQuery = queryOptions({
  queryKey: ["projects"],
  queryFn: ({ signal }) => api<Project[]>("/api/projects", { signal }),
});

export const projectQuery = (id: string) =>
  queryOptions({
    queryKey: ["projects", id],
    queryFn: ({ signal }) => api<Project>(`/api/projects/${enc(id)}`, { signal }),
  });

export const treeQuery = (id: string) =>
  queryOptions({
    queryKey: ["projects", id, "tree"],
    queryFn: ({ signal }) => api<TreeEntry[]>(`/api/projects/${enc(id)}/tree`, { signal }),
  });

export const fileQuery = (id: string, path: string) =>
  queryOptions({
    queryKey: ["projects", id, "file", path],
    queryFn: ({ signal }) =>
      api<FileContent>(`/api/projects/${enc(id)}/file?path=${enc(path)}`, { signal }),
    staleTime: Infinity,
  });

export const configQuery = (id: string) =>
  queryOptions({
    queryKey: ["projects", id, "config"],
    queryFn: ({ signal }) => api<ProjectConfig>(`/api/projects/${enc(id)}/config`, { signal }),
  });

/** The `proofcell.json` in use: saved in Proofcell, the project's own, or none. */
export const settingsQuery = (id: string) =>
  queryOptions({
    queryKey: ["projects", id, "settings"],
    queryFn: ({ signal }) => api<{ text: string | null; saved: boolean }>(`/api/projects/${enc(id)}/settings`, { signal }),
  });

/** The example request in use for an endpoint: saved in Proofcell or in the project's own file. */
export const sampleQuery = (id: string, endpoint: string) =>
  queryOptions({
    queryKey: ["projects", id, "sample", endpoint],
    queryFn: ({ signal }) => api<{ sample: Sample | null }>(`/api/projects/${enc(id)}/samples?endpoint=${enc(endpoint)}`, { signal }),
  });

export const endpointsQuery = (id: string) =>
  queryOptions({
    queryKey: ["projects", id, "endpoints"],
    queryFn: ({ signal }) => api<Endpoint[]>(`/api/projects/${enc(id)}/endpoints`, { signal }),
  });

export const graphQuery = (id: string, endpoint: string) =>
  queryOptions({
    queryKey: ["projects", id, "graph", endpoint],
    queryFn: ({ signal }) =>
      api<DependencyGraph>(`/api/projects/${enc(id)}/graph?endpoint=${enc(endpoint)}`, { signal }),
  });

/** Read from the lockfile; this never uses the network. */
export const dependenciesQuery = (id: string) =>
  queryOptions({
    queryKey: ["projects", id, "dependencies"],
    queryFn: ({ signal }) => api<DependencyReport>(`/api/projects/${enc(id)}/dependencies`, { signal }),
  });

export const checkKey = (id: string) => ["dependency-check", id] as const;

/** Sends package names and versions out. Only ever call it from a confirmed click. */
export function useCheckDependencies(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationKey: checkKey(id),
    mutationFn: () =>
      api<DependencyReport>(`/api/projects/${enc(id)}/dependencies/check`, { method: "POST", body: { allow_network: true } }),
    onSuccess: (report) => {
      client.setQueryData(dependenciesQuery(id).queryKey, report);
    },
  });
}

export const sessionsQuery = (project?: string) =>
  queryOptions({
    queryKey: ["sessions", { project: project ?? null }],
    queryFn: ({ signal }) =>
      api<Session[]>(project ? `/api/sessions?project=${enc(project)}` : "/api/sessions", { signal }),
  });

export const sessionQuery = (id: string) =>
  queryOptions({
    queryKey: ["session", id],
    queryFn: ({ signal }) => api<Session>(`/api/sessions/${enc(id)}`, { signal }),
  });

export const resultQuery = (id: string) =>
  queryOptions({
    queryKey: ["session", id, "result"],
    queryFn: ({ signal }) => api<SessionResult>(`/api/sessions/${enc(id)}/result`, { signal }),
  });

/**
 * Everything a run reported, stored. Holds the single requests the result only counts.
 * A refetch asks only for what is new: a long run has many megabytes of them.
 */
export const eventsQuery = (id: string) =>
  queryOptions({
    queryKey: ["session", id, "events"],
    queryFn: async ({ signal, client, queryKey }) => {
      const had = client.getQueryData<SessionEvent[]>(queryKey) ?? [];
      const last = had[had.length - 1]?.seq ?? 0;
      const more = await api<SessionEvent[]>(`/api/sessions/${enc(id)}/events?after=${last}`, { signal });
      return more.length ? had.concat(more) : had;
    },
  });

/** `null` means there is no earlier completed run of this endpoint to compare with. */
export const diffQuery = (id: string) =>
  queryOptions({
    queryKey: ["session", id, "diff"],
    queryFn: async ({ signal }) => {
      try {
        return await api<SessionDiff>(`/api/sessions/${enc(id)}/diff`, { signal });
      } catch (error) {
        if (error instanceof ApiError && error.status === 404) return null;
        throw error;
      }
    },
  });

export const findingsQuery = (filter: { project?: string; session?: string } = {}) =>
  queryOptions({
    queryKey: ["findings", filter],
    queryFn: ({ signal }) => {
      const params = new URLSearchParams();
      if (filter.project) params.set("project", filter.project);
      if (filter.session) params.set("session", filter.session);
      const query = params.toString();
      return api<Finding[]>(query ? `/api/findings?${query}` : "/api/findings", { signal });
    },
  });

export const auditQuery = (limit: number) =>
  queryOptions({
    queryKey: ["audit", limit],
    queryFn: ({ signal }) => api<AuditLine[]>(`/api/audit?limit=${limit}`, { signal }),
    refetchInterval: 5_000,
  });

export function useImportProject() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (body: { path: string; name?: string }) =>
      api<Project>("/api/projects", { method: "POST", body }),
    onSuccess: () => client.invalidateQueries(),
  });
}

/** Copies the original folder again, so a fix can be tested and compared. */
export function useSyncProject(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => api<Project>(`/api/projects/${enc(id)}/sync`, { method: "POST" }),
    onSuccess: () => {
      // File contents are cached for good, so drop them.
      client.removeQueries({ queryKey: ["projects", id, "file"] });
      return client.invalidateQueries();
    },
  });
}

/** `text` saves it in Proofcell; `null` goes back to the project's own file. */
export function useSaveSettings(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (text: string | null) =>
      api<Project>(`/api/projects/${enc(id)}/settings`, text === null ? { method: "DELETE" } : { method: "PUT", body: { text } }),
    // Both make a new copy of the project, so everything read from the old one is stale.
    onSuccess: () => {
      client.removeQueries({ queryKey: ["projects", id, "file"] });
      return client.invalidateQueries();
    },
  });
}

/** `null` takes the endpoint's sample out again. */
export function useSaveSample(id: string, endpoint: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (sample: Sample | null) =>
      api<Project>(
        `/api/projects/${enc(id)}/samples?endpoint=${enc(endpoint)}`,
        sample === null ? { method: "DELETE" } : { method: "PUT", body: sample },
      ),
    // It writes the settings, which makes a new copy of the project: as `useSaveSettings`.
    onSuccess: () => {
      client.removeQueries({ queryKey: ["projects", id, "file"] });
      return client.invalidateQueries();
    },
  });
}

export function useDeleteProject() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => api<undefined>(`/api/projects/${enc(id)}`, { method: "DELETE" }),
    onSuccess: (_, id) => {
      client.removeQueries({ queryKey: ["projects", id] });
      return client.invalidateQueries();
    },
  });
}

export function useScanProject(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationKey: ["scan", id],
    mutationFn: () => api<Finding[]>(`/api/projects/${enc(id)}/scan`, { method: "POST" }),
    onSuccess: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: ["findings"] }),
        client.invalidateQueries({ queryKey: ["stats"] }),
      ]),
  });
}

export function useStartSession() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (body: { project_id: string; endpoint_id: string; suites: Suite[] }) =>
      api<Session>("/api/sessions", { method: "POST", body }),
    onSuccess: (session) => {
      client.setQueryData(["session", session.id], session);
      return Promise.all([
        client.invalidateQueries({ queryKey: ["sessions"] }),
        client.invalidateQueries({ queryKey: ["stats"] }),
      ]);
    },
  });
}

export function useCancelSession(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => api<Session>(`/api/sessions/${enc(id)}/cancel`, { method: "POST" }),
    onSuccess: (session) => {
      client.setQueryData(["session", id], session);
    },
  });
}

export function useReplay() {
  return useMutation({
    mutationFn: (findingId: string) =>
      api<Replay>(`/api/findings/${enc(findingId)}/replay`, { method: "POST" }),
  });
}

export function useKillSwitch() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (engaged: boolean) =>
      api<{ kill_switch: boolean }>("/api/kill", { method: "POST", body: { engaged } }),
    onSuccess: () => client.invalidateQueries(),
  });
}
