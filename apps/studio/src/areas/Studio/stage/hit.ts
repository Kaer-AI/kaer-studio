/**
 * Hit-testing through the `data-node` groups of the scene SVG.
 *
 * A click picks the top-level node under the pointer, or the direct child of
 * the group the person entered (double-click). Locked nodes are skipped, and
 * raster paint layers only win when no vector node is under the pointer (a
 * full-frame paint layer would otherwise swallow every click).
 */
import { studio } from "../state";
import { chainOf, childrenOf, frameBoundsOf, isLocked } from "./geometry";
import { intersects, type Box } from "./matrix";
import { live } from "./svgDom";

/** A node picked on the stage. */
export interface Pick {
  /** Node to select (top level, or a child of the active group). */
  id: string;
  /** Deepest node under the pointer. */
  deep: string;
  /** The pick lies outside the active group (selecting it leaves the group). */
  outside: boolean;
}

/** Resolve the deepest hit node to the selectable node. */
export function resolvePick(deep: string, activeGroup: string | null): Pick {
  const chain = chainOf(deep);
  const top = chain[chain.length - 1] ?? deep;
  if (activeGroup) {
    const i = chain.indexOf(activeGroup);
    if (i > 0) return { id: chain[i - 1], deep, outside: false };
    if (i === 0) return { id: deep, deep, outside: false };
    return { id: top, deep, outside: true };
  }
  return { id: top, deep, outside: false };
}

/** The node under a client point (null on empty stage). */
export function pickAt(clientX: number, clientY: number, activeGroup: string | null = studio.get().activeGroup): Pick | null {
  const d = live.scene;
  if (!d || typeof document.elementsFromPoint !== "function") return null;
  const nodes = studio.get().view?.scene.nodes ?? {};
  let raster: Pick | null = null;
  const seen = new Set<string>();
  for (const el of document.elementsFromPoint(clientX, clientY)) {
    if (!d.root.contains(el)) continue;
    const g = el.closest("[data-node]");
    const deep = g?.getAttribute("data-node");
    if (!deep || seen.has(deep)) continue;
    seen.add(deep);
    if (isLocked(deep)) continue;
    const pick = resolvePick(deep, activeGroup);
    if (nodes[deep]?.type === "paint") {
      raster = raster ?? pick;
      continue;
    }
    return pick;
  }
  return raster;
}

/** Selectable nodes whose frame bounds touch a frame-space box (marquee). */
export function nodesInBox(box: Box, activeGroup: string | null = studio.get().activeGroup): string[] {
  const nodes = studio.get().view?.scene.nodes ?? {};
  const out: string[] = [];
  for (const id of childrenOf(activeGroup)) {
    const n = nodes[id];
    if (!n || n.visible === false || isLocked(id)) continue;
    const b = frameBoundsOf(id);
    if (b && intersects(b, box)) out.push(id);
  }
  return out;
}

/** Every selectable node at the current level (select all). */
export function selectableAtLevel(activeGroup: string | null = studio.get().activeGroup): string[] {
  const nodes = studio.get().view?.scene.nodes ?? {};
  return childrenOf(activeGroup).filter((id) => {
    const n = nodes[id];
    return !!n && n.visible !== false && !isLocked(id);
  });
}
