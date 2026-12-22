import type { TreeEntry } from "../api/types";

export type TreeNode = { name: string; path: string; dir: boolean; size: number; children: TreeNode[] };

/** Turns the flat listing into folders first, then files, both by name. */
export function buildTree(entries: TreeEntry[]): TreeNode[] {
  const root: TreeNode = { name: "", path: "", dir: true, size: 0, children: [] };
  const dirs = new Map<string, TreeNode>([["", root]]);

  const ensure = (path: string): TreeNode => {
    const known = dirs.get(path);
    if (known) return known;
    const cut = path.lastIndexOf("/");
    const node: TreeNode = { name: path.slice(cut + 1), path, dir: true, size: 0, children: [] };
    ensure(path.slice(0, Math.max(cut, 0))).children.push(node);
    dirs.set(path, node);
    return node;
  };

  for (const entry of entries) {
    const path = entry.path.replace(/\\/g, "/").replace(/\/+$/, "");
    if (!path) continue;
    if (entry.dir) {
      ensure(path);
      continue;
    }
    const cut = path.lastIndexOf("/");
    ensure(path.slice(0, Math.max(cut, 0))).children.push({
      name: path.slice(cut + 1),
      path,
      dir: false,
      size: entry.size,
      children: [],
    });
  }

  const sort = (node: TreeNode) => {
    node.children.sort((a, b) => Number(b.dir) - Number(a.dir) || a.name.localeCompare(b.name));
    node.children.forEach(sort);
  };
  sort(root);
  return root.children;
}
