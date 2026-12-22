import dagre from "@dagrejs/dagre";
import type { DependencyGraph, GraphNode } from "../api/types";

export const NODE_WIDTH = 184;
export const NODE_HEIGHT = 48;

export type Placed = { node: GraphNode; x: number; y: number };

/** Top down from the endpoint to everything it needs. Edges to unknown nodes are dropped. */
export function layoutGraph(graph: DependencyGraph): { nodes: Placed[]; edges: DependencyGraph["edges"] } {
  const g = new dagre.graphlib.Graph();
  g.setGraph({ rankdir: "TB", nodesep: 12, ranksep: 36, marginx: 8, marginy: 8 });
  g.setDefaultEdgeLabel(() => ({}));
  for (const node of graph.nodes) g.setNode(node.id, { width: NODE_WIDTH, height: NODE_HEIGHT });
  const edges = graph.edges.filter((e) => g.hasNode(e.from) && g.hasNode(e.to));
  for (const edge of edges) g.setEdge(edge.from, edge.to);
  dagre.layout(g);
  return {
    nodes: graph.nodes.map((node) => {
      const at = g.node(node.id) as { x: number; y: number };
      return { node, x: at.x - NODE_WIDTH / 2, y: at.y - NODE_HEIGHT / 2 };
    }),
    edges,
  };
}

const ORDER = { missing: 0, mocked: 1, real: 2 } as const;

/** Problems first: what is missing, then what is faked. */
export const byStatus = (a: GraphNode, b: GraphNode) =>
  ORDER[a.status] - ORDER[b.status] || a.kind.localeCompare(b.kind) || a.label.localeCompare(b.label);
