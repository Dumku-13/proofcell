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
} from "@xyflow/react";
import "@xyflow/react/dist/base.css";
import { useCallback, useMemo, useRef, useState } from "react";
import type { DependencyGraph, GraphNode, NodeStatus } from "../../api/types";
import { cx, NODE_STATUS, NodeStatusTag, Prose } from "../../components/ui";
import { byStatus, layoutGraph, NODE_HEIGHT, NODE_WIDTH, PER_ROW, perRowFor, type Point } from "../../lib/graph";
import { useMediaQuery } from "../../lib/useMediaQuery";

type MapNode = Node<{ node: GraphNode }, "dependency">;

const KIND: Record<GraphNode["kind"], string> = {
  endpoint: "endpoint",
  file: "file",
  package: "npm package",
  env: "env variable",
  database: "database",
  service: "service",
};

function DependencyNode({ data, selected }: NodeProps<MapNode>) {
  const { node } = data;
  const style = NODE_STATUS[node.status];
  return (
    <div
      style={{ width: NODE_WIDTH, height: NODE_HEIGHT }}
      className={cx("flex flex-col justify-center rounded-sm border-2 bg-surface px-2", style.border, selected && "outline outline-2 outline-focus")}
    >
      <Handle type="target" position={Position.Top} className="opacity-0" />
      <span className="truncate font-mono text-sm font-medium text-ink">{node.label}</span>
      <span className="truncate text-xs leading-4 text-ink-3">
        {KIND[node.kind]}
        {node.kind !== "endpoint" && <span className={style.text}>, {style.label.toLowerCase()}</span>}
      </span>
      <Handle type="source" position={Position.Bottom} className="opacity-0" />
    </div>
  );
}

function RoutedEdge({ id, data, markerEnd }: EdgeProps<Edge<{ points: Point[] }, "routed">>) {
  const path = (data?.points ?? []).map((p, i) => `${i ? "L" : "M"}${p.x},${p.y}`).join(" ");
  return <BaseEdge id={id} path={path} {...(markerEnd ? { markerEnd } : {})} />;
}

/** Room around the drawing, so no box sits against the panel edge. */
const FIT = { padding: "40px", minZoom: 0.7, maxZoom: 1 } as const;

const nodeTypes = { dependency: DependencyNode };
const edgeTypes = { routed: RoutedEdge };

export function DependencyMap({
  graph,
  selected,
  onSelect,
}: {
  graph: DependencyGraph;
  selected: string | null;
  onSelect: (node: GraphNode) => void;
}) {
  const [perRow, setPerRow] = useState(PER_ROW);
  const refit = useRef<() => void>(undefined);
  const measure = useCallback((box: HTMLDivElement | null) => {
    if (!box) return;
    const observer = new ResizeObserver(() => {
      setPerRow(perRowFor(box.clientWidth));
      // After the canvas has taken the new size (a scrollbar appearing is enough to change it).
      requestAnimationFrame(() => refit.current?.());
    });
    observer.observe(box);
    return () => observer.disconnect();
  }, []);
  const { nodes, edges, height } = useMemo(() => layoutGraph(graph, perRow), [graph, perRow]);
  // On a phone the drawing is unreadable; the table below says the same.
  const wide = useMediaQuery("(min-width: 700px)");
  const flowNodes: MapNode[] = nodes.map(({ node, x, y }) => ({
    id: node.id,
    type: "dependency",
    position: { x, y },
    data: { node },
    selected: node.id === selected,
    ariaLabel: `${node.label}, ${KIND[node.kind]}, ${NODE_STATUS[node.status].label}`,
    width: NODE_WIDTH,
    height: NODE_HEIGHT,
  }));
  const flowEdges = edges.map((edge) => ({
    id: `${edge.from}>${edge.to}:${edge.kind}`,
    source: edge.from,
    target: edge.to,
    type: "routed" as const,
    data: { points: edge.points },
    markerEnd: { type: MarkerType.ArrowClosed, color: "#6b788c" },
    ariaLabel: edge.kind,
  }));
  const legend: NodeStatus[] = ["real", "mocked", "missing"];

  return (
    <>
      {wide && (
      <div ref={measure} className="border-b border-line" style={{ height: Math.min(Math.max(height + 80, 240), 680) }}>
        <ReactFlow
          key={`${perRow}:${graph.nodes.map((n) => n.id).join("|")}`}
          nodes={flowNodes}
          edges={flowEdges}
          nodeTypes={nodeTypes}
          edgeTypes={edgeTypes}
          onNodeClick={(_, node) => onSelect(node.data.node)}
          fitView
          fitViewOptions={FIT}
          onInit={(instance) => {
            refit.current = () => void instance.fitView(FIT);
          }}
          minZoom={0.3}
          nodesDraggable={false}
          nodesConnectable={false}
          deleteKeyCode={null}
          preventScrolling={false}
          zoomOnScroll={false}
        >
          <Background gap={20} color="#252c37" />
          <Controls showInteractive={false} />
        </ReactFlow>
      </div>
      )}
      <ul className="flex flex-wrap gap-x-5 gap-y-1 px-3 py-2 text-xs text-ink-3">
        {legend.map((status) => (
          <li key={status} className="flex items-center gap-1.5">
            <NodeStatusTag status={status} />
            {NODE_STATUS[status].means}
          </li>
        ))}
      </ul>
    </>
  );
}

/** The same facts as the drawing, problems first, readable by keyboard and on a phone. */
export function DependencyTable({
  graph,
  selected,
  onSelect,
}: {
  graph: DependencyGraph;
  selected: string | null;
  onSelect: (node: GraphNode) => void;
}) {
  const rows = [...graph.nodes].filter((n) => n.kind !== "endpoint").sort(byStatus);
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
          {rows.map((node) => (
            <tr key={node.id} className={cx(selected === node.id && "bg-raised")}>
              <td>
                <button type="button" className="link link-target cursor-pointer text-left font-mono text-xs [overflow-wrap:anywhere]" onClick={() => onSelect(node)}>
                  {node.label}
                </button>
                <span className="block text-xs text-ink-3">{KIND[node.kind]}</span>
                <span className="block text-xs text-ink-2 sm:hidden">{node.note && <Prose text={node.note} />}</span>
              </td>
              <td>
                <NodeStatusTag status={node.status} />
              </td>
              <td className="hidden text-ink-2 sm:table-cell"><Prose text={node.note ?? "-"} /></td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
