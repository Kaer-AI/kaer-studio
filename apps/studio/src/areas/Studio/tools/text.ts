/**
 * Text tool (T): click to place a text node and type inline; click an
 * existing text node (or double-click it with Select) to edit its text.
 * The editor overlay (stage/TextEditor.tsx) commits on blur or ⌘Enter.
 */
import { edit, studio } from "../state";
import { ctmOf, parentOf } from "../stage/geometry";
import { pickAt } from "../stage/hit";
import { mul, round, translate } from "../stage/matrix";
import { frameToParent, parentSpace, patchStage, stage, type TextEdit } from "../stage/store";
import { live, setHidden } from "../stage/svgDom";
import { createdIds, newParent, select } from "./actions";
import type { PointerCtx, Tool } from "./types";

const DEFAULT_FONT = "Inter";

function str(v: unknown, d: string): string {
  return typeof v === "string" && v ? v : d;
}

function numOr(v: unknown, d: number): number {
  return typeof v === "number" && Number.isFinite(v) ? v : d;
}

function alignOf(v: unknown): TextEdit["align"] {
  return v === "middle" || v === "end" ? v : "start";
}

/** Open the inline editor on an existing text node. */
export function startTextEdit(id: string): void {
  const n = studio.get().view?.scene.nodes?.[id];
  const mat = ctmOf(id);
  if (!n || n.type !== "text" || !mat) return;
  patchStage({
    text: {
      node: id,
      mat,
      at: { x: 0, y: 0 },
      parent: parentOf(id),
      text: typeof n.text === "string" ? n.text : "",
      font: str(n.font, DEFAULT_FONT),
      size: numOr(n.size, 48),
      weight: numOr(n.weight, 400),
      color: typeof n.fill === "string" && n.fill !== "none" ? n.fill : "#000000",
      align: alignOf(n.align),
      lineHeight: numOr(n.line_height, 1.2),
    },
  });
  if (live.scene) setHidden(live.scene, id, true);
  select([id]);
}

/** Close the editor and commit its text (new node or update). */
export async function commitText(value: string): Promise<void> {
  const t = stage.get().text;
  if (!t) return;
  patchStage({ text: null });
  if (t.node && live.scene) setHidden(live.scene, t.node, false);
  const text = value.replace(/\r\n?/g, "\n").replace(/\n+$/, "");
  if (t.node) {
    if (text === t.text || text.trim() === "") return;
    await edit([{ op: "update", target: t.node, set: { text } }], "Edit text");
    return;
  }
  if (text.trim() === "") return;
  const node: Record<string, unknown> = {
    type: "text",
    name: text.trim().split("\n")[0].slice(0, 32),
    text,
    font: t.font,
    size: t.size,
    weight: t.weight,
    fill: t.color,
    x: round(t.at.x),
    y: round(t.at.y),
  };
  const op: Record<string, unknown> = { op: "create", node };
  if (t.parent) op.parent = t.parent;
  const res = await edit([op], "Add text");
  const made = res ? createdIds(res.data) : [];
  if (made.length > 0) select([made[0]]);
}

/** Close the editor without committing. */
export function cancelText(): void {
  const t = stage.get().text;
  if (!t) return;
  if (t.node && live.scene) setHidden(live.scene, t.node, false);
  patchStage({ text: null });
}

function down(c: PointerCtx): boolean {
  const pick = pickAt(c.e.clientX, c.e.clientY);
  const nodes = studio.get().view?.scene.nodes ?? {};
  if (pick && nodes[pick.deep]?.type === "text") {
    startTextEdit(pick.deep);
    return false;
  }
  const s = studio.get();
  const parent = newParent();
  const at = frameToParent(c.frame, parent);
  patchStage({
    text: {
      node: null,
      mat: mul(parentSpace(parent), translate(at.x, at.y)),
      at,
      parent,
      text: "",
      font: s.text.font || DEFAULT_FONT,
      size: s.text.size,
      weight: s.text.weight,
      color: s.color,
      align: "start",
      lineHeight: 1.2,
    },
  });
  return false;
}

/** The Text tool. */
export const textTool: Tool = {
  down,
  cursor: () => "text",
};
