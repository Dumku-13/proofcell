/**
 * Semgrep, the second source scanner: whether it is there, and the one way to install it. A FastAPI
 * project's source is read by nothing else, so where it is missing that part is "not tested" and says so.
 */
import { useQuery } from "@tanstack/react-query";
import { DownloadSimpleIcon } from "@phosphor-icons/react";
import type { ReactNode } from "react";
import { healthQuery, semgrepQuery, useInstallSemgrep } from "../api/queries";
import type { SemgrepStatus, Stack } from "../api/types";
import { cx, ErrorNote } from "./ui";

/** The full block, where the source is the subject of the screen. */
export function SemgrepSetup({ stack, className }: { stack: Stack; className?: string }) {
  const status = useQuery(semgrepQuery).data;
  // A server without it says 404: there is nothing to offer, and the results say what was not read.
  if (!status) return null;
  const only = stack === "fastapi";

  if (status.state === "ready") {
    return (
      <p role="status" className={cx("text-sm text-ink-3", className)}>
        <strong className="font-semibold text-ink-2">Semgrep is installed.</strong>{" "}
        {only ? "It reads the source of this project." : "It reads the source next to Proofcell's own checks."}
      </p>
    );
  }

  return (
    <section
      aria-label="Semgrep"
      // Where it is only an addition it takes the width, so that the findings stay in view.
      className={cx(
        "rounded-md border py-2.5 pr-3 text-sm",
        only ? "untested border-dashed border-medium" : "flex flex-wrap items-start gap-x-10 gap-y-1 border-line bg-surface pl-3",
        className,
      )}
    >
      <div className="max-w-[68ch] min-w-0">
        <p className={cx("font-semibold", only && "text-medium")}>
          <span role="status">{titleOf(status.state)}</span>
        </p>
        <p className="text-ink-2">
          {only
            ? "Nothing else reads FastAPI source, so the source of this project is not tested."
            : "Proofcell's own checks read the source. Semgrep adds a second reading with more of Proofcell's rules."}
        </p>
      </div>
      <div className="max-w-[68ch] min-w-0">
        <SemgrepInstall status={status}>
          {(downloading) => (
            <>
              {downloading ? "Downloading" : "Installing downloads"} {status.download_mb} MB from Docker Hub, once: the image{" "}
              <span className="font-mono text-xs">{status.image.split("@")[0]}</span>. Nothing of your project is sent. It then runs
              on this machine with no network.
            </>
          )}
        </SemgrepInstall>
      </div>
    </section>
  );
}

/**
 * The short form, inside something that already says what is not tested. Nothing is shown once it is
 * installed, or where the server cannot install it. `told`: the text above already says that it is not
 * installed, so the title would say it again.
 */
export function SemgrepOffer({ className, told = false }: { className?: string; told?: boolean }) {
  const status = useQuery(semgrepQuery).data;
  if (!status || status.state === "ready") return null;
  return (
    <section aria-label="Semgrep" className={cx("text-sm", className)}>
      {!(told && status.state === "missing") && (
        <p className="font-semibold text-ink">
          <span role="status">{titleOf(status.state)}</span>
        </p>
      )}
      <SemgrepInstall status={status}>
        {(downloading) => (
          <>
            {downloading ? "Downloading" : "Downloads"} its image, {status.download_mb} MB from Docker Hub, once. Nothing of your
            project is sent.
          </>
        )}
      </SemgrepInstall>
    </section>
  );
}

const titleOf = (state: SemgrepStatus["state"]) =>
  state === "installing"
    ? "Installing Semgrep"
    : state === "unavailable"
      ? "Semgrep cannot be used while Docker does not answer"
      : "Semgrep is not installed";

/** What is downloaded, the button, and how the download is going. */
function SemgrepInstall({ status, children }: { status: SemgrepStatus; children: (downloading: boolean) => ReactNode }) {
  const health = useQuery(healthQuery);
  const install = useInstallSemgrep();
  const { state, error } = status;
  const killed = !!health.data?.kill_switch;
  if (state === "unavailable") return null;
  return (
    <>
      {state === "missing" && error && (
        <p role="alert" className="mt-1 text-danger [overflow-wrap:anywhere]">
          The installation failed: {error}
        </p>
      )}
      <p className="mt-0.5 max-w-[68ch] text-ink-3 [overflow-wrap:anywhere]">{children(state === "installing")}</p>
      {state === "installing" && (
        <>
          <div role="progressbar" aria-label="Downloading Semgrep" className="indeterminate mt-2 max-w-md" />
          <p className="mt-1 text-xs text-ink-3">You can leave this screen. The download goes on.</p>
        </>
      )}
      {state === "missing" && (
        <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1">
          <button type="button" className="btn btn-primary" disabled={killed || install.isPending} onClick={() => install.mutate()}>
            <DownloadSimpleIcon aria-hidden />
            {error ? "Try the installation again" : "Install Semgrep"}
          </button>
          {killed && <span className="text-ink-3">Release the kill switch to install it.</span>}
        </div>
      )}
      {install.isError && <ErrorNote error={install.error} className="mt-2" />}
    </>
  );
}
