/**
 * The stage tools: ids, labels, icons, single-key shortcuts (docs/UI.md) and
 * their pointer implementations.
 */
import type { IconName } from "../../../icons";
import type { ToolId } from "../../../lib/store";
import { ellipseTool, penTool, rectTool } from "./draw";
import { cameraTool } from "./camera";
import { brushTool, eraserTool, fillTool, inkTool } from "./paint";
import { selectTool } from "./select";
import { textTool } from "./text";
import type { Tool } from "./types";
import { eyedropperTool, handTool, zoomTool } from "./view";

/** Stage tools with their single-key shortcuts (docs/DESIGN.md). */
export const STUDIO_TOOLS: ReadonlyArray<{ id: ToolId; label: string; icon: IconName; key: string; group: number; hint: string }> = [
  { id: "select", label: "Select", icon: "select", key: "v", group: 0, hint: "Click to select · Shift adds · drag to move · double-click enters a group" },
  { id: "hand", label: "Hand", icon: "hand", key: "h", group: 0, hint: "Drag to pan · hold Space with any tool" },
  { id: "camera", label: "Camera", icon: "camera", key: "c", group: 0, hint: "Drag moves the camera (Shift: level) · Alt-drag zooms · ⌘-drag turns · keys at the playhead when animated" },
  { id: "pen", label: "Pen", icon: "pen", key: "p", group: 1, hint: "Click for corners · drag for curves · Enter or double-click finishes · Esc cancels" },
  { id: "rect", label: "Rectangle", icon: "rect", key: "r", group: 1, hint: "Drag to draw · Shift square · Alt from centre" },
  { id: "ellipse", label: "Ellipse", icon: "ellipse", key: "o", group: 1, hint: "Drag to draw · Shift circle · Alt from centre" },
  { id: "ink", label: "Ink", icon: "ink", key: "i", group: 1, hint: "Pressure strokes become vector line art" },
  { id: "text", label: "Text", icon: "text", key: "t", group: 1, hint: "Click to type · ⌘Enter or click away to finish" },
  { id: "brush", label: "Brush", icon: "brush", key: "b", group: 2, hint: "Paints on the selected paint layer · [ ] size" },
  { id: "eraser", label: "Eraser", icon: "eraser", key: "e", group: 2, hint: "Erases on the selected paint layer · [ ] size" },
  { id: "bucket", label: "Fill", icon: "bucket", key: "g", group: 2, hint: "Click a region of the selected paint layer" },
  { id: "eyedropper", label: "Eyedropper", icon: "eyedropper", key: "k", group: 3, hint: "Click to pick the current colour" },
  { id: "zoom", label: "Zoom", icon: "zoom", key: "z", group: 3, hint: "Click in · Alt-click out · drag a rectangle" },
];

/** Pointer implementation per tool. */
export const TOOL_IMPLS: Record<ToolId, Tool> = {
  select: selectTool,
  hand: handTool,
  camera: cameraTool,
  pen: penTool,
  rect: rectTool,
  ellipse: ellipseTool,
  ink: inkTool,
  text: textTool,
  brush: brushTool,
  eraser: eraserTool,
  bucket: fillTool,
  eyedropper: eyedropperTool,
  zoom: zoomTool,
};

/** Tool meta by id. */
export function toolMeta(id: ToolId): (typeof STUDIO_TOOLS)[number] {
  return STUDIO_TOOLS.find((t) => t.id === id) ?? STUDIO_TOOLS[0];
}
