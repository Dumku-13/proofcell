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

/** The fullest rows that still fit a panel this wide, else the narrowest drawing there is. */
export function fitLayout(graph: DependencyGraph, width: number) {
  const most = perRowFor(width);
  let narrowest = { ...layoutGraph(graph, most), perRow: most };
  for (let perRow = most; perRow >= 2; perRow -= 1) {
    const layout = { ...layoutGraph(graph, perRow), perRow };
    if (layout.width * MIN_ZOOM + 2 * MAP_MARGIN <= width) return layout;
    if (layout.width < narrowest.width) narrowest = layout;
  }
  return narrowest;
}

const ORDER = { missing: 0, mocked: 1, real: 2 } as const;

/** Problems first: what is missing, then what is faked. */
export const byStatus = (a: GraphNode, b: GraphNode) =>
  ORDER[a.status] - ORDER[b.status] || a.kind.localeCompare(b.kind) || a.label.localeCompare(b.label);
