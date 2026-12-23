/** The editor for `proofcell.json`, which tells Proofcell what the code does not say. */
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { configQuery, settingsQuery, useSaveSettings } from "../../api/queries";
import type { ProjectConfig } from "../../api/types";
import { JsonEditor } from "../../components/JsonEditor";
import { cx, Dialog, ErrorNote, Loading, Panel } from "../../components/ui";

const SKELETON = `{
  "samples": {},
  "identities": [],
  "access": {},
  "env": {}
}
`;

/** Edits not yet saved, kept while the user looks at another tab. */
const drafts = new Map<string, { base: string; text: string }>();

export function SettingsTab({ projectId }: { projectId: string }) {
  const settings = useQuery(settingsQuery(projectId));
  if (settings.isPending) return <Loading rows={8} label="Loading the settings" />;
  if (settings.isError) {
    return <ErrorNote className="m-4" error={settings.error} onRetry={() => void settings.refetch()} />;
  }
  return <Editor key={projectId} projectId={projectId} text={settings.data.text} saved={settings.data.saved} />;
}

function Editor({ projectId, text, saved }: { projectId: string; text: string | null; saved: boolean }) {
  const base = text ?? SKELETON;
  const kept = drafts.get(projectId);
  const [state, setState] = useState({ base, draft: kept?.base === base ? kept.text : base });
  // The file in use changed (saved, or given up): the editor follows it.
  if (state.base !== base) setState({ base, draft: base });
  const draft = state.base === base ? state.draft : base;
  const [asking, setAsking] = useState(false);
  const save = useSaveSettings(projectId);
  const revert = useSaveSettings(projectId);
  const changed = draft !== base;

  const edit = (next: string) => {
    setState({ base, draft: next });
    if (next === base) drafts.delete(projectId);
    else drafts.set(projectId, { base, text: next });
    if (save.isError || save.isSuccess) save.reset();
  };

  return (
    <div className="grid lg:min-h-[26rem] lg:flex-1 lg:grid-cols-[minmax(0,1fr)_21rem] lg:grid-rows-[minmax(0,1fr)]">
      <section aria-label="proofcell.json" className="min-w-0 border-line lg:flex lg:min-h-0 lg:flex-col lg:border-r">
        <div className="border-b border-line px-4 py-2 text-sm">
          <p className="font-medium">
            {saved
              ? "Settings saved in Proofcell are in use"
              : text === null
                ? "This project has no proofcell.json"
                : "The project's own proofcell.json is in use"}
          </p>
          <p className="text-ink-3">
            {saved
              ? "They replace the project's own file in this and every later copy."
              : text === null
                ? "What is below is a starting point. Nothing is saved until you save it."
                : "Saving keeps your version in Proofcell. The file in your folder is not changed."}
          </p>
        </div>
        <JsonEditor value={draft} onChange={edit} label="proofcell.json" />
        {save.isError && (
          <div role="alert" className="border-t border-danger bg-danger/10 px-4 py-2 text-sm">
            <p className="font-semibold">Not saved. Nothing changed.</p>
            <p className="font-mono text-xs [overflow-wrap:anywhere] whitespace-pre-wrap">{save.error.message}</p>
          </div>
        )}
        <div className="flex flex-wrap items-center gap-2 border-t border-line px-4 py-2">
          <button
            type="button"
            className="btn btn-primary"
            disabled={!changed || save.isPending || revert.isPending}
            onClick={() => save.mutate(draft, { onSuccess: () => drafts.delete(projectId) })}
          >
            {save.isPending ? "Saving..." : "Save settings"}
          </button>
          <button type="button" className="btn" disabled={!changed || save.isPending} onClick={() => edit(base)}>
            Discard changes
          </button>
          <p role="status" className={cx("text-sm", changed ? "text-medium" : "text-ink-3")}>
            {save.isPending ? "Copying and reading the project again" : changed ? "Not saved yet" : save.isSuccess ? "Saved" : ""}
          </p>
          {saved && (
            <button type="button" className="btn btn-quiet ml-auto" disabled={revert.isPending} onClick={() => setAsking(true)}>
              Use the project's own file again
            </button>
          )}
        </div>
      </section>
      <AsRead projectId={projectId} />

      <Dialog open={asking} onClose={() => setAsking(false)} title="Use the project's own file again?">
        <p className="text-ink-2">
          The settings saved in Proofcell are deleted and cannot be brought back. The project is copied from your folder
          again, so later changes to its code are picked up too.
        </p>
        {revert.isError && <ErrorNote error={revert.error} className="mt-3" />}
        <div className="mt-4 flex justify-end gap-2">
          <button type="button" className="btn" onClick={() => setAsking(false)}>
            Cancel
          </button>
          <button
            type="button"
            className="btn btn-danger-solid"
            disabled={revert.isPending}
            onClick={() =>
              revert.mutate(null, {
                onSuccess: () => {
                  drafts.delete(projectId);
                  setAsking(false);
                },
              })
            }
          >
            Delete saved settings
          </button>
        </div>
      </Dialog>
    </div>
  );
}

/** What the server made of it, including what it worked out itself. */
function AsRead({ projectId }: { projectId: string }) {
  const config = useQuery(configQuery(projectId));
  return (
    <Panel title="As Proofcell reads it" className="border-line max-lg:border-t lg:min-h-0 lg:overflow-auto">
      {config.isPending ? (
        <Loading rows={5} />
      ) : config.isError ? (
        <ErrorNote className="m-3" error={config.error} onRetry={() => void config.refetch()} />
      ) : (
        <dl className="divide-y divide-line text-sm">
          {rows(config.data).map(([name, value]) => (
            <div key={name} className="px-4 py-1.5">
              <dt className="text-ink-3">{name}</dt>
              <dd className="[overflow-wrap:anywhere]">{value}</dd>
            </div>
          ))}
        </dl>
      )}
      <p className="border-t border-line px-4 py-2 text-xs text-ink-3">
        Use fake values only: the sandbox never needs a real password, key or token.
      </p>
    </Panel>
  );
}

function rows(config: ProjectConfig): [string, string][] {
  const list = (values: string[], none: string) => (values.length ? values.join(", ") : none);
  return [
    ["Entry file", config.entry ?? "Not found"],
    ["Port", String(config.port ?? 3000)],
    ["Test identities", list(config.identities.map((i) => i.role), "None, so only anonymous requests are sent")],
    ["Sample requests", list(Object.keys(config.samples), "None")],
    ["Access rules", list(Object.entries(config.access).map(([id, role]) => `${id} needs ${role}`), "Guessed from the code")],
    ["Databases", list(config.services.map((s) => s.kind), "Detected from the code")],
    ["Environment variables set", list(Object.keys(config.env), "None; fake values are made up where the code reads one")],
    ["Placeholder files", list(config.placeholders, "None")],
  ];
}
