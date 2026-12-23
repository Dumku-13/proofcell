/**
 * A run's error text joins why it stopped with what went wrong while closing it
 * (`pc-server/src/run.rs`). The first can be a long crash trace of the tested app;
 * the others are about this machine and must not end up folded inside it.
 */
export type Warning = { title: string; detail: string; advice: string };

const KNOWN: { starts: string; title: string; advice: string }[] = [
  {
    starts: "the sandbox could not be removed",
    title: "The sandbox could not be removed",
    advice:
      "Its containers or network may still exist in Docker. Engage the kill switch or restart Proofcell to remove them.",
  },
  {
    starts: "part of the results could not be saved",
    title: "Part of the results could not be saved",
    advice: "What is shown is incomplete. Check the free disk space, then run it again.",
  },
];

export function splitFailure(message: string | null | undefined): { failure: string | null; warnings: Warning[] } {
  let failure = message ?? "";
  const warnings: Warning[] = [];
  // Appended in this order, so the last one is cut off first.
  for (const known of [...KNOWN].reverse()) {
    const at = failure.startsWith(known.starts) ? 0 : failure.lastIndexOf(`. ${known.starts}`);
    if (at < 0) continue;
    const detail = failure.slice(at === 0 ? 0 : at + 2);
    failure = failure.slice(0, at);
    warnings.unshift({ title: known.title, detail, advice: known.advice });
  }
  return { failure: failure || null, warnings };
}
