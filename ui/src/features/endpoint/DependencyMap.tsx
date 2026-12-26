import {
  Background,
  BaseEdge,
  Controls,
  Handle,
  MarkerType,
  Position,
  ReactFlow,
  type Edge,
  type EdgeProps,
  type Node,
  type NodeProps,
  type ReactFlowInstance,
} from "@xyflow/react";
import { CaretDownIcon, CaretRightIcon, FolderSimpleIcon } from "@phosphor-icons/react";
import "@xyflow/react/dist/base.css";
import { createContext, Fragment, useCallback, useContext, useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import type { DependencyGraph, GraphNode, NodeStatus } from "../../api/types";
import { cx, NODE_STATUS, NodeStatusTag, Prose } from "../../components/ui";
import { reveal } from "../../lib/text";
import {
  bigFolders,
  byStatus,
  collapseFolders,
  fitLayout,
  MAP_MARGIN,
  MIN_ZOOM,
  NODE_HEIGHT,
  NODE_WIDTH,
  shortPath,
  startupOnly,
  unsureFolder,
  without,
  THROUGH,
  topView,
  trace,
  type Folder,
  type Point,
  type Traced,
} from "../../lib/graph";
import { plural } from "../../lib/format";
import { useMediaQuery } from "../../lib/useMediaQuery";

type MapNode = Node<{ node: GraphNode; folder: Folder | undefined; near: boolean }, "dependency">;
type RoutedFlowEdge = Edge<{ points: Point[] }, "routed">;

const KIND: Record<GraphNode["kind"], string> = {
  endpoint: "endpoint",
  file: "file",
  package: "package",
  env: "env variable",
  database: "database",
  service: "service",
};

/** Which registry's packages these are: "npm package" or "PyPI package". */
const Packages = createContext("npm");

const kindLabel = (kind: GraphNode["kind"], registry: string) => (kind === "package" ? `${registry} package` : KIND[kind]);

/** How many characters of a label fit a box, with and without the folder sign. */
const FITS = { folder: 16, other: 18 };

const counted = (folder: Folder) => {
  const mocked = folder.members.filter((n) => n.status === "mocked").length;
  const maybe = folder.members.filter((n) => n.use_uncertain).length;
  if (folder.of === "folder") {
    if (!maybe) return `${plural(folder.members.length, "folder")} read`;
    return maybe === folder.members.length ? `${plural(maybe, "folder")}, may be used` : `${maybe} of ${folder.members.length} may be used`;
  }
  return `${plural(folder.members.length, "file")}${mocked ? `, ${mocked} mocked` : ""}${maybe ? `, ${maybe} may be used` : ""}`;
};

function DependencyNode({ data, selected }: NodeProps<MapNode>) {
  const { node, folder, near } = data;
  const registry = useContext(Packages);
  const style = NODE_STATUS[node.status];
  return (
    <div
      title={node.label}
      style={{ width: NODE_WIDTH, height: NODE_HEIGHT }}
      className={cx(
        "flex flex-col justify-center rounded-sm bg-surface px-2",
        folder ? "cursor-pointer border-4 border-double" : "border-2",
        // Dashed: whether the endpoint uses it is not settled.
        node.use_uncertain && "border-dashed",
        style.border,
        selected ? "outline outline-2 outline-focus" : near && "outline outline-1 outline-focus",
      )}
    >
      <Handle type="target" position={Position.Top} className="opacity-0" />
      <span className="flex items-center gap-1 font-mono text-sm font-medium text-ink">
        {folder && <FolderSimpleIcon aria-hidden weight="fill" className="size-3.5 shrink-0 text-ink-3" />}
        <span className="truncate">{shortPath(node.label, folder ? FITS.folder : FITS.other)}</span>
      </span>
      <span className="truncate text-xs leading-4 text-ink-3">
        {folder ? (
          counted(folder)
        ) : node.use_uncertain ? (
          <>
            {/* Room for one of the two only: what it is, or that it is not as in your source. */}
            {node.status === "real" ? KIND[node.kind] : <span className={style.text}>{style.label.toLowerCase()}</span>}, may be used
          </>
        ) : node.used_by_endpoint === false ? (
          // Shorter wording, so that it fits the box.
          <>
            <span className={style.text}>{style.label.toLowerCase()}</span> {KIND[node.kind]}, at start
          </>
        ) : (
          <>
            {kindLabel(node.kind, registry)}
            {node.kind !== "endpoint" && <span className={style.text}>, {style.label.toLowerCase()}</span>}
          </>
        )}
      </span>
      <Handle type="source" position={Position.Bottom} className="opacity-0" />
    </div>
  );
}

function RoutedEdge({ id, data, markerEnd, style }: EdgeProps<RoutedFlowEdge>) {
  const path = (data?.points ?? []).map((p, i) => `${i ? "L" : "M"}${p.x},${p.y}`).join(" ");
  return <BaseEdge id={id} path={path} {...(markerEnd ? { markerEnd } : {})} {...(style ? { style } : {})} />;
}

const MAYBE = "May be used (dashed on the map): within reach of the endpoint's code, though no use of it was found.";

/** Room around the drawing, so no box sits against the panel edge. */
const FIT = { padding: `${MAP_MARGIN}px`, minZoom: MIN_ZOOM, maxZoom: 1 } as const;

const nodeTypes = { dependency: DependencyNode };
const edgeTypes = { routed: RoutedEdge };

type Folding = { folders: Folder[]; open: ReadonlySet<string>; onToggle: (id: string) => void };

/**
 * The map and the table of one graph, with the same things shown in both: what the
 * app only loads to start is left out until asked for, and big folders are closed.
 */
export function DependencyView({
  graph,
  packages = "npm",
  map,
  selected,
  onSelect,
}: {
  graph: DependencyGraph;
  packages?: string;
  map?: boolean;
  selected?: string | null;
  onSelect?: (node: GraphNode) => void;
}) {
  const [all, setAll] = useState(false);
  const [maybe, setMaybe] = useState(false);
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const hidden = graph.nodes.filter(startupOnly).length;
  const unsureFolders = graph.nodes.filter(unsureFolder).length;
  const shown = useMemo(() => without(graph, (n) => (!all && startupOnly(n)) || (!maybe && unsureFolder(n))), [graph, all, maybe]);
  const folders = useMemo(() => bigFolders(shown), [shown]);
  const drawn = useMemo(() => collapseFolders(shown, folders, open), [shown, folders, open]);
  // Set on the endpoint only when what it uses could not be told apart.
  const unsure = graph.nodes.find((n) => n.kind === "endpoint")?.note;
  const folding: Folding = {
    folders,
    open,
    onToggle: (id) => {
      const next = new Set(open);
      if (!next.delete(id)) next.add(id);
      setOpen(next);
    },
  };

  return (
    <Packages.Provider value={packages}>
      {(hidden > 0 || unsureFolders > 0 || unsure) && (
        <div className="border-b border-line px-3 py-2 text-sm">
          {(hidden > 0 || unsureFolders > 0) && (
            <div className="flex flex-wrap gap-x-6 gap-y-1">
              {hidden > 0 && (
                <Switch checked={all} onChange={setAll}>
                  Show what the app only loads to start (<span className="tabular-nums">{hidden}</span>)
                </Switch>
              )}
              {/* The count stays in view either way: what is left out is never silently gone. */}
              {unsureFolders > 0 && (
                <Switch checked={maybe} onChange={setMaybe}>
                  Show <span className="tabular-nums">{plural(unsureFolders, "folder")}</span> the endpoint may use
                </Switch>
              )}
            </div>
          )}
          {unsure && <p className="text-ink-2 first-letter:uppercase">{reveal(unsure)}</p>}
        </div>
      )}
      {graph.nodes.some((n) => n.use_uncertain) && <p className="border-b border-line px-3 py-2 text-xs text-ink-3 min-[700px]:hidden">{MAYBE}</p>}
      {map && <DependencyMap graph={drawn} {...folding} selected={selected ?? null} onSelect={onSelect} />}
      <DependencyTable graph={shown} {...folding} selected={selected ?? null} onSelect={onSelect} />
    </Packages.Provider>
  );
}

function Switch({ checked, onChange, children }: { checked: boolean; onChange: (checked: boolean) => void; children: ReactNode }) {
  return (
    <label className="flex min-h-6 cursor-pointer items-start gap-2">
      <input type="checkbox" className="mt-0.5 size-4 shrink-0 accent-[var(--color-ink)]" checked={checked} onChange={() => onChange(!checked)} />
      <span>{children}</span>
    </label>
  );
}

function DependencyMap({
  graph,
  folders,
  open,
  onToggle,
  selected,
  onSelect,
}: Folding & {
  graph: DependencyGraph;
  selected: string | null;
  onSelect: ((node: GraphNode) => void) | undefined;
}) {
  const registry = useContext(Packages);
  const [panel, setPanel] = useState(0);
  const refit = useRef<() => void>(undefined);
  const measure = useCallback((box: HTMLDivElement | null) => {
    if (!box) return;
    let frameId = 0;
    // Nothing is resized inside the callback itself, or the browser reports a "ResizeObserver loop".
    const observer = new ResizeObserver(() => {
      cancelAnimationFrame(frameId);
      frameId = requestAnimationFrame(() => {
        setPanel(box.clientWidth);
        // After the canvas has taken the new size (a scrollbar appearing is enough to change it).
        frameId = requestAnimationFrame(() => refit.current?.());
      });
    });
    observer.observe(box);
    return () => {
      cancelAnimationFrame(frameId);
      observer.disconnect();
    };
  }, []);
  const layout = useMemo(() => fitLayout(graph, panel), [graph, panel]);
  const { nodes, edges, height, perRow } = layout;
  const canvas = useRef<HTMLDivElement>(null);
  const frame = (instance: ReactFlowInstance<MapNode, RoutedFlowEdge>) => {
    const box = canvas.current;
    const top = box && topView(layout, { width: box.clientWidth, height: box.clientHeight });
    void (top ? instance.setViewport(top) : instance.fitView(FIT));
  };
  // Pointed at wins over focused, and either over the selected box.
  const [pointed, setPointed] = useState<Traced | null>(null);
  const [focused, setFocused] = useState<string | null>(null);
  // A folder that was opened takes its box away without saying so: what has no line left to follow is passed over.
  const at = [pointed, focused ? { node: focused } : null, selected ? { node: selected } : null].find((c) => c && trace(edges, c).near.size) ?? null;
  const { lit, near } = trace(edges, at);
  // On a phone the drawing is unreadable; the table below says the same.
  const wide = useMediaQuery("(min-width: 700px)");
  const flowNodes: MapNode[] = nodes.map(({ node, x, y }) => ({
    id: node.id,
    type: "dependency",
    position: { x, y },
    data: { node, folder: folders.find((f) => f.id === node.id), near: near.has(node.id) },
    selected: node.id === selected,
    ariaLabel: `${node.label}, ${kindLabel(node.kind, registry)}, ${NODE_STATUS[node.status].label}${node.use_uncertain ? ", may be used" : ""}`,
    width: NODE_WIDTH,
    height: NODE_HEIGHT,
  }));
  // Lines share gaps, so those being followed are drawn over the others.
  const flowEdges: RoutedFlowEdge[] = [...edges].sort((a, b) => Number(lit(a)) - Number(lit(b))).map((edge) => ({
    id: `${edge.from}>${edge.to}:${edge.kind}`,
    source: edge.from,
    target: edge.to,
    type: "routed" as const,
    data: { points: edge.points },
    markerEnd: { type: MarkerType.ArrowClosed, color: lit(edge) ? "var(--color-focus)" : "var(--color-edge)" },
    style: {
      ...(edge.kind === THROUGH ? { strokeDasharray: "4 4" } : {}),
      ...(lit(edge) ? { stroke: "var(--color-focus)", strokeWidth: 2 } : near.size ? { opacity: 0.2 } : {}),
    },
    ariaLabel: edge.kind,
  }));
  const legend: NodeStatus[] = ["real", "mocked", "missing"];

  const opened = folders.filter((f) => open.has(f.id));

  /** What a click on a box does. */
  const activate = (id: string) => {
    if (folders.some((f) => f.id === id)) {
      onToggle(id);
      return;
    }
    const found = nodes.find((n) => n.node.id === id);
    if (found) onSelect?.(found.node);
  };
  // Opening or closing a folder takes away what had the keyboard: this is where it goes next.
  const focusNext = useRef<string | null>(null);
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const next = focusNext.current;
    if (!next) return;
    // The map draws its boxes a frame or two after it is mounted again.
    let tries = 20;
    let frameId = requestAnimationFrame(function find() {
      const target = root.current?.querySelector<HTMLElement>(next);
      // A box that is still hidden refuses the focus.
      target?.focus();
      if (target && document.activeElement === target) focusNext.current = null;
      else if (tries-- > 0) frameId = requestAnimationFrame(find);
    });
    return () => cancelAnimationFrame(frameId);
  }, [open]);
  // The map's own handling of Enter and Space only marks a box, which does nothing here.
  const press = (event: KeyboardEvent<HTMLElement>) => {
    const box = event.target as HTMLElement;
    if ((event.key !== "Enter" && event.key !== " ") || !box.classList.contains("react-flow__node")) return;
    const id = box.getAttribute("data-id");
    if (!id) return;
    event.preventDefault();
    const folder = folders.find((f) => f.id === id);
    if (folder) focusNext.current = `[data-close="${CSS.escape(id)}"]`;
    activate(id);
  };
  const close = (id: string) => {
    focusNext.current = `.react-flow__node[data-id="${CSS.escape(id)}"]`;
    onToggle(id);
  };

  return (
    <div ref={root}>
      {wide && opened.length > 0 && (
        <div className="flex flex-wrap items-center gap-2 border-b border-line px-3 py-2 text-xs">
          <span className="text-ink-3">Open folders</span>
          {opened.map((folder) => (
            <button key={folder.id} type="button" data-close={folder.id} className="btn font-mono text-xs" onClick={() => close(folder.id)}>
              Close {folder.label}
            </button>
          ))}
        </div>
      )}
      {wide && (
      <div
        ref={canvas}
        onFocus={(e) => setFocused((e.target as HTMLElement).closest(".react-flow__node")?.getAttribute("data-id") ?? null)}
        onBlur={() => setFocused(null)}
        onKeyDownCapture={press}
      >
      {/* No taller than what is in view below the header, so the top levels need no scrolling. */}
      <div ref={measure} className="border-b border-line" style={{ height: `min(${Math.max(height + 80, 240)}px, 680px, max(24rem, 100dvh - 18rem))` }}>
        <ReactFlow
          key={`${perRow}:${graph.nodes.map((n) => n.id).join("|")}`}
          nodes={flowNodes}
          edges={flowEdges}
          nodeTypes={nodeTypes}
          edgeTypes={edgeTypes}
          onNodeClick={(_, node) => activate(node.id)}
          onNodeMouseEnter={(_, node) => setPointed({ node: node.id })}
          onNodeMouseLeave={() => setPointed(null)}
          onEdgeMouseEnter={(_, edge) => setPointed({ from: edge.source, to: edge.target })}
          onEdgeMouseLeave={() => setPointed(null)}
          onInit={(instance) => {
            refit.current = () => frame(instance);
            frame(instance);
          }}
          minZoom={0.3}
          nodesDraggable={false}
          nodesConnectable={false}
          deleteKeyCode={null}
          preventScrolling={false}
          zoomOnScroll={false}
          // A line does nothing: it is no stop for the Tab key.
          edgesFocusable={false}
          ariaLabelConfig={{ "node.a11yDescription.default": onSelect ? "Press Enter or Space to open it." : "Press Enter or Space to open a folder." }}
        >
          <Background gap={20} color="var(--color-line)" />
          <Controls showInteractive={false} />
        </ReactFlow>
      </div>
      </div>
      )}
      <ul className="flex flex-wrap gap-x-5 gap-y-1 px-3 py-2 text-xs text-ink-3">
        {legend.map((status) => (
          <li key={status} className="flex items-center gap-1.5">
            <NodeStatusTag status={status} />
            {NODE_STATUS[status].means}
          </li>
        ))}
        {wide && edges.length > 1 && <li>Point at a box or a line to follow it.</li>}
        {wide && edges.some((e) => e.kind === THROUGH) && <li>A dashed line passes through something that is not shown.</li>}
        {wide && graph.nodes.some((n) => n.use_uncertain) && <li>{MAYBE}</li>}
      </ul>
    </div>
  );
}

/** The same facts as the drawing, problems first, readable by keyboard and on a phone. */
function DependencyTable({
  graph,
  folders,
  open,
  onToggle,
  selected,
  onSelect,
}: Folding & {
  graph: DependencyGraph;
  selected: string | null;
  onSelect: ((node: GraphNode) => void) | undefined;
}) {
  const registry = useContext(Packages);
  const grouped = new Set(folders.flatMap((f) => f.members.map((n) => n.id)));
  // A folder sorts where its worst file would.
  const rows = [
    ...graph.nodes.filter((n) => n.kind !== "endpoint" && !grouped.has(n.id)).map((node) => ({ node, folder: undefined })),
    ...folders.map((folder) => ({ node: { ...folder, kind: "file" as const, file: null, note: null }, folder })),
  ].sort((a, b) => byStatus(a.node, b.node));

  const row = (node: GraphNode, inside = false) => (
    <tr key={node.id} className={cx(selected === node.id && "bg-raised")}>
      <td className={cx(inside && "!pl-8")}>
        {onSelect ? (
          <button type="button" className="link link-target cursor-pointer text-left font-mono text-xs [overflow-wrap:anywhere]" onClick={() => onSelect(node)}>
            {node.label}
          </button>
        ) : (
          <span className="block font-mono text-xs [overflow-wrap:anywhere]">{node.label}</span>
        )}
        <span className="block text-xs text-ink-3">
          {kindLabel(node.kind, registry)}
          {node.used_by_endpoint === false && ", loaded at start"}
          {node.use_uncertain && ", may be used"}
        </span>
        <span className="block text-xs text-ink-2 sm:hidden">{node.note && <Prose text={node.note} />}</span>
      </td>
      <td>
        <NodeStatusTag status={node.status} />
      </td>
      <td className="hidden text-ink-2 sm:table-cell"><Prose text={node.note ?? "-"} /></td>
    </tr>
  );

  return (
    <div className="overflow-x-auto border-t border-line">
      <table className="data">
        <thead>
          <tr>
            <th scope="col">Dependency</th>
            <th scope="col">In the sandbox</th>
            <th scope="col" className="hidden sm:table-cell">
              Why
            </th>
          </tr>
        </thead>
        <tbody>
          {rows.map(({ node, folder }) => {
            if (!folder) return row(node);
            const expanded = open.has(folder.id);
            const Caret = expanded ? CaretDownIcon : CaretRightIcon;
            return (
              <Fragment key={folder.id}>
                <tr>
                  <td>
                    <button
                      type="button"
                      aria-expanded={expanded}
                      className="flex min-h-6 cursor-pointer items-center gap-1.5 text-left font-mono text-xs font-medium [overflow-wrap:anywhere]"
                      onClick={() => onToggle(folder.id)}
                    >
                      <Caret aria-hidden className="size-3.5 shrink-0" />
                      {folder.label}
                    </button>
                    <span className="block text-xs text-ink-3">
                      {folder.of === "folder" ? `${plural(folder.members.length, "folder")} read at run time` : `folder, ${plural(folder.members.length, "file")}`}
                      {folder.members.some((n) => n.use_uncertain) && `, ${folder.members.filter((n) => n.use_uncertain).length} may be used`}
                    </span>
                  </td>
                  <td>
                    {(["missing", "mocked", "real"] as const).map((status) => {
                      const count = folder.members.filter((n) => n.status === status).length;
                      return (
                        count > 0 && (
                          <span key={status} className="mr-3 inline-flex items-center gap-1 whitespace-nowrap">
                            <NodeStatusTag status={status} />
                            <span className="text-xs tabular-nums text-ink-3">{count}</span>
                          </span>
                        )
                      );
                    })}
                  </td>
                  <td className="hidden text-ink-3 sm:table-cell">-</td>
                </tr>
                {expanded && folder.members.map((member) => row(member, true))}
              </Fragment>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
