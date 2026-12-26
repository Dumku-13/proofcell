import { useQueries, useQuery } from "@tanstack/react-query";
import { useNavigate, useRouterState, type NavigateOptions } from "@tanstack/react-router";
import { useState, type KeyboardEvent } from "react";
import { endpointsQuery, projectsQuery } from "../api/queries";
import { cx, Dialog } from "../components/ui";

type Command = { label: string; kind: string; where?: string; go: NavigateOptions };

/** Ctrl+K: every screen, project and endpoint, by name. The open project comes first. */
export function CommandPalette({ open, onClose }: { open: boolean; onClose: () => void }) {
  return (
    <Dialog open={open} onClose={onClose} title="Jump to">
      <PaletteBody onClose={onClose} />
    </Dialog>
  );
}

function PaletteBody({ onClose }: { onClose: () => void }) {
  const navigate = useNavigate();
  const [query, setQuery] = useState("");
  const [at, setAt] = useState(0);
  const currentId = useRouterState({
    select: (s) => s.matches.map((m) => (m.params as { projectId?: string }).projectId).find(Boolean),
  });
  const projects = useQuery(projectsQuery);
  const ordered = [...(projects.data ?? [])].sort((a, b) => Number(b.id === currentId) - Number(a.id === currentId));
  // Only fetched while the palette is open, and cached with the project screens.
  const endpoints = useQueries({ queries: ordered.map((p) => endpointsQuery(p.id)) });

  const commands: Command[] = [
    { label: "Overview", kind: "Screen", go: { to: "/" } },
    { label: "Import a project", kind: "Screen", go: { to: "/import" } },
    { label: "Projects", kind: "Screen", go: { to: "/projects" } },
    { label: "Findings", kind: "Screen", go: { to: "/findings" } },
    { label: "History", kind: "Screen", go: { to: "/history" } },
    { label: "Audit log", kind: "Screen", go: { to: "/audit" } },
    ...(projects.data ?? []).map((p): Command => ({
      label: p.name,
      kind: "Project",
      go: { to: "/projects/$projectId", params: { projectId: p.id } },
    })),
    ...ordered.flatMap((p, i) =>
      (endpoints[i]?.data ?? []).map((e): Command => ({
        label: e.id,
        kind: "Endpoint",
        where: p.name,
        go: { to: "/projects/$projectId/endpoint", params: { projectId: p.id }, search: { id: e.id } },
      })),
    ),
  ];
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const shown = commands.filter((c) => words.every((w) => `${c.label} ${c.kind} ${c.where ?? ""}`.toLowerCase().includes(w))).slice(0, 50);
  const active = Math.min(at, shown.length - 1);

  const run = (command: Command | undefined) => {
    if (!command) return;
    onClose();
    void navigate(command.go);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const next = (active + (event.key === "ArrowDown" ? 1 : -1) + shown.length) % Math.max(shown.length, 1);
      setAt(next);
      document.getElementById(`cmd-${next}`)?.scrollIntoView({ block: "nearest" });
    } else if (event.key === "Enter") {
      event.preventDefault();
      run(shown[active]);
    }
  };

  return (
    <>
      <input
        autoFocus
        className="input"
        role="combobox"
        aria-expanded={shown.length > 0}
        aria-controls={shown.length ? "command-list" : undefined}
        aria-activedescendant={shown.length ? `cmd-${active}` : undefined}
        aria-label="Screen, project or endpoint"
        placeholder="Screen, project or endpoint"
        value={query}
        onChange={(e) => {
          setQuery(e.target.value);
          setAt(0);
        }}
        onKeyDown={onKeyDown}
      />
      {!shown.length && (
        <p role="status" className="mt-2 px-2 py-3 text-sm text-ink-3">
          Nothing matches.
        </p>
      )}
      {shown.length > 0 && (
      <ul id="command-list" role="listbox" aria-label="Results" className="mt-2 max-h-80 overflow-y-auto">
        {shown.map((command, i) => (
          <li
            key={`${command.kind}-${command.where ?? ""}-${command.label}`}
            id={`cmd-${i}`}
            role="option"
            aria-selected={i === active}
            onMouseMove={() => setAt(i)}
            onClick={() => run(command)}
            className={cx("flex cursor-pointer justify-between gap-3 rounded-sm px-2 py-1.5 text-sm", i === active && "bg-raised")}
          >
            <span className={cx("min-w-0 truncate", command.kind === "Endpoint" && "font-mono")}>{command.label}</span>
            <span className="shrink-0 text-ink-3">{command.where ?? command.kind}</span>
          </li>
        ))}
      </ul>
      )}
    </>
  );
}
