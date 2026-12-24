import { useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { PlusIcon, XIcon } from "@phosphor-icons/react";
import { useId, useState } from "react";
import { configQuery, endpointsQuery, eventsQuery, healthQuery, sampleQuery, settingsQuery, useSaveSample, useStartSession } from "../api/queries";
import type { Endpoint, Identity, Sample, Suite } from "../api/types";
import { formFor, refusedRequest, toSample, type Refused, type Row, type SampleForm } from "../lib/sample";
import { cx, Dialog, ErrorNote, Field, Loading } from "./ui";

type Props = {
  projectId: string;
  endpointId: string;
  /** A run whose ordinary request was refused: the form starts from what it sent. */
  refusedRun: string | null;
  /** The suites a test started from here runs. */
  suites: Suite[];
  /** The endpoint has been tested before. */
  again: boolean;
};

/** Opens the form for the request that works, on the endpoint and where a run could not tell. */
export function SampleButton({ className, ...props }: Props & { className?: string }) {
  const [open, setOpen] = useState(false);
  const saved = useQuery(sampleQuery(props.projectId, props.endpointId));
  return (
    <>
      {/* Until the answer is in, neither label would be known to be true. */}
      <button type="button" className={cx("btn", className)} disabled={saved.isPending} onClick={() => setOpen(true)}>
        {saved.data?.sample ? "Edit the request that works" : "Give a request that works"}
      </button>
      <Dialog open={open} onClose={() => setOpen(false)} title="A request that works">
        <Load {...props} onClose={() => setOpen(false)} />
      </Dialog>
    </>
  );
}

function Load({ onClose, ...props }: Props & { onClose: () => void }) {
  const endpoints = useQuery(endpointsQuery(props.projectId));
  const sample = useQuery(sampleQuery(props.projectId, props.endpointId));
  const config = useQuery(configQuery(props.projectId));
  const settings = useQuery(settingsQuery(props.projectId));
  const events = useQuery({ ...eventsQuery(props.refusedRun ?? ""), enabled: props.refusedRun !== null });

  const failed = [endpoints, sample, config, settings].find((q) => q.isError);
  if (failed) return <ErrorNote error={failed.error} onRetry={() => void failed.refetch()} />;
  if (!endpoints.data || !sample.data || !config.data || !settings.data || (props.refusedRun && events.isPending)) {
    return <Loading rows={5} label="Loading the request" />;
  }
  const endpoint = endpoints.data.find((e) => e.id === props.endpointId);
  if (!endpoint) return <p className="text-sm">This endpoint is not in the project any more.</p>;
  return (
    <Fields
      {...props}
      endpoint={endpoint}
      saved={sample.data.sample}
      identities={config.data.identities}
      ownSettings={!settings.data.saved}
      refused={events.data ? refusedRequest(events.data) : null}
      unread={events.isError}
      onClose={onClose}
    />
  );
}

function Fields({
  projectId,
  endpointId,
  suites,
  again,
  endpoint,
  saved,
  identities,
  ownSettings,
  refused,
  unread,
  onClose,
}: Props & {
  endpoint: Endpoint;
  saved: Sample | null;
  identities: Identity[];
  /** Nothing is saved in Proofcell yet, so the first save takes over from the project's file. */
  ownSettings: boolean;
  refused: Refused | null;
  unread: boolean;
  onClose: () => void;
}) {
  // Filled once: what is typed must survive a refetch.
  const [form, setForm] = useState<SampleForm>(() =>
    formFor(endpoint, saved, refused?.request ?? null, identities.flatMap((i) => Object.keys(i.headers))),
  );
  const health = useQuery(healthQuery);
  const save = useSaveSample(projectId, endpointId);
  const start = useStartSession();
  const navigate = useNavigate();
  const result = toSample(form);
  const invalid = "error" in result ? result.error : null;
  const nothing = "sample" in result && result.empty;
  const busy = save.isPending || start.isPending;
  const noTest = health.data?.kill_switch
    ? "The kill switch is engaged, so no test can start."
    : health.data?.docker === false && suites.some((s) => s !== "static")
      ? "Docker is not running, so no test can start."
      : !suites.length
        ? "Choose at least one suite to test."
        : null;

  const submit = (test: boolean) => {
    if (!("sample" in result)) return;
    start.reset();
    save.mutate(result.sample, {
      onSuccess: () => {
        if (!test) {
          onClose();
          return;
        }
        start.mutate(
          { project_id: projectId, endpoint_id: endpointId, suites },
          {
            onSuccess: (session) => {
              onClose();
              void navigate({ to: "/runs/$sessionId", params: { sessionId: session.id } });
            },
          },
        );
      },
    });
  };
  const rows = (part: "params" | "query" | "headers") => ({
    rows: form[part],
    onChange: (next: Row[]) => setForm({ ...form, [part]: next }),
  });
  const owners = (name: string) => identities.filter((i) => name in i.owns).map((i) => i.role);
  const cookies = endpoint.params.filter((p) => p.location === "cookie").map((p) => p.name);

  return (
    <form
      className="flex flex-col gap-3"
      onSubmit={(event) => {
        event.preventDefault();
        if (!nothing && !noTest) submit(true);
      }}
    >
      <p className="text-sm text-ink-2">
        <span className="font-mono [overflow-wrap:anywhere]">{endpoint.id}</span>. Proofcell sends this request first and varies it.
        A field left empty gets a value Proofcell picks.
      </p>
      {refused && (
        <p className="text-sm text-ink-2">
          Started from the request that was sent{refused.status !== null && ` and answered with status ${refused.status}`}.
        </p>
      )}
      {unread && <p className="text-sm text-medium">What that run sent could not be read, so the fields do not show it.</p>}

      {form.params.length > 0 && (
        <Group
          legend="In the path"
          {...rows("params")}
          note={(name) => {
            const who = owners(name);
            return who.length ? `Signed in as ${who.join(" or ")}, Proofcell sends that identity's own ${name}.` : null;
          }}
        />
      )}
      <Group legend="Query" kind="query parameter" {...rows("query")} />
      <Group legend="Headers" kind="header" {...rows("headers")} />
      {form.takesBody && (
        <Field label="Body, as JSON" hint="Sent as the whole body. For a file upload, give the field the file's name.">
          {(id) => (
            <textarea
              id={id}
              className="input resize-y py-2 font-mono text-xs"
              rows={6}
              spellCheck={false}
              aria-invalid={invalid ? true : undefined}
              value={form.body}
              onChange={(event) => setForm({ ...form, body: event.target.value })}
            />
          )}
        </Field>
      )}
      {invalid && <p className="text-sm text-medium">{invalid}</p>}
      {cookies.length > 0 && (
        <p className="text-sm text-ink-3">Cookies ({cookies.join(", ")}) cannot be given here.</p>
      )}

      <div className="rounded-md border border-edge px-3 py-2 text-sm">
        <p className="font-medium">Values are kept as plain text. Use made-up credentials only.</p>
        {ownSettings && (
          <p className="text-ink-2">
            From the first save, Proofcell's settings take the place of the project's own proofcell.json until you give them up under
            Settings. Your folder is not changed.
          </p>
        )}
      </div>

      {save.isError && <ErrorNote error={save.error} />}
      {start.isError && (
        <>
          <p className="text-sm font-medium">Saved, but the test did not start.</p>
          <ErrorNote error={start.error} />
        </>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <button type="submit" className="btn btn-primary" disabled={busy || !!invalid || nothing || !!noTest}>
          {busy ? "Saving..." : again ? "Save and test again" : "Save and test"}
        </button>
        <button type="button" className="btn" disabled={busy || !!invalid || nothing} onClick={() => submit(false)}>
          Save
        </button>
        <button type="button" className="btn btn-quiet" onClick={onClose}>
          Cancel
        </button>
        {saved && (
          <button type="button" className="btn btn-quiet ml-auto" disabled={busy} onClick={() => save.mutate(null, { onSuccess: onClose })}>
            Remove this request
          </button>
        )}
      </div>
      {(noTest || nothing) && (
        <p role="status" className="text-xs text-ink-3">
          {nothing ? "Fill in at least one field to save." : noTest}
        </p>
      )}
    </form>
  );
}

function Group({
  legend,
  kind,
  rows,
  onChange,
  note,
}: {
  legend: string;
  /** What "Add" adds; without it the names are fixed. */
  kind?: string;
  rows: Row[];
  onChange: (rows: Row[]) => void;
  note?: (name: string) => string | null;
}) {
  const id = useId();
  const set = (at: number, change: Partial<Row>) => onChange(rows.map((row, i) => (i === at ? { ...row, ...change } : row)));
  return (
    <fieldset className="flex min-w-0 flex-col gap-1.5">
      <legend className="mb-1 text-sm font-medium text-ink-2">{legend}</legend>
      {rows.map((row, i) => {
        const field = `${id}-${i}`;
        const said = [row.examples.length ? `The source names: ${row.examples.join(", ")}` : null, note?.(row.name)].filter(Boolean);
        return (
          <div key={i} className="grid grid-cols-[minmax(0,8rem)_minmax(0,1fr)_auto] items-start gap-x-2">
            {row.added ? (
              <input className="input font-mono text-xs" aria-label={`Name of the new ${kind}`} value={row.name} onChange={(event) => set(i, { name: event.target.value })} />
            ) : (
              <label htmlFor={field} className="py-1.5 font-mono text-xs [overflow-wrap:anywhere]">
                {row.name}
              </label>
            )}
            <div className="min-w-0">
              <input
                id={field}
                className="input font-mono text-xs"
                aria-label={row.added ? `Value of ${row.name || `the new ${kind}`}` : undefined}
                aria-describedby={said.length ? `${field}-said` : undefined}
                list={row.examples.length ? `${field}-examples` : undefined}
                autoComplete="off"
                spellCheck={false}
                value={row.value}
                onChange={(event) => set(i, { value: event.target.value })}
              />
              {row.examples.length > 0 && (
                <datalist id={`${field}-examples`}>
                  {row.examples.map((example) => (
                    <option key={example} value={example} />
                  ))}
                </datalist>
              )}
              {said.length > 0 && (
                <p id={`${field}-said`} className="mt-0.5 text-xs text-ink-3 [overflow-wrap:anywhere]">
                  {said.join(". ")}
                </p>
              )}
            </div>
            {row.added ? (
              <button type="button" className="btn btn-quiet" aria-label={`Remove ${row.name || `the new ${kind}`}`} onClick={() => onChange(rows.filter((_, n) => n !== i))}>
                <XIcon aria-hidden />
              </button>
            ) : (
              <span />
            )}
          </div>
        );
      })}
      {kind && (
        <button type="button" className="btn btn-quiet self-start" onClick={() => onChange([...rows, { name: "", value: "", examples: [], added: true }])}>
          <PlusIcon aria-hidden />
          Add {kind}
        </button>
      )}
    </fieldset>
  );
}
