import { useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { ArrowUpIcon, FolderIcon, PackageIcon } from "@phosphor-icons/react";
import { useState, type SyntheticEvent } from "react";
import { fsQuery, useImportProject } from "../../api/queries";
import { SampleApps } from "../../components/FirstSteps";
import { cx, Empty, ErrorNote, Field, Loading, Panel, Screen } from "../../components/ui";
import { useTitle } from "../../lib/useTitle";

export function ImportScreen() {
  useTitle("Import a project");
  const navigate = useNavigate();
  const importProject = useImportProject();
  const [path, setPath] = useState("");
  const [name, setName] = useState("");
  const [browsing, setBrowsing] = useState<string | null>(null);
  const listing = useQuery(fsQuery(browsing));

  const submit = (event: SyntheticEvent) => {
    event.preventDefault();
    const trimmed = path.trim().replace(/^"(.*)"$/, "$1");
    if (!trimmed || importProject.isPending) return;
    importProject.mutate(
      { path: trimmed, ...(name.trim() ? { name: name.trim() } : {}) },
      { onSuccess: (project) => void navigate({ to: "/projects/$projectId", params: { projectId: project.id } }) },
    );
  };

  const choose = (chosen: string) => {
    setPath(chosen);
    importProject.reset();
  };

  return (
    <Screen
      title="Import a project"
      meta="Your folder is only read. Proofcell works on its own copy, and .env files are not copied."
      bodyClass="lg:overflow-hidden"
    >
      <div className="grid lg:h-full lg:grid-cols-[22rem_minmax(0,1fr)] lg:grid-rows-[minmax(0,1fr)]">
        <div className="h-fit min-w-0 px-4 py-3 lg:col-start-1 lg:row-start-1 lg:max-h-full lg:overflow-auto">
          <form onSubmit={submit} className="flex min-w-0 flex-col gap-3">
            <Field label="Folder path" hint="Paste a path or choose a folder from the list.">
              {(id) => (
                <input
                  id={id}
                  className="input font-mono"
                  value={path}
                  onChange={(e) => choose(e.target.value)}
                  spellCheck={false}
                  autoComplete="off"
                  required
                />
              )}
            </Field>
            <Field label="Name (optional)">
              {(id) => <input id={id} className="input" value={name} onChange={(e) => setName(e.target.value)} autoComplete="off" />}
            </Field>
            {importProject.isError && <ErrorNote error={importProject.error} />}
            <button type="submit" className="btn btn-primary" disabled={!path.trim() || importProject.isPending}>
              {importProject.isPending ? "Copying and analyzing..." : "Import"}
            </button>
            {importProject.isPending && (
              <p role="status" className="text-sm text-ink-3">
                Large folders take longer. Keep this page open.
              </p>
            )}
          </form>
          <SampleApps className="mt-4 border-t border-line pt-3" />
        </div>

        <Panel
          title="Choose a folder"
          className="border-line max-lg:border-t lg:col-start-2 lg:min-h-0 lg:overflow-auto lg:border-l"
          actions={
            listing.data && (
              <>
                <button
                  type="button"
                  className="btn"
                  disabled={listing.data.parent === null}
                  onClick={() => setBrowsing(listing.data.parent)}
                >
                  <ArrowUpIcon aria-hidden />
                  Up
                </button>
                <button type="button" className="btn" onClick={() => choose(listing.data.path)}>
                  Use this folder
                </button>
              </>
            )
          }
        >
          {listing.isPending ? (
            <Loading rows={6} />
          ) : listing.isError ? (
            <div className="p-3">
              <ErrorNote error={listing.error} onRetry={() => void listing.refetch()} />
              {browsing !== null && (
                <button type="button" className="btn mt-2" onClick={() => setBrowsing(null)}>
                  Go to home folder
                </button>
              )}
            </div>
          ) : (
            <>
              {listing.data.roots.length > 1 && (
                <div className="flex flex-wrap gap-1 border-b border-line px-4 py-1.5" role="group" aria-label="Drives">
                  {listing.data.roots.map((root) => (
                    <button key={root} type="button" className="btn font-mono" onClick={() => setBrowsing(root)}>
                      {root}
                    </button>
                  ))}
                </div>
              )}
              <p className="border-b border-line px-4 py-1.5 font-mono text-xs text-ink-2 [overflow-wrap:anywhere]">
                {listing.data.path}
              </p>
              {listing.data.dirs.length === 0 ? (
                <Empty title="This folder has no subfolders" />
              ) : (
                <ul className="max-lg:max-h-[60dvh] max-lg:overflow-y-auto divide-y divide-line border-b border-line">
                  {listing.data.dirs.map((dir) => (
                    <li key={dir.path} className={cx("flex items-center gap-2 pr-2", path === dir.path && "bg-raised")}>
                      <button
                        type="button"
                        className="row-link flex min-w-0 flex-1 cursor-pointer items-center gap-2 px-4 py-2 text-left"
                        onClick={() => setBrowsing(dir.path)}
                      >
                        <span className="sr-only">Open </span>
                        {dir.is_project ? (
                          <PackageIcon aria-hidden className="size-4 shrink-0 text-ink" />
                        ) : (
                          <FolderIcon aria-hidden className="size-4 shrink-0 text-ink-3" />
                        )}
                        <span className="min-w-0 truncate">{dir.name}</span>
                        {dir.is_project && <span className="shrink-0 text-xs text-ink-3">project</span>}
                      </button>
                      <button type="button" className="btn btn-quiet" aria-label={`Select ${dir.name}`} onClick={() => choose(dir.path)}>
                        Select
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </>
          )}
        </Panel>
      </div>
    </Screen>
  );
}
