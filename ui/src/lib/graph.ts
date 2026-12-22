import dagre from "@dagrejs/dagre";
import type { DependencyGraph, GraphNode } from "../api/types";

export const NODE_WIDTH = 184;
export const NODE_HEIGHT = 48;

export const PER_ROW = 4;

export type Point = { x: number; y: number };
export type Placed = { node: GraphNode; x: number; y: number };
export type Routed = DependencyGraph["edges"][number] & { points: Point[] };

/**
 * Top down from the endpoint to everything it needs. Edges to unknown nodes are
 * dropped. A rank wider than `PER_ROW` pushes its extra leaves one row further
 * down, and edges follow dagre's route, which goes between nodes, not behind them.
 */
export function layoutGraph(graph: DependencyGraph): { nodes: Placed[]; edges: Routed[]; width: number; height: number } {
  const known = new Set(graph.nodes.map((n) => n.id));
  const edges = graph.edges.filter((e) => known.has(e.from) && known.has(e.to));
  const parents = new Set(edges.map((e) => e.from));
  const extra = new Map<string, number>();

  const run = () => {
    const g = new dagre.graphlib.Graph();
    g.setGraph({ rankdir: "TB", nodesep: 14, edgesep: 14, ranksep: 32, marginx: 8, marginy: 8 });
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
    if (rank.length <= PER_ROW) continue;
    rank
      .sort((a, b) => a.x - b.x)
      .filter((n) => !parents.has(n.id))
      .forEach((n, i) => {
        const row = Math.floor((i + rank.filter((m) => parents.has(m.id)).length) / PER_ROW);
        if (row > 0) extra.set(n.id, row);
      });
  }
  if (extra.size) g = run();

  const size = g.graph() as { width?: number; height?: number };
  return {
    nodes: graph.nodes.map((node) => {
      const at = g.node(node.id) as Point;
      return { node, x: at.x - NODE_WIDTH / 2, y: at.y - NODE_HEIGHT / 2 };
    }),
    edges: edges.map((edge) => ({ ...edge, points: (g.edge(edge.from, edge.to) as { points: Point[] }).points })),
    width: size.width ?? 0,
    height: size.height ?? 0,
  };
}

const ORDER = { missing: 0, mocked: 1, real: 2 } as const;

/** Problems first: what is missing, then what is faked. */
export const byStatus = (a: GraphNode, b: GraphNode) =>
  ORDER[a.status] - ORDER[b.status] || a.kind.localeCompare(b.kind) || a.label.localeCompare(b.label);
