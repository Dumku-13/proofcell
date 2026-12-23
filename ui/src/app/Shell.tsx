import { useQuery } from "@tanstack/react-query";
import { Link, Outlet, useRouterState } from "@tanstack/react-router";
import {
  ClockCounterClockwiseIcon,
  FolderSimpleIcon,
  GaugeIcon,
  ListChecksIcon,
  MagnifyingGlassIcon,
  PowerIcon,
  ScrollIcon,
  WarningDiamondIcon,
  type Icon,
} from "@phosphor-icons/react";
import { useEffect, useRef, useState } from "react";
import { ApiError } from "../api/client";
import { healthQuery, useKillSwitch } from "../api/queries";
import type { Health } from "../api/types";
import { cx, Dialog, ErrorNote } from "../components/ui";
import { CommandPalette } from "./CommandPalette";

const NAV: { to: "/" | "/projects" | "/findings" | "/history" | "/audit"; label: string; icon: Icon }[] = [
  { to: "/", label: "Overview", icon: GaugeIcon },
  { to: "/projects", label: "Projects", icon: FolderSimpleIcon },
  { to: "/findings", label: "Findings", icon: ListChecksIcon },
  { to: "/history", label: "History", icon: ClockCounterClockwiseIcon },
  { to: "/audit", label: "Audit log", icon: ScrollIcon },
];

export function Shell() {
  const health = useQuery(healthQuery);
  // 401: the server is up, but this browser did not come in through the start link.
  const locked = health.error instanceof ApiError && health.error.status === 401;
  const offline = health.isError && !locked;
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

  return (
    <div className="flex min-h-dvh flex-col">
      <a href="#main" className="btn btn-primary fixed left-2 top-2 z-50 -translate-y-20 focus:translate-y-0">
        Skip to content
      </a>
      <header className="sticky top-0 z-30 border-b border-line bg-bg">
        {health.data?.kill_switch && <div aria-hidden className="hazard h-1.5" />}
        <div className="flex h-12 items-center gap-2 px-3 sm:gap-3 sm:px-4">
          <Link to="/" className="flex min-h-8 items-center gap-2 font-semibold tracking-tight">
            <span aria-hidden className="grid size-5 place-items-center rounded-sm border-2 border-ink">
              <span className="size-1.5 bg-ink" />
            </span>
            Proofcell
          </Link>
          <div className="ml-auto flex items-center gap-2 sm:gap-3">
            <button type="button" className="btn btn-quiet" onClick={() => setPalette(true)}>
              <MagnifyingGlassIcon aria-hidden />
              <span className="sr-only sm:not-sr-only">Jump to</span>
              <span aria-hidden className="kbd hidden sm:inline-block">
                Ctrl K
              </span>
            </button>
            <DockerState health={health.data} offline={offline} locked={locked} />
            <KillSwitch health={health.data} offline={offline} />
          </div>
        </div>
        <nav aria-label="Main" className="flex overflow-x-auto border-t border-line px-1 lg:hidden">
          <NavLinks />
        </nav>
      </header>

      <Banners health={health.data} offline={offline} error={health.error} onRetry={() => void health.refetch()} />

      <div className="flex min-h-0 flex-1">
        {/* The column stretches to the page; only the links stick. A fixed height here would add the banners to it. */}
        <div className="hidden w-44 shrink-0 border-r border-line lg:block">
          <nav aria-label="Main" className="sticky top-[3.0625rem] flex flex-col gap-0.5 p-2">
            <NavLinks />
            {health.data && <p className="mt-3 px-2.5 text-xs text-ink-3">Version {health.data.version}</p>}
          </nav>
        </div>
        <main id="main" ref={main} tabIndex={-1} className="min-w-0 flex-1 focus:outline-none">
          {locked ? <Locked /> : <Outlet />}
        </main>
      </div>
      <CommandPalette open={palette} onClose={() => setPalette(false)} />
    </div>
  );
}

function Locked() {
  return (
    <div className="max-w-xl p-4">
      <h1 className="text-xl font-semibold">Open Proofcell with the link it printed when it started.</h1>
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
          className="flex items-center gap-2 whitespace-nowrap rounded-md px-2.5 py-2 text-sm font-medium text-ink-3 hover:text-ink aria-[current=page]:bg-raised aria-[current=page]:text-ink lg:py-1.5"
        >
          <IconFor aria-hidden className="hidden size-4 lg:block" />
          {label}
        </Link>
      ))}
    </>
  );
}

function DockerState({ health, offline, locked }: { health: Health | undefined; offline: boolean; locked: boolean }) {
  const [label, short, bad] = offline
    ? ["Server offline", "Offline", true]
    : locked
      ? ["Not signed in", "Signed out", true]
      : !health
      ? ["Checking", "...", false]
      : health.docker
        ? [`Docker ${health.docker_version ?? "running"}`, "Docker", false]
        : ["Docker not running", "No Docker", true];
  return (
    <span className={cx("flex items-center gap-1.5 whitespace-nowrap text-sm", bad ? "text-danger" : "text-ink-3")}>
      {bad ? (
        <WarningDiamondIcon aria-hidden className="size-4" />
      ) : (
        <span aria-hidden className={cx("size-2 rounded-full", health ? "bg-pass" : "bg-edge")} />
      )}
      <span className="hidden sm:inline">{label}</span>
      <span className="sm:hidden">{short}</span>
    </span>
  );
}

function KillSwitch({ health, offline }: { health: Health | undefined; offline: boolean }) {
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
        className={cx("btn", engaged ? "btn-danger-solid" : "btn-danger")}
        disabled={!health || offline}
        onClick={() => setAsking(true)}
      >
        <PowerIcon aria-hidden weight="bold" />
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
    <div role="status">
      {health?.mock && (
        <p className="hatch border-b border-medium bg-bg px-4 py-1.5 text-sm font-semibold text-medium">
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
