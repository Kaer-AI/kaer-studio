/**
 * Field bindings for Inspect: read a prop's shared value at the current frame
 * across the selection (or the scene / camera), and commit one undoable edit per
 * finished change. Animated props get a key at the current frame on change.
 */
import { useCallback } from "react";
import { shallowEqual } from "../../../lib/store";
import { edit, studio, useStudio, type SceneDoc, type SceneNode } from "../state";
import {
  CAMERA,
  cameraValueAt,
  keyStateAll,
  propLabel,
  sameValue,
  setPropOps,
  sharedValue,
  toggleKeyOps,
  valueAt,
  type EditOp,
  type KeyState,
} from "./anim";

/** What a field needs: the value, whether it is mixed, key state and actions. */
export interface Binding {
  value: unknown;
  mixed: boolean;
  /** null when the field cannot be keyed here (stills, static props). */
  key: KeyState | null;
  /** Commit a finished change (resolves false when it failed; true also for no-ops). */
  commit: (value: unknown) => Promise<boolean>;
  /** Toggle a key at the current frame (animatable fields on shots). */
  toggleKey?: () => void;
}

/** The open scene document. */
export function useDoc(): SceneDoc | null {
  return useStudio((s) => s.view?.scene ?? null);
}

/** The current frame. */
export function useFrame(): number {
  return useStudio((s) => s.frame);
}

/** Selected nodes that exist in the open scene (selection order). */
export function useSelectedNodes(selection: string[]): SceneNode[] {
  return useStudio((s) => {
    const nodes = s.view?.scene.nodes;
    if (!nodes) return [];
    const out: SceneNode[] = [];
    for (const id of selection) {
      const n = nodes[id];
      if (n) out.push(n);
    }
    return out;
  }, shallowEqual);
}

/** Run ops as one undo step; resolves false when the edit failed (the toast says why). */
export function runOps(ops: EditOp[], message: string): Promise<boolean> {
  if (ops.length === 0) return Promise.resolve(true);
  return edit(ops, message).then((r) => r !== null);
}

function isShot(doc: SceneDoc | null): boolean {
  return doc?.kind === "shot";
}

/** Binding for a node prop across `nodes`. `animatable: false` for props that never key (locked, name). */
export function useNodeBinding(nodes: SceneNode[], prop: string, opts: { animatable?: boolean } = {}): Binding {
  const doc = useDoc();
  const frame = useFrame();
  const animatable = opts.animatable !== false;
  const ids = nodes.map((n) => n.id);
  const { value, mixed } = sharedValue(doc, nodes, prop, frame);
  const key = animatable && isShot(doc) ? keyStateAll(doc, ids, prop, frame) : null;
  const idKey = ids.join("\u0000");
  const commit = useCallback(
    (v: unknown) => {
      const s = studio.get();
      const d = s.view?.scene ?? null;
      const live = idKey.split("\u0000").filter((id) => d?.nodes[id]);
      const changed = live.filter((id) => !sameValue(valueAt(d, d!.nodes[id], prop, s.frame), v));
      if (changed.length === 0) return Promise.resolve(true);
      return runOps(setPropOps(d, changed, prop, v, s.frame), `Set ${propLabel(prop).toLowerCase()}`);
    },
    [idKey, prop],
  );
  const toggleKey = useCallback(() => {
    const s = studio.get();
    const d = s.view?.scene ?? null;
    const live = idKey.split("\u0000").filter((id) => d?.nodes[id]);
    void runOps(toggleKeyOps(d, live, prop, s.frame), `Key ${propLabel(prop).toLowerCase()}`);
  }, [idKey, prop]);
  return { value, mixed, key, commit, toggleKey: key ? toggleKey : undefined };
}

/** Read a scene prop path (`name`, `fps`, `shot.action`, `background`). */
function scenePropValue(doc: SceneDoc, prop: string): unknown {
  if (prop.startsWith("shot.")) {
    const v = doc.shot?.[prop.slice(5)];
    return prop === "shot.status" ? v ?? "todo" : v ?? "";
  }
  const v = (doc as unknown as Record<string, unknown>)[prop];
  return prop === "background" ? v ?? "none" : v;
}

/** Binding for a scene prop (`edit {op:"scene"}`; never keyed). */
export function useSceneBinding(prop: string): Binding {
  const doc = useDoc();
  const value = doc ? scenePropValue(doc, prop) : undefined;
  const commit = useCallback(
    (v: unknown) => {
      const d = studio.get().view?.scene;
      if (!d || sameValue(scenePropValue(d, prop), v)) return Promise.resolve(true);
      return runOps([{ op: "scene", set: { [prop]: v } }], `Set scene ${propLabel(prop.replace(/^shot\./, "")).toLowerCase()}`);
    },
    [prop],
  );
  return { value, mixed: false, key: null, commit };
}

/** Binding for a camera prop; keys on shots when animated. */
export function useCameraBinding(prop: "x" | "y" | "zoom" | "rotate"): Binding {
  const doc = useDoc();
  const frame = useFrame();
  const value = doc ? cameraValueAt(doc, prop, frame) : 0;
  const key = isShot(doc) ? keyStateAll(doc, [CAMERA], prop, frame) : null;
  const commit = useCallback(
    (v: unknown) => {
      const s = studio.get();
      const d = s.view?.scene;
      if (!d || typeof v !== "number" || sameValue(cameraValueAt(d, prop, s.frame), v)) return Promise.resolve(true);
      const animated = keyStateAll(d, [CAMERA], prop, s.frame) !== "none";
      const ops: EditOp[] = animated ? setPropOps(d, [CAMERA], prop, v, s.frame, { key: true }) : [{ op: "scene", set: { [`camera.${prop}`]: v } }];
      return runOps(ops, `Set camera ${propLabel(prop).toLowerCase()}`);
    },
    [prop],
  );
  const toggleKey = useCallback(() => {
    const s = studio.get();
    const d = s.view?.scene ?? null;
    void runOps(toggleKeyOps(d, [CAMERA], prop, s.frame), `Key camera ${propLabel(prop).toLowerCase()}`);
  }, [prop]);
  return { value, mixed: false, key, commit, toggleKey: key ? toggleKey : undefined };
}

/** Number from a binding value (fallback when missing / not a number). */
export function asNumber(v: unknown, fallback = 0): number {
  return typeof v === "number" && Number.isFinite(v) ? v : fallback;
}

/** String from a binding value. */
export function asString(v: unknown, fallback = ""): string {
  return typeof v === "string" ? v : fallback;
}
