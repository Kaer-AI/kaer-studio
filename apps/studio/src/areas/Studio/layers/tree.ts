/**
 * Layer tree helpers: flatten the scene into list rows (top of the list = top
 * of the stack), selection ranges, and the `edit move` ops for a drop.
 */
import type { SceneDoc, SceneNode } from "../state";

/** One visible row of the layer list. */
export interface LayerRow {
  /** `node` rows are layers; `cels` is the paint layer's cel sub-row. */
  kind: "node" | "cels";
  id: string;
  node: SceneNode;
  depth: number;
  parent: string | null;
  /** Group with children. */
  branch: boolean;
  expanded: boolean;
  /** 1-based place among the node rows that share its parent (aria-posinset); 0 on cel rows. */
  pos: number;
  /** Node rows that share its parent (aria-setsize); 0 on cel rows. */
  size: number;
  /** In a filtered list ({@link filterTree}): true for a match, false for a group shown only because it holds matches. */
  match?: boolean;
}

/** Children of a node, top of the stack first. */
export function childrenTopFirst(doc: SceneDoc, id: string | null): string[] {
  const list = id === null ? doc.roots : doc.nodes[id]?.children ?? [];
  const out: string[] = [];
  for (let i = list.length - 1; i >= 0; i -= 1) if (doc.nodes[list[i]]) out.push(list[i]);
  return out;
}

/** Rows for the list, honouring which groups are expanded. Linear in the number of visible rows. */
export function flattenTree(doc: SceneDoc, expanded: ReadonlySet<string>): LayerRow[] {
  const rows: LayerRow[] = [];
  const seen = new Set<string>();
  const walk = (ids: string[], depth: number, parent: string | null) => {
    const siblings: LayerRow[] = [];
    for (const id of ids) {
      if (seen.has(id)) continue; // malformed trees must not loop
      seen.add(id);
      const node = doc.nodes[id];
      if (!node) continue;
      const kids = node.type === "group" ? childrenTopFirst(doc, id) : [];
      const open = kids.length > 0 && expanded.has(id);
      const row: LayerRow = { kind: "node", id, node, depth, parent, branch: kids.length > 0, expanded: open, pos: siblings.length + 1, size: 0 };
      siblings.push(row);
      rows.push(row);
      if (node.type === "paint" && Array.isArray(node.cels) && node.cels.length > 0) {
        rows.push({ kind: "cels", id, node, depth: depth + 1, parent: id, branch: false, expanded: false, pos: 0, size: 0 });
      }
      if (open) walk(kids, depth + 1, id);
    }
    for (const r of siblings) r.size = siblings.length;
  };
  walk(childrenTopFirst(doc, null), 0, null);
  return rows;
}

/** A filtered layer list: its rows and how many of them match. */
export interface FilteredRows {
  rows: LayerRow[];
  matches: number;
}

/**
 * Rows for a layer filter: every node whose name or id contains `query`
 * (ignoring case), under the groups that hold it (shown open, `match: false`),
 * top of the stack first. Flat of controls: no twisties (`branch: false`) and no
 * cel rows. Linear in the size of the scene.
 */
export function filterTree(doc: SceneDoc, query: string): FilteredRows {
  const q = query.trim().toLowerCase();
  const seen = new Set<string>();
  let matches = 0;
  const walk = (ids: string[], depth: number, parent: string | null): LayerRow[] => {
    const out: LayerRow[] = [];
    let pos = 0;
    const level: LayerRow[] = [];
    for (const id of ids) {
      if (seen.has(id)) continue; // malformed trees must not loop
      seen.add(id);
      const node = doc.nodes[id];
      if (!node) continue;
      const inner = node.type === "group" ? walk(childrenTopFirst(doc, id), depth + 1, id) : [];
      const match = q !== "" && ((node.name || "").toLowerCase().includes(q) || id.toLowerCase().includes(q));
      if (!match && inner.length === 0) continue;
      if (match) matches += 1;
      pos += 1;
      const row: LayerRow = { kind: "node", id, node, depth, parent, branch: false, expanded: false, pos, size: 0, match };
      level.push(row);
      out.push(row);
      for (const r of inner) out.push(r);
    }
    for (const r of level) r.size = level.length;
    return out;
  };
  const rows = walk(childrenTopFirst(doc, null), 0, null);
  return { rows, matches };
}

/** Ancestors of a node (nearest first). */
export function ancestors(doc: SceneDoc, id: string): string[] {
  const out: string[] = [];
  let cur = doc.nodes[id]?.parent ?? null;
  const guard = new Set<string>();
  while (cur && !guard.has(cur)) {
    guard.add(cur);
    out.push(cur);
    cur = doc.nodes[cur]?.parent ?? null;
  }
  return out;
}

/** Is `id` the same as or inside `root`? */
export function isWithin(doc: SceneDoc, id: string, root: string): boolean {
  return id === root || ancestors(doc, id).includes(root);
}

/** Ids between `a` and `b` (inclusive) in list order. */
export function rangeIds(rows: LayerRow[], a: string, b: string): string[] {
  const ids = rows.filter((r) => r.kind === "node").map((r) => r.id);
  const i = ids.indexOf(a);
  const j = ids.indexOf(b);
  if (i < 0 || j < 0) return [b];
  const [lo, hi] = i <= j ? [i, j] : [j, i];
  return ids.slice(lo, hi + 1);
}

/**
 * Where a Shift range starts: the row last clicked or arrowed to while it is
 * still selected, else the newest selected layer (one picked on the stage or
 * added by a tool or an agent), else none.
 */
export function rangeStart(anchor: string | null, selection: readonly string[]): string | null {
  if (anchor && selection.includes(anchor)) return anchor;
  return selection.length > 0 ? selection[selection.length - 1] : null;
}

/** Sort ids into list order (top of the stack first), dropping unknown ones. */
export function inListOrder(doc: SceneDoc, ids: string[]): string[] {
  const order = new Map<string, number>();
  let n = 0;
  const walk = (list: string[]) => {
    for (const id of list) {
      if (order.has(id)) continue;
      order.set(id, n++);
      const node = doc.nodes[id];
      if (node?.type === "group") walk(childrenTopFirst(doc, id));
    }
  };
  walk(childrenTopFirst(doc, null));
  return ids.filter((id) => order.has(id)).sort((x, y) => (order.get(x) ?? 0) - (order.get(y) ?? 0));
}

/** Drop the descendants of other ids in the set (moving a group carries its children). */
export function topmostOnly(doc: SceneDoc, ids: string[]): string[] {
  const set = new Set(ids);
  return ids.filter((id) => !ancestors(doc, id).some((a) => set.has(a)));
}

/** Where a drag would land relative to a row. */
export type DropZone = "before" | "after" | "inside";

/** Drop zone from the pointer's vertical position within a row. */
export function dropZone(row: LayerRow, offsetY: number, height: number): DropZone {
  const t = height > 0 ? offsetY / height : 0.5;
  if (row.node.type === "group") {
    if (t < 0.3) return "before";
    if (t > 0.7) return row.expanded ? "inside" : "after";
    return "inside";
  }
  return t < 0.5 ? "before" : "after";
}

/** Can `dragged` drop on `target` in `zone`? (Not onto itself or into its own subtree.) */
export function canDrop(doc: SceneDoc, dragged: string[], target: string, zone: DropZone): boolean {
  if (dragged.length === 0) return false;
  for (const d of dragged) {
    if (d === target) return false;
    if (isWithin(doc, target, d)) return false;
  }
  if (zone === "inside" && doc.nodes[target]?.type !== "group") return false;
  return true;
}

type Op = Record<string, unknown>;

/**
 * `edit move` ops that place `dragged` (list order) at the drop point, keeping
 * their relative order. "before" a row = above it in the stack.
 */
export function moveOps(doc: SceneDoc, draggedIn: string[], target: string | null, zone: DropZone): Op[] {
  const dragged = topmostOnly(doc, inListOrder(doc, draggedIn));
  if (dragged.length === 0) return [];
  if (target === null) {
    // Dropped below the last row: bottom of the top-level stack, keeping order.
    // (`index` alone keeps the current parent, so name the top level.)
    return dragged.map((d) => ({ op: "move", target: d, parent: "root", index: 0 }));
  }
  const parent = doc.nodes[target]?.parent ?? null;
  const withParent = (o: Op): Op => (parent ? { ...o, parent } : o);
  if (zone === "inside") {
    const ops: Op[] = [];
    for (let i = dragged.length - 1; i >= 0; i -= 1) ops.push({ op: "move", target: dragged[i], parent: target, to: "front" });
    return ops;
  }
  if (zone === "before") {
    const ops: Op[] = [];
    let anchor = target;
    for (let i = dragged.length - 1; i >= 0; i -= 1) {
      ops.push(withParent({ op: "move", target: dragged[i], above: anchor }));
      anchor = dragged[i];
    }
    return ops;
  }
  const ops: Op[] = [];
  let anchor = target;
  for (const d of dragged) {
    ops.push(withParent({ op: "move", target: d, below: anchor }));
    anchor = d;
  }
  return ops;
}
