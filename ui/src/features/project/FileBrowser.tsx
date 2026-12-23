import { useQuery } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { CaretDownIcon, CaretRightIcon, FileIcon } from "@phosphor-icons/react";
import { useMemo, useState } from "react";
import { fileQuery, treeQuery } from "../../api/queries";
import { CodeViewer } from "../../components/CodeViewer";
import { cx, Empty, ErrorNote, Loading, Panel } from "../../components/ui";
import { formatBytes } from "../../lib/format";
import { buildTree, type TreeNode } from "../../lib/tree";

export function FileBrowser({ projectId }: { projectId: string }) {
  const { file, line } = useSearch({ from: "/projects/$projectId" });
  const navigate = useNavigate({ from: "/projects/$projectId" });
  const tree = useQuery(treeQuery(projectId));
  const nodes = useMemo(() => buildTree(tree.data ?? []), [tree.data]);

  const open = (path: string) => void navigate({ search: { tab: "files", file: path }, replace: true });

  return (
    // Both panes take what the header and tabs leave, and scroll on their own.
    <div className="grid lg:min-h-[26rem] lg:flex-1 lg:grid-cols-[17rem_minmax(0,1fr)] lg:grid-rows-[minmax(0,1fr)]">
      <Panel
        title="Files"
        className="border-line max-lg:border-b lg:flex lg:min-h-0 lg:flex-col lg:border-r"
        bodyClass="max-h-[16rem] overflow-auto lg:max-h-none lg:flex-1"
      >
        {tree.isPending ? (
          <Loading rows={8} label="Loading file tree" />
        ) : tree.isError ? (
          <ErrorNote className="m-2" error={tree.error} onRetry={() => void tree.refetch()} />
        ) : !nodes.length ? (
          <Empty title="The copy has no files" />
        ) : (
          <ul aria-label="Project files" className="py-1">
            {nodes.map((node) => (
              <Node key={node.path} node={node} depth={0} selected={file} onOpen={open} />
            ))}
          </ul>
        )}
      </Panel>
      <Panel
        title={file ? <span className="font-mono text-sm font-medium [overflow-wrap:anywhere]">{file}</span> : "Source"}
        className="lg:flex lg:min-h-0 lg:flex-col"
        bodyClass="lg:flex lg:flex-1 lg:flex-col"
      >
        {file ? (
          <div className="relative h-[68dvh] lg:h-auto lg:min-h-0 lg:flex-1">
            <div className="absolute inset-0">
              <FileView projectId={projectId} path={file} line={line} height="100%" />
            </div>
          </div>
        ) : (
          <Empty title="Select a file to read it">This is Proofcell's copy of your code.</Empty>
        )}
      </Panel>
    </div>
  );
}

export function FileView({
  projectId,
  path,
  line,
  marks,
  height = "68dvh",
}: {
  projectId: string;
  path: string;
  line?: number | undefined;
  marks?: { line: number }[];
  height?: string;
}) {
  const file = useQuery(fileQuery(projectId, path));
  if (file.isPending) return <Loading rows={10} label="Loading file" />;
  if (file.isError) return <ErrorNote className="m-3" error={file.error} onRetry={() => void file.refetch()} />;
  return <CodeViewer path={path} content={file.data.content} line={line} {...(marks ? { marks } : {})} height={height} />;
}

function Node({
  node,
  depth,
  selected,
  onOpen,
}: {
  node: TreeNode;
  depth: number;
  selected: string | undefined;
  onOpen: (path: string) => void;
}) {
  // Top level and the folders leading to the open file start expanded.
  const [expanded, setExpanded] = useState(depth === 0 || !!selected?.startsWith(`${node.path}/`));
  const style = { paddingLeft: `${0.5 + depth * 0.875}rem` };
  const row = "flex w-full cursor-pointer items-center gap-1.5 py-1 pr-2 text-left text-sm hover:bg-raised focus-visible:-outline-offset-2";

  if (!node.dir) {
    return (
      <li>
        <button
          type="button"
          className={cx(row, selected === node.path && "bg-raised font-semibold")}
          style={style}
          aria-current={selected === node.path ? "true" : undefined}
          onClick={() => onOpen(node.path)}
        >
          <FileIcon aria-hidden className="size-3.5 shrink-0 text-ink-3" />
          <span className="min-w-0 truncate font-mono text-xs">{node.name}</span>
          <span className="ml-auto shrink-0 text-xs text-ink-3">{formatBytes(node.size)}</span>
        </button>
      </li>
    );
  }
  return (
    <li>
      <button type="button" className={row} style={style} aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
        {expanded ? <CaretDownIcon aria-hidden className="size-3.5 shrink-0" /> : <CaretRightIcon aria-hidden className="size-3.5 shrink-0" />}
        <span className="min-w-0 truncate font-mono text-xs font-medium">{node.name}</span>
      </button>
      {expanded && (
        <ul>
          {node.children.map((child) => (
            <Node key={child.path} node={child} depth={depth + 1} selected={selected} onOpen={onOpen} />
          ))}
        </ul>
      )}
    </li>
  );
}
