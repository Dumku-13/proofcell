import { Link } from "@tanstack/react-router";
import { ArrowClockwiseIcon } from "@phosphor-icons/react";
import { useReplay } from "../api/queries";
import type { Finding, Replay } from "../api/types";
import { proofNeedles } from "../lib/proof";
import { toolName } from "../lib/stack";
import { reveal } from "../lib/text";
import { requestMessage, responseMessage } from "../lib/wire";
import { HttpMessage } from "./HttpMessage";
import { ErrorNote, SeverityTag, Prose } from "./ui";

export function FindingDetail({ finding }: { finding: Finding }) {
  const { evidence } = finding;
  const needles = proofNeedles(evidence);
  return (
    <article className="min-w-0 space-y-4" aria-label={finding.title}>
      <header>
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
          <SeverityTag severity={finding.severity} />
          <span className="text-sm text-ink-3">{finding.confidence} confidence</span>
          <span className="text-sm text-ink-3">
            {finding.source === "static" ? "found in source" : "proven by request"}
            {finding.tool && ` by ${toolName(finding.tool)}`}
          </span>
        </div>
        <h2 className="mt-1 text-xl [overflow-wrap:anywhere]"><Prose text={finding.title} /></h2>
        <dl className="mt-2 grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-sm">
          {finding.endpoint_id && (
            <Fact label="Endpoint">
              <span className="font-mono">{finding.endpoint_id}</span>
            </Fact>
          )}
          {finding.param && (
            <Fact label="Input">
              <span className="font-mono">{finding.param}</span>
            </Fact>
          )}
          {finding.file && (
            <Fact label="Source">
              <SourceLink projectId={finding.project_id} file={finding.file} line={finding.line} />
            </Fact>
          )}
          <Fact label="Weakness">{finding.cwe}</Fact>
          <Fact label="Detector">
            <span className="font-mono">{finding.rule_id}</span>
          </Fact>
        </dl>
      </header>

      <Section title="What is wrong">
        <p className="max-w-[72ch] whitespace-pre-wrap [overflow-wrap:anywhere]"><Prose text={finding.description} /></p>
      </Section>

      {(evidence.note || evidence.request || evidence.response) && (
        <Section title="Evidence">
          {evidence.note && (
            <p className="mb-2 max-w-[72ch] whitespace-pre-wrap [overflow-wrap:anywhere]"><Prose text={evidence.note} /></p>
          )}
          {(evidence.request || evidence.response) && (
            <div className="grid gap-2 2xl:grid-cols-2">
              {evidence.request && <HttpMessage title="Request" message={requestMessage(evidence.request)} />}
              {evidence.response && (
                <HttpMessage
                  title="Response"
                  note={`${evidence.response.duration_ms} ms${evidence.response.truncated ? ", cut off at 256 KiB" : ""}`}
                  message={responseMessage(evidence.response)}
                  needles={needles}
                />
              )}
            </div>
          )}
        </Section>
      )}

      {evidence.trace.length > 0 && (
        <Section title="Path from input to sink">
          <ol className="space-y-0 border-l border-edge">
            {evidence.trace.map((step, i) => (
              <li key={`${step.file}:${step.line}:${i}`} className="relative pb-3 pl-4 last:pb-0">
                <span
                  aria-hidden
                  className="absolute -left-[5px] top-1.5 size-[9px] border border-ink bg-bg last-of-type:bg-ink"
                />
                <p className="text-sm">
                  {i === 0 ? <strong className="font-semibold">Source. </strong> : null}
                  {i === evidence.trace.length - 1 && i > 0 ? <strong className="font-semibold text-high">Sink. </strong> : null}
                  <Prose text={step.note} />
                </p>
                <SourceLink projectId={finding.project_id} file={step.file} line={step.line} />
                <pre className="mt-1 overflow-x-auto rounded-sm border border-line bg-bg px-2 py-1 text-xs" tabIndex={0}>
                  {reveal(step.code)}
                </pre>
              </li>
            ))}
          </ol>
        </Section>
      )}

      <Section title="How to fix it">
        <p className="max-w-[72ch] whitespace-pre-wrap [overflow-wrap:anywhere]"><Prose text={finding.recommendation} /></p>
      </Section>

      {finding.source === "dynamic" && evidence.request && <ReplayBox key={finding.id} finding={finding} />}
    </article>
  );
}

function Fact({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <>
      <dt className="text-ink-3">{label}</dt>
      <dd className="min-w-0 [overflow-wrap:anywhere]">{children}</dd>
    </>
  );
}

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section>
      <h3 className="mb-1.5 text-ink-2">{title}</h3>
      {children}
    </section>
  );
}

export function SourceLink({ projectId, file, line }: { projectId: string; file: string; line: number | null }) {
  return (
    <Link
      to="/projects/$projectId"
      params={{ projectId }}
      search={line ? { tab: "files", file, line } : { tab: "files", file }}
      className="link link-target font-mono text-xs [overflow-wrap:anywhere]"
    >
      {file}
      {line ? `:${line}` : ""}
    </Link>
  );
}

const VERDICT: Record<string, { text: string; className: string }> = {
  true: { text: "Still reproduces. The problem is there.", className: "border-high bg-high/10 text-high" },
  // Not the colour of a passed check: one request cannot show that a problem is gone.
  false: { text: "Did not reproduce this time. That alone does not show it is fixed; run the endpoint again.", className: "border-edge text-ink" },
  null: { text: "Could not judge from this response. Read it below.", className: "hatch border-dashed border-medium text-medium" },
};

function ReplayBox({ finding }: { finding: Finding }) {
  const replay = useReplay();
  return (
    <section className="rounded-md border border-line p-3">
      <div className="flex flex-wrap items-center gap-3">
        <button type="button" className="btn" disabled={replay.isPending} onClick={() => replay.mutate(finding.id)}>
          <ArrowClockwiseIcon aria-hidden />
          {replay.isPending ? "Replaying..." : "Replay request"}
        </button>
        <p className="text-sm text-ink-3" role="status">
          {replay.isPending
            ? "Building a fresh sandbox and sending the request again. This can take a few minutes."
            : "Sends the same request to a fresh sandbox of the current copy."}
        </p>
      </div>
      {replay.isError && <ErrorNote error={replay.error} className="mt-3" />}
      {replay.data && <ReplayResult result={replay.data} needles={proofNeedles(finding.evidence)} />}
    </section>
  );
}

function ReplayResult({ result, needles }: { result: Replay; needles: string[] }) {
  const verdict = VERDICT[String(result.reproduced)] ?? VERDICT.null;
  return (
    <div className="mt-3 space-y-2">
      <p role="status" className={`rounded-sm border px-2 py-1 text-sm font-semibold ${verdict?.className ?? ""}`}>
        {verdict?.text}
      </p>
      {result.response && (
        <HttpMessage title="Replayed response" message={responseMessage(result.response)} needles={needles} />
      )}
    </div>
  );
}
