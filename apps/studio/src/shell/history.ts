/**
 * Global undo / redo of the person's own changes (docs/UI.md, Global):
 * ⌘Z → `history {action:"undo", project, scene}` on the focus, ⇧⌘Z / ⌘Y →
 * redo. Skipped while typing (inputs, textareas, contenteditable keep their
 * native undo) and while a modal scope (sheet, palette) is open.
 */
import { call, ToolError } from "../lib/api";
import { bindHotkey } from "../lib/hotkeys";
import { navigate } from "../lib/router";
import { inSequence } from "../lib/sequence";
import { app, dismissToast, toast } from "../lib/store";
import { firstLine, toastError } from "./feedback";

/** Steps waiting their turn: ⌘Z ⌘Z undoes two changes, in order with strokes still landing. */
let waiting = 0;
/** A held ⌘Z repeats fast; past this many waiting steps, presses are dropped. */
const MAX_WAITING = 24;
/** The last step's toast: a burst of steps shows only the newest line. */
let shown: number | null = null;

/** Undo or redo the person's last change in the focused scene; toasts the result line. */
export function historyStep(action: "undo" | "redo"): Promise<void> {
  const { focus, status } = app.get().server;
  if (status !== "online") {
    toast("Can’t undo while the studio server is unreachable", { tone: "warn" });
    return Promise.resolve();
  }
  if (!focus.project || !focus.scene) {
    toast(`Nothing to ${action} — open a scene first`, { tone: "neutral" });
    return Promise.resolve();
  }
  if (waiting >= MAX_WAITING) return Promise.resolve();
  const { project, scene } = focus;
  waiting += 1;
  return inSequence(() => stepNow(action, project, scene)).finally(() => {
    waiting -= 1;
  });
}

async function stepNow(action: "undo" | "redo", project: string, scene: string): Promise<void> {
  try {
    const r = await call("history", { action, project, scene });
    if (shown !== null) dismissToast(shown);
    shown = toast(firstLine(r.text, action === "undo" ? "Undone" : "Redone"), { duration: 2200 });
  } catch (err) {
    if (shown !== null) dismissToast(shown);
    shown = null;
    // The engine's hints here are for agents (history calls); a person gets the
    // same facts in the app's words. Undo only takes back your own changes:
    // agents' changes are undone one by one from Activity.
    if (err instanceof ToolError && err.code === "not_found") {
      shown =
        action === "undo"
          ? toast("Nothing of yours to undo in this scene. Agents’ changes are undone from Activity.", { duration: 7000, action: { label: "Activity", run: () => navigate("agents", ["activity"]) } })
          : toast("Nothing to redo: redo works right after an undo", { duration: 2200 });
      return;
    }
    if (err instanceof ToolError && err.code === "conflict") {
      shown = toast(err.message, { tone: "warn", duration: 7000, action: { label: "Activity", run: () => navigate("agents", ["activity"]) } });
      return;
    }
    toastError(err, action === "undo" ? "Nothing to undo" : "Nothing to redo");
  }
}

let unbind: (() => void) | null = null;

/** Bind ⌘Z / ⇧⌘Z / ⌘Y once (idempotent). Returns the unbind function. */
export function bindHistoryHotkeys(): () => void {
  if (unbind) return unbind;
  const offUndo = bindHotkey("mod+z", () => void historyStep("undo"), { inputs: false });
  const offRedo = bindHotkey(["mod+shift+z", "mod+y"], () => void historyStep("redo"), { inputs: false });
  unbind = () => {
    offUndo();
    offRedo();
    unbind = null;
  };
  return unbind;
}
