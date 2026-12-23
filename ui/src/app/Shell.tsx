/**
 * The workbench: a rail of screens, the open screen in the middle, and a status
 * bar that always says whether the server and Docker answer and what is running.
 * On a phone the rail becomes a top bar and the page scrolls as a whole.
 */
import { useQuery } from "@tanstack/react-query";
import { Link, Outlet, useRouterState } from "@tanstack/react-router";
import {
  ClockCounterClockwiseIcon,
  FolderSimpleIcon,
  GridNineIcon,
  ListChecksIcon,
  MagnifyingGlassIcon,
  PowerIcon,
  ScrollIcon,
  WarningDiamondIcon,
  type Icon,
} from "@phosphor-icons/react";
import { useEffect, useRef, useState } from "react";
import { ApiError } from "../api/client";
import { healthQuery, sessionsQuery, useKillSwitch } from "../api/queries";
import type { Health } from "../api/types";
import { cx, Dialog, ErrorNote } from "../components/ui";
import { isFinal, plural, STATUS_LABEL } from "../lib/format";
import { useMediaQuery } from "../lib/useMediaQuery";
import { CommandPalette } from "./CommandPalette";

const NAV: { to: "/" | "/projects" | "/findings" | "/history" | "/audit"; label: string; icon: Icon }[] = [
  { to: "/", label: "Overview", icon: GridNineIcon },
  { to: "/projects", label: "Projects", icon: FolderSimpleIcon },
  { to: "/findings", label: "Findings", icon: ListChecksIcon },
  { to: "/history", label: "History", icon: ClockCounterClockwiseIcon },
  { to: "/audit", label: "Audit log", icon: ScrollIcon },
];

/** Where the screens get their own scrolling panes; below this the page scrolls. */
export const DESK = "(min-width: 1024px)";

export function Shell() {
  const health = useQuery(healthQuery);
  // 401: the server is up, but this browser did not come in through the start link.
  const locked = health.error instanceof ApiError && health.error.status === 401;
  const offline = health.isError && !locked;
  const desk = useMediaQuery(DESK);
  const [palette, setPalette] = useState(false);
  const pathname = useRouterState({ select: (s) => s.location.pathname });
  const main = useRef<HTMLElement>(null);
  const first = useRef(true);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setPalette((open) => !open);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // A new screen: move focus to it so keyboard and screen reader users follow.
  useEffect(() => {
    if (first.current) first.current = false;
    else main.current?.focus({ preventScroll: true });
  }, [pathname]);

  const jump = () => setPalette(true);

  return (
    <div className="flex min-h-dvh flex-col lg:grid lg:h-dvh lg:grid-cols-[5.5rem_minmax(0,1fr)] lg:grid-rows-[minmax(0,1fr)_auto]">
      <a href="#main" className="btn btn-primary fixed left-2 top-2 z-50 -translate-y-20 focus:translate-y-0">
        Skip to content
      </a>

      {desk ? (
        <header className="row-start-1 flex min-h-0 flex-col items-stretch overflow-y-auto border-r border-line bg-surface">
          <Link to="/" className="flex flex-col items-center gap-1 px-1 pt-3 pb-2 text-xs font-semibold [font-stretch:112%]">
            <Mark />
            Proofcell
          </Link>
          <nav aria-label="Main" className="flex flex-col border-t border-line pt-1">
            <NavLinks />
          </nav>
          <div className="mt-auto flex flex-col gap-2 p-2">
            <button type="button" className="btn btn-quiet h-12 flex-col gap-0.5 px-1 text-xs" onClick={jump} aria-keyshortcuts="Control+K">
              <MagnifyingGlassIcon aria-hidden className="size-4" />
              Jump to
            </button>
            <KillSwitch health={health.data} offline={offline} className="h-16 w-full flex-col gap-1 px-1 text-center text-xs leading-4 whitespace-normal" />
          </div>
        </header>
      ) : (
        <header className="sticky top-0 z-30 border-b border-line bg-surface">
          {health.data?.kill_switch && <div aria-hidden className="hazard h-1.5" />}
          <div className="flex h-12 items-center gap-2 px-3">
            <Link to="/" className="flex min-h-8 items-center gap-2 font-semibold [font-stretch:112%]">
              <Mark />
              Proofcell
            </Link>
            <div className="ml-auto flex items-center gap-2">
              <button type="button" className="btn btn-quiet" onClick={jump}>
                <MagnifyingGlassIcon aria-hidden />
                <span className="sr-only sm:not-sr-only">Jump to</span>
              </button>
              <KillSwitch health={health.data} offline={offline} />
            </div>
          </div>
          <nav aria-label="Main" className="flex overflow-x-auto border-t border-line">
            <NavLinks />
          </nav>
        </header>
      )}

      <div className="flex min-w-0 flex-1 flex-col lg:col-start-2 lg:row-start-1 lg:min-h-0">
        {desk && health.data?.kill_switch && <div aria-hidden className="hazard h-1.5 shrink-0" />}
        <Banners health={health.data} offline={offline} error={health.error} onRetry={() => void health.refetch()} />
        <main id="main" ref={main} tabIndex={-1} className="min-w-0 flex-1 focus:outline-none lg:min-h-0 lg:overflow-auto">
          {locked ? <Locked /> : <Outlet />}
        </main>
      </div>

      <StatusBar health={health.data} offline={offline} locked={locked} />
      <CommandPalette open={palette} onClose={() => setPalette(false)} />
    </div>
  );
}

/** A well inside a cell. */
function Mark() {
  return (
    <span aria-hidden className="grid size-6 place-items-center rounded-sm border-2 border-bone">
      <span className="size-2 rounded-full bg-bone" />
    </span>
  );
}

function Locked() {
  return (
    <div className="max-w-xl p-4">
      <h1>Open Proofcell with the link it printed when it started.</h1>
      <p className="mt-2 text-ink-2">This window is not signed in. The link is new at every start.</p>
      {import.meta.env.DEV && (
        <p className="mt-2 text-sm text-ink-3">
          Development: restart the UI with <code className="font-mono">PROOFCELL_TOKEN</code> set to the token in that
          link.
        </p>
      )}
    </div>
  );
}

function NavLinks() {
  return (
    <>
      {NAV.map(({ to, label, icon: IconFor }) => (
        <Link
          key={to}
          to={to}
          activeOptions={{ exact: to === "/", includeSearch: false }}
          className="flex items-center justify-center gap-1.5 whitespace-nowrap border-b-2 border-transparent px-3 py-2 text-sm font-medium text-ink-3 hover:text-ink aria-[current=page]:border-bone aria-[current=page]:text-ink focus-visible:-outline-offset-2 lg:flex-col lg:gap-1 lg:border-b-0 lg:border-l-2 lg:px-1 lg:text-xs lg:aria-[current=page]:bg-raised"
        >
          <IconFor aria-hidden className="hidden size-5 lg:block" />
          {label}
        </Link>
      ))}
    </>
  );
}

function StatusBar({ health, offline, locked }: { health: Health | undefined; offline: boolean; locked: boolean }) {
  return (
    <footer
      aria-label="Status"
      className="sticky bottom-0 z-20 flex min-h-7 items-center gap-x-4 overflow-hidden border-t border-line bg-surface px-3 text-xs whitespace-nowrap text-ink-3 lg:static lg:col-span-2 lg:row-start-2"
    >
      <DockerState health={health} offline={offline} locked={locked} />
      {!offline && !locked && health && <RunningNow />}
      {health && !offline && <span className="ml-auto hidden sm:inline">Proofcell {health.version}</span>}
    </footer>
  );
}

/** The runs that are going on, so a test started elsewhere is never out of sight. */
function RunningNow() {
  const sessions = useQuery({ ...sessionsQuery(), refetchInterval: 4000 });
  const running = (sessions.data ?? []).filter((s) => !isFinal(s.status));
  const [first] = running;
  if (!first) return <span className="hidden sm:inline">Nothing running</span>;
  return (
    <span className="flex min-w-0 items-center gap-2 text-running">
      <span aria-hidden className="running-dot size-2 shrink-0 rounded-full bg-running" />
      <Link to="/runs/$sessionId" params={{ sessionId: first.id }} className="flex min-h-6 min-w-0 items-center gap-1.5 underline-offset-2 hover:underline">
        <span className="shrink-0">{STATUS_LABEL[first.status]}</span>
        <span className="min-w-0 truncate font-mono">{first.endpoint_id}</span>
      </Link>
      {running.length > 1 && (
        <Link to="/history" className="flex min-h-6 shrink-0 items-center underline underline-offset-2">
          and {plural(running.length - 1, "other run")}
        </Link>
      )}
    </span>
  );
}

function DockerState({ health, offline, locked }: { health: Health | undefined; offline: boolean; locked: boolean }) {
  const [label, bad] = offline
    ? ["Server offline", true]
    : locked
      ? ["Not signed in", true]
      : !health
        ? ["Checking the server", false]
        : health.docker
          ? [`Docker ${health.docker_version ?? "running"}`, false]
          : ["Docker not running", true];
  return (
    <span className={cx("flex shrink-0 items-center gap-1.5", bad && "text-danger")}>
      {bad ? (
        <WarningDiamondIcon aria-hidden className="size-3.5" />
      ) : (
        <span aria-hidden className={cx("size-2 rounded-full", health ? "bg-pass" : "bg-edge")} />
      )}
      {label}
    </span>
  );
}

function KillSwitch({ health, offline, className }: { health: Health | undefined; offline: boolean; className?: string }) {
  const [asking, setAsking] = useState(false);
  const kill = useKillSwitch();
  const engaged = health?.kill_switch ?? false;
  const close = () => {
    setAsking(false);
    kill.reset();
  };

  return (
    <>
      <button
        type="button"
        className={cx("btn", engaged ? "btn-danger-solid" : "btn-danger", className)}
        disabled={!health || offline}
        onClick={() => setAsking(true)}
      >
        <PowerIcon aria-hidden weight="bold" className="size-4 shrink-0" />
        {engaged ? (
          <>
            <span className="hidden sm:inline">Kill switch engaged</span>
            <span className="sm:hidden">Engaged</span>
          </>
        ) : (
          "Kill switch"
        )}
      </button>
      <Dialog open={asking} onClose={close} title={engaged ? "Release the kill switch?" : "Engage the kill switch?"}>
        {engaged ? (
          <p className="text-ink-2">New test runs and replays will be allowed again. Stopped runs do not restart.</p>
        ) : (
          <ul className="list-disc space-y-1 pl-5 text-ink-2">
            <li>Every running test is stopped.</li>
            <li>Their sandbox containers and networks are destroyed.</li>
            <li>No new run or replay can start until you release it, even after a restart.</li>
          </ul>
        )}
        {kill.isError && <ErrorNote error={kill.error} className="mt-3" />}
        <div className="mt-4 flex justify-end gap-2">
          <button type="button" className="btn" onClick={close}>
            Cancel
          </button>
          <button
            type="button"
            className={cx("btn", engaged ? "btn-primary" : "btn-danger-solid")}
            disabled={kill.isPending}
            onClick={() => kill.mutate(!engaged, { onSuccess: close })}
          >
            {engaged ? "Release kill switch" : "Engage kill switch"}
          </button>
        </div>
      </Dialog>
    </>
  );
}

function Banners({
  health,
  offline,
  error,
  onRetry,
}: {
  health: Health | undefined;
  offline: boolean;
  error: unknown;
  onRetry: () => void;
}) {
  return (
    <div role="status" className="shrink-0">
      {health?.mock && (
        <p className="hatch border-b border-medium/50 px-4 py-1 text-xs font-semibold text-medium">
          Mock data. This is the development mock server; nothing shown here was tested.
        </p>
      )}
      {offline && <ErrorNote error={error} onRetry={onRetry} className="m-3" />}
      {!offline && health?.kill_switch && (
        <p className="border-b border-danger bg-danger/15 px-4 py-1.5 text-sm">
          <strong className="font-semibold text-danger">Kill switch engaged.</strong> Nothing can run until you release it.
        </p>
      )}
      {!offline && health && !health.docker && (
        <p className="border-b border-high/60 bg-high/10 px-4 py-1.5 text-sm">
          <strong className="font-semibold text-high">Docker is not running.</strong> You can import and read projects and run source
          analysis. Start Docker for the other suites.
        </p>
      )}
    </div>
  );
}
