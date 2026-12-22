import { Background, Controls, Handle, MarkerType, Position, ReactFlow, type Node, type NodeProps } from "@xyflow/react";
import "@xyflow/react/dist/base.css";
import { useMemo } from "react";
import type { DependencyGraph, GraphNode, NodeStatus } from "../../api/types";
import { cx, NODE_STATUS, NodeStatusTag } from "../../components/ui";
import { byStatus, layoutGraph, NODE_HEIGHT, NODE_WIDTH } from "../../lib/graph";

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
      <span className="truncate font-mono text-xs font-medium text-ink">{node.label}</span>
      <span className="truncate text-[0.6875rem] leading-4 text-ink-3">
        {KIND[node.kind]}
        {node.kind !== "endpoint" && <span className={style.text}>, {style.label.toLowerCase()}</span>}
      </span>
      <Handle type="source" position={Position.Bottom} className="opacity-0" />
    </div>
  );
}

const nodeTypes = { dependency: DependencyNode };

export function DependencyMap({
  graph,
  selected,
  onSelect,
}: {
  graph: DependencyGraph;
  selected: string | null;
  onSelect: (node: GraphNode) => void;
}) {
  const { nodes, edges } = useMemo(() => layoutGraph(graph), [graph]);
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
    markerEnd: { type: MarkerType.ArrowClosed, color: "#6b788c" },
    ariaLabel: edge.kind,
  }));
  const legend: NodeStatus[] = ["real", "mocked", "missing"];

  return (
    <>
      <div className="h-[22rem] border-b border-line sm:h-[26rem]">
        <ReactFlow
          key={graph.nodes.map((n) => n.id).join("|")}
          nodes={flowNodes}
          edges={flowEdges}
          nodeTypes={nodeTypes}
          onNodeClick={(_, node) => onSelect(node.data.node)}
          fitView
          fitViewOptions={{ padding: 0.08, maxZoom: 1.1 }}
          minZoom={0.3}
          nodesDraggable={false}
          nodesConnectable={false}
          deleteKeyCode={null}
          preventScrolling={false}
          zoomOnScroll={false}
          proOptions={{ hideAttribution: true }}
        >
          <Background gap={20} color="#252c37" />
          <Controls showInteractive={false} />
        </ReactFlow>
      </div>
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
    <div className="max-h-72 overflow-auto border-t border-line">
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
                <button type="button" className="link cursor-pointer text-left font-mono text-xs [overflow-wrap:anywhere]" onClick={() => onSelect(node)}>
                  {node.label}
                </button>
                <span className="block text-xs text-ink-3">{KIND[node.kind]}</span>
                <span className="block text-xs text-ink-2 sm:hidden">{node.note}</span>
              </td>
              <td>
                <NodeStatusTag status={node.status} />
              </td>
              <td className="hidden text-ink-2 sm:table-cell">{node.note ?? "-"}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
