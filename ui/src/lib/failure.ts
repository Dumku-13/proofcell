/**
 * What went wrong besides the run itself (`Session.warnings`), said so that the
 * user knows what to do about it. A warning is about this machine or about what was
 * kept, whatever the run's status is.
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

export function describeWarning(detail: string): Warning {
  const known = KNOWN.find((k) => detail.startsWith(k.starts));
  return known
    ? { title: known.title, advice: known.advice, detail }
    : { title: "Something else went wrong", advice: "Read the message below before trusting this run.", detail };
}

/** The server reports the sandbox as destroyed only when removing it worked; this is when it did not. */
export const sandboxLeft = (warnings: string[]) => warnings.some((w) => w.startsWith("the sandbox could not be removed"));

/** A run whose tests ended and that failed only afterwards, as `pc-server/src/run.rs` words it. */
export const failedOnlyAtTheEnd = (error: string | null) => !!error?.startsWith("The tests ended");
