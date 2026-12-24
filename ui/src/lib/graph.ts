import dagre from "@dagrejs/dagre";
import type { DependencyGraph, GraphNode } from "../api/types";

export const NODE_WIDTH = 168;
export const NODE_HEIGHT = 48;

export const PER_ROW = 4;

/** How many nodes a row can hold in a drawing this wide without shrinking the text too much. */
export const perRowFor = (width: number) => Math.min(PER_ROW, Math.max(2, Math.floor(width / 195)));

/** The smallest zoom at which the labels still read, and the room kept around the drawing. */
export const MIN_ZOOM = 0.7;
export const MAP_MARGIN = 32;

export type Point = { x: number; y: number };
export type Placed = { node: GraphNode; x: number; y: number };
export type Routed = DependencyGraph["edges"][number] & { points: Point[] };

/**
 * Top down from the endpoint to everything it needs. Edges to unknown nodes are
 * dropped. A rank wider than `perRow` pushes its extra leaves one row further
 * down, and edges follow dagre's route, which goes between nodes, not behind them.
 */
export function layoutGraph(graph: DependencyGraph, perRow = PER_ROW): { nodes: Placed[]; edges: Routed[]; width: number; height: number } {
  const known = new Set(graph.nodes.map((n) => n.id));
  const edges = graph.edges.filter((e) => known.has(e.from) && known.has(e.to));
  const parents = new Set(edges.map((e) => e.from));
  const extra = new Map<string, number>();

  const run = () => {
    const g = new dagre.graphlib.Graph();
    g.setGraph({ rankdir: "TB", nodesep: 12, edgesep: 8, ranksep: 32, marginx: 8, marginy: 8 });
    g.setDefaultEdgeLabel(() => ({}));
    for (const node of graph.nodes) g.setNode(node.id, { width: NODE_WIDTH, height: NODE_HEIGHT });
    for (const edge of edges) g.setEdge(edge.from, edge.to, { minlen: 1 + (extra.get(edge.to) ?? 0) });
    dagre.layout(g);
    return g;
  };

  let g = run();
  const ranks = new Map<number, { id: string; x: number }[]>();
  for (const node of graph.nodes) {
    const { x, y } = g.node(node.id) as Point;
    ranks.set(y, [...(ranks.get(y) ?? []), { id: node.id, x }]);
  }
  for (const rank of ranks.values()) {
    if (rank.length <= perRow) continue;
    rank
      .sort((a, b) => a.x - b.x)
      .filter((n) => !parents.has(n.id))
      .forEach((n, i) => {
        const row = Math.floor((i + rank.filter((m) => parents.has(m.id)).length) / perRow);
        if (row > 0) extra.set(n.id, row);
      });
  }
  if (extra.size) g = run();

  const centre = (id: string) => g.node(id) as Point;
  const rows = [...new Set(graph.nodes.map((n) => centre(n.id).y))];

  const size = g.graph() as { width?: number; height?: number };
  return {
    nodes: graph.nodes.map((node) => {
      const at = g.node(node.id) as Point;
      return { node, x: at.x - NODE_WIDTH / 2, y: at.y - NODE_HEIGHT / 2 };
    }),
    edges: edges.map((edge) => ({
      ...edge,
      points: route(centre(edge.from), centre(edge.to), (g.edge(edge.from, edge.to) as { points: Point[] }).points, rows),
    })),
    width: size.width ?? 0,
    height: size.height ?? 0,
  };
}

/**
 * Leaves the source downwards and enters the target from above. A row in between
 * is crossed straight, in the slot dagre kept free for it, so no line runs
 * sideways behind a node.
 */
function route(from: Point, to: Point, via: Point[], rows: number[]): Point[] {
  const half = NODE_HEIGHT / 2;
  const stub = 10;
  // Two folders can import each other: that line runs upwards, along dagre's own route.
  if (to.y < from.y) return [{ x: from.x, y: from.y - half }, ...via.slice(1, -1), { x: to.x, y: to.y + half }];
  const between = via.slice(1, -1).flatMap((p) => {
    const row = rows.find((y) => Math.abs(y - p.y) < half);
    if (row === undefined) return [p];
    if (row <= from.y || row >= to.y) return [];
    return [
      { x: p.x, y: row - half - stub },
      { x: p.x, y: row + half + stub },
    ];
  });
  return [
    { x: from.x, y: from.y + half },
    { x: from.x, y: from.y + half + stub },
    ...between,
    { x: to.x, y: to.y - half - stub },
    { x: to.x, y: to.y - half },
  ];
}

/** What is pointed at, to follow its lines: a box, or one line. */
export type Traced = { node: string } | { from: string; to: string };

/**
 * The lines to bring forward and the boxes at their ends. Lines share the gaps
 * between boxes, so on a large map one can only be followed when the rest step
 * back. `near` is empty when there is nothing to follow, and then nothing should.
 */
export function trace(edges: { from: string; to: string }[], at: Traced | null) {
  const lit = (edge: { from: string; to: string }) =>
    at !== null && ("node" in at ? edge.from === at.node || edge.to === at.node : edge.from === at.from && edge.to === at.to);
  return { lit, near: new Set(edges.filter(lit).flatMap((edge) => [edge.from, edge.to])) };
}

/** Above this many nodes a tree drawing gets too wide to read, and a grid is drawn. */
const LARGE = 24;
const COLUMN = NODE_WIDTH + 20;
const ROW = NODE_HEIGHT + 32;
const EDGE = 16;
/** A grid takes as many columns as stay legible, without zooming out further than this. */
const GRID_ZOOM = 0.75;

/**
 * Rows of equal columns, one group of rows for each step away from the endpoint. Lines
 * run only in the gaps between rows and columns, so none passes behind a box.
 */
export function gridLayout(graph: DependencyGraph, columns: number): { nodes: Placed[]; edges: Routed[]; width: number; height: number } {
  const known = new Set(graph.nodes.map((n) => n.id));
  const edges = graph.edges.filter((e) => known.has(e.from) && known.has(e.to));
  const children = new Map<string, string[]>();
  for (const edge of edges) {
    const list = children.get(edge.from);
    if (list) list.push(edge.to);
    else children.set(edge.from, [edge.to]);
  }
  const roots = graph.nodes.filter((n) => n.kind === "endpoint").map((n) => n.id);
  const depth = new Map(roots.map((id) => [id, 0]));
  const queue = [...roots];
  for (let i = 0; i < queue.length; i += 1) {
    const id = queue[i] as string;
    for (const child of children.get(id) ?? []) {
      if (depth.has(child)) continue;
      depth.set(child, (depth.get(id) ?? 0) + 1);
      queue.push(child);
    }
  }
  const layers: GraphNode[][] = [];
  const last = Math.max(0, ...depth.values()) + 1;
  for (const node of [...graph.nodes].sort(byStatus)) (layers[depth.get(node.id) ?? last] ??= []).push(node);

  const width = columns * COLUMN - (COLUMN - NODE_WIDTH) + 2 * EDGE;
  const placed = new Map<string, Placed>();
  let row = 0;
  for (const layer of layers.filter(Boolean)) {
    for (let at = 0; at < layer.length; at += columns) {
      const line = layer.slice(at, at + columns);
      const first = Math.floor((columns - line.length) / 2);
      line.forEach((node, i) => {
        // The endpoint has its row to itself and nothing runs past it: exactly in the middle.
        const x = row === 0 && line.length === 1 ? (width - NODE_WIDTH) / 2 : EDGE + (first + i) * COLUMN;
        placed.set(node.id, { node, x, y: EDGE + row * ROW });
      });
      row += 1;
    }
  }

  const gap = (ROW - NODE_HEIGHT) / 2;
  const route = (from: Placed, to: Placed): Point[] => {
    const start = { x: from.x + NODE_WIDTH / 2, y: from.y + NODE_HEIGHT };
    const end = { x: to.x + NODE_WIDTH / 2, y: to.y };
    const below = start.y + gap;
    const above = end.y - gap;
    // Further than the next row, the line goes down (or up) the gap beside the target's column.
    const beside = end.x + (end.x < start.x ? COLUMN / 2 : -COLUMN / 2);
    const across = below === above ? [{ x: end.x, y: below }] : [{ x: beside, y: below }, { x: beside, y: above }, { x: end.x, y: above }];
    return [start, { x: start.x, y: below }, ...across, end];
  };
  return {
    nodes: graph.nodes.map((n) => placed.get(n.id) as Placed),
    edges: edges.map((edge) => ({ ...edge, points: route(placed.get(edge.from) as Placed, placed.get(edge.to) as Placed) })),
    width,
    height: row * ROW - (ROW - NODE_HEIGHT) + 2 * EDGE,
  };
}

/**
 * A tree with the fullest rows that still fit a panel this wide. A graph too large for
 * one, or with a level no tree of it can fold into the panel, is drawn as a grid.
 */
export function fitLayout(graph: DependencyGraph, width: number) {
  if (graph.nodes.length <= LARGE) {
    for (let perRow = perRowFor(width); perRow >= 2; perRow -= 1) {
      const layout = layoutGraph(graph, perRow);
      if (layout.width * MIN_ZOOM + 2 * MAP_MARGIN <= width) return { ...layout, perRow };
    }
  }
  const columns = Math.min(6, Math.max(2, Math.floor((width - 2 * MAP_MARGIN) / (COLUMN * GRID_ZOOM))));
  return { ...gridLayout(graph, columns), perRow: columns };
}

/**
 * Where to look first at a drawing that does not fit its box: its top, centred on the
 * endpoint, and no smaller than still reads. `null` when the whole of it fits.
 */
export function topView(drawing: { width: number; height: number; nodes: Placed[] }, box: { width: number; height: number }) {
  const room = { width: box.width - 2 * MAP_MARGIN, height: box.height - 2 * MAP_MARGIN };
  const zoom = Math.max(MIN_ZOOM, Math.min(1, room.width / drawing.width));
  if (drawing.width * zoom <= room.width && drawing.height * zoom <= room.height) return null;
  const root = drawing.nodes.find((n) => n.node.kind === "endpoint");
  const middle = drawing.width * zoom <= room.width || !root ? drawing.width / 2 : root.x + NODE_WIDTH / 2;
  return { x: box.width / 2 - middle * zoom, y: MAP_MARGIN, zoom };
}

const ORDER = { missing: 0, mocked: 1, real: 2 } as const;

/** Problems first: what is missing, then what is faked. */
export const byStatus = (a: GraphNode, b: GraphNode) =>
  ORDER[a.status] - ORDER[b.status] || a.kind.localeCompare(b.kind) || a.label.localeCompare(b.label);

/** A folder with more files than this is drawn as one box until it is opened. */
export const FOLDER_LIMIT = 8;

/** The kind of the line that stands for a chain through nodes that are not shown. */
export const THROUGH = "through";

/**
 * Loaded only so that the app starts. A missing one stays in view all the same: it
 * is what can stop the app from starting. A mocked one has its stand-in.
 */
export const startupOnly = (node: GraphNode) => node.used_by_endpoint === false && node.status !== "missing";

/** A folder within reach of the endpoint that no use was found of. A large app has these by the dozen; code never counts. */
export const unsureFolder = (node: GraphNode) => readFolder(node) && node.use_uncertain === true;

/** The graph without what only loads at start. */
export const withoutStartup = (graph: DependencyGraph) => without(graph, startupOnly);

/** The graph without the hidden nodes. What that cuts off is joined by a `through` line. */
export function without(graph: DependencyGraph, hidden: (node: GraphNode) => boolean): DependencyGraph {
  const nodes = graph.nodes.filter((n) => !hidden(n));
  if (nodes.length === graph.nodes.length) return graph;
  const kept = new Set(nodes.map((n) => n.id));
  const edges = graph.edges.filter((e) => kept.has(e.from) && kept.has(e.to));
  const reached = new Set(edges.map((e) => e.to));
  const parents = new Map<string, string[]>();
  for (const edge of graph.edges) {
    const list = parents.get(edge.to);
    if (list) list.push(edge.from);
    else parents.set(edge.to, [edge.from]);
  }
  for (const node of nodes) {
    if (node.kind === "endpoint" || reached.has(node.id)) continue;
    const seen = new Set([node.id]);
    let layer = [node.id];
    let found: string[] = [];
    while (layer.length && !found.length) {
      const above = layer.flatMap((id) => parents.get(id) ?? []).filter((id) => !seen.has(id));
      layer = [...new Set(above)];
      for (const id of layer) seen.add(id);
      found = layer.filter((id) => kept.has(id));
    }
    const [from] = found;
    if (from !== undefined) edges.push({ from, to: node.id, kind: THROUGH });
  }
  return { nodes, edges };
}

export type Folder = {
  id: string;
  dir: string;
  label: string;
  status: GraphNode["status"];
  members: GraphNode[];
  /** What the members are: files of one folder, or folders that are read as a whole. */
  of: "file" | "folder";
};

/** A folder the code reads at run time. The server draws it as a file node with no path of its own. */
const readFolder = (node: GraphNode) => node.kind === "file" && node.file === null && node.status === "real";

/**
 * A large app reads folder upon folder. When there are too many to draw one by one,
 * those under the same top folder are one box, named after all they have in common.
 */
function readFolders(graph: DependencyGraph): Folder[] {
  const read = graph.nodes.filter(readFolder);
  if (read.length <= FOLDER_LIMIT) return [];
  const byTop = new Map<string, GraphNode[]>();
  for (const node of read) {
    const [top = ""] = node.label.split("/");
    const list = byTop.get(top);
    if (list) list.push(node);
    else byTop.set(top, [node]);
  }
  return [...byTop.values()]
    .filter((members) => members.length > 1)
    .map((members) => {
      const paths = members.map((n) => n.label.split("/"));
      const [first = []] = paths;
      let shared = 0;
      while (shared < first.length && paths.every((p) => p[shared] === first[shared])) shared += 1;
      const dir = first.slice(0, shared).join("/");
      return { id: `folders:${dir}`, dir, label: `${dir}/`, status: "real", members: members.sort(byStatus), of: "folder" };
    });
}

/** Folders with too much in them to draw one by one. The handler's own file always stays out. */
export function bigFolders(graph: DependencyGraph): Folder[] {
  const handler = new Set(graph.edges.filter((e) => e.kind === "handles").map((e) => e.to));
  const byDir = new Map<string, GraphNode[]>();
  for (const node of graph.nodes) {
    // A file that was not found has no path, and stays on its own where it can be seen.
    if (node.kind !== "file" || node.file === null || node.status === "missing") continue;
    const dir = node.file.slice(0, Math.max(node.file.lastIndexOf("/"), 0));
    const list = byDir.get(dir);
    if (list) list.push(node);
    else byDir.set(dir, [node]);
  }
  const ofFiles = [...byDir]
    .filter(([, files]) => files.length > FOLDER_LIMIT)
    .map(([dir, files]): Folder => {
      const members = files.filter((n) => !handler.has(n.id)).sort(byStatus);
      return {
        id: `folder:${dir}`,
        dir,
        label: dir ? `${dir}/` : "top-level files",
        status: members[0]?.status ?? "real",
        members,
        of: "file",
      };
    });
  return [...ofFiles, ...readFolders(graph)];
}

/** Each folder that is not open becomes one node, and the lines to its files lead to it. */
export function collapseFolders(graph: DependencyGraph, folders: Folder[], open: ReadonlySet<string>): DependencyGraph {
  const into = new Map<string, string>();
  const boxes: GraphNode[] = [];
  for (const folder of folders) {
    if (open.has(folder.id)) continue;
    for (const member of folder.members) into.set(member.id, folder.id);
    // Dashed like its members, when there is no use of any of them to show.
    const unsure = folder.members.every((n) => n.use_uncertain);
    boxes.push({ id: folder.id, kind: "file", label: folder.label, status: folder.status, file: null, note: null, ...(unsure && { use_uncertain: true }) });
  }
  if (!boxes.length) return graph;
  const edges = new Map<string, DependencyGraph["edges"][number]>();
  for (const edge of graph.edges) {
    const from = into.get(edge.from) ?? edge.from;
    const to = into.get(edge.to) ?? edge.to;
    const key = `${from}>${to}`;
    // A direct line says more than one through hidden nodes.
    if (from !== to && (!edges.has(key) || edges.get(key)?.kind === THROUGH)) edges.set(key, { from, to, kind: edge.kind });
  }
  return { nodes: [...graph.nodes.filter((n) => !into.has(n.id)), ...boxes], edges: [...edges.values()] };
}

/**
 * A path cut to fit a box. The end is what tells one from another, so the last part
 * always shows and the middle goes first.
 */
export function shortPath(path: string, max: number): string {
  if (path.length <= max) return path;
  const slash = path.endsWith("/") ? "/" : "";
  const parts = path.slice(0, path.length - slash.length).split("/");
  const last = (parts.pop() ?? "") + slash;
  if (parts.length && last.length + 2 <= max) {
    let head = "";
    for (const part of parts) {
      if (`${head}${part}/…/${last}`.length > max) break;
      head += `${part}/`;
    }
    return `${head}…/${last}`;
  }
  if (last.length < max) return `…${last}`;
  const end = Math.ceil((max - 1) * 0.65);
  return `${last.slice(0, max - 1 - end)}…${last.slice(-end)}`;
}
