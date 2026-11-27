/**
 * Stage shortcuts (lib/hotkeys; never while typing): Delete/Backspace,
 * ⌘D duplicate, ⌘G group, ⇧⌘G ungroup, ⌘A select all, Escape, Enter
 * (enter group), X other colour, [ / ] brush size, ⌘0 fit, ⌘1 100 %, ⌘+ / ⌘− zoom, arrows
 * nudge (Shift ×10). ⌘Z / ⇧⌘Z are global and owned by the shell.
 *
 * Selection shortcuts step aside (return false) while focus sits in another
 * panel, so the layer tree or timeline can handle the same keys.
 */
import { useHotkeys, type HotkeyHandler } from "../../../lib/hotkeys";
import { app } from "../../../lib/store";
import { patchStudio, studio, swapColor, toggleLayout } from "../state";
import { dom, editable, patchStage, stage, zoomFit, zoomStep, zoomTo } from "../stage/store";
import {
  busy,
  deleteSelection,
  duplicateSelection,
  enterSelectedGroup,
  escapeStage,
  groupSelection,
  nudge,
  paintTargets,
  selectAll,
  ungroupSelection,
} from "./actions";
import { cancelPick, picking } from "./view";
import { addCels } from "../layers/cels";

/** True when keyboard focus is on the stage (or nowhere in particular). */
function stageFocused(): boolean {
  const a = document.activeElement;
  if (!a || a === document.body || a === document.documentElement) return true;
  if (dom.root?.contains(a)) return true;
  return !!a.closest?.(".studio-tools, .studio-options");
}

/** Wrap a handler: only when the stage has focus, is editable and idle. */
function onStage(fn: () => void): HotkeyHandler {
  return () => {
    if (!stageFocused() || !editable() || busy()) return false;
    fn();
    return true;
  };
}

function brushSize(dir: 1 | -1): boolean {
  const tool = app.get().ui.tool;
  const step = (v: number) => {
    const d = v < 10 ? 1 : v < 50 ? 2 : v < 100 ? 5 : 10;
    return Math.max(1, Math.min(2000, Math.round(v + dir * d)));
  };
  if (tool === "brush") patchStudio((s) => ({ brush: { ...s.brush, size: step(s.brush.size) } }));
  else if (tool === "eraser") patchStudio((s) => ({ eraserSize: step(s.eraserSize) }));
  else if (tool === "ink") patchStudio((s) => ({ ink: { ...s.ink, size: step(s.ink.size) } }));
  else return false;
  return true;
}

function pointerOrCentre() {
  return stage.get().pointer ?? undefined;
}

/** Bind the stage shortcuts while the stage is mounted. */
export function useStageHotkeys(enabled: boolean): void {
  useHotkeys(
    {
      delete: onStage(() => void deleteSelection()),
      backspace: onStage(() => void deleteSelection()),
      "mod+d": onStage(() => void duplicateSelection()),
      "mod+g": onStage(() => void groupSelection()),
      // Frame by frame: a new drawing on the selected paint layer from the playhead on.
      "shift+n": () => {
        // Every selected paint layer (line and colour together), else none.
        const ids = paintTargets();
        if (ids.length === 0 || studio.get().view?.scene.kind !== "shot" || !stageFocused() || !editable() || busy()) return false;
        void addCels(ids);
        return true;
      },
      "mod+shift+g": onStage(() => void ungroupSelection()),
      "mod+a": onStage(selectAll),
      enter: () => {
        if (!stageFocused() || !editable() || busy() || app.get().ui.tool !== "select") return false;
        return enterSelectedGroup();
      },
      escape: () => {
        if (picking()) {
          cancelPick();
          return true;
        }
        if (stage.get().paintOffer) {
          patchStage({ paintOffer: null });
          return true;
        }
        if (!stageFocused() || busy()) return false;
        return escapeStage();
      },
      // The other of the last two colours used (line ↔ fill), as in most paint apps.
      x: () => stageFocused() && swapColor(),
      "[": () => brushSize(-1),
      "]": () => brushSize(1),
      "mod+0": () => {
        zoomFit();
      },
      "mod+;": () => {
        patchStudio((s) => ({ guides: !s.guides }));
      },
      "shift+c": () => stageFocused() && toggleLayout(),
      "mod+1": () => {
        zoomTo(1, pointerOrCentre());
      },
      "mod+=": () => {
        zoomStep(1, pointerOrCentre());
      },
      "mod++": () => {
        zoomStep(1, pointerOrCentre());
      },
      "mod+-": () => {
        zoomStep(-1, pointerOrCentre());
      },
      "mod+_": () => {
        zoomStep(-1, pointerOrCentre());
      },
      arrowleft: onStage(() => nudge(-1, 0)),
      arrowright: onStage(() => nudge(1, 0)),
      arrowup: onStage(() => nudge(0, -1)),
      arrowdown: onStage(() => nudge(0, 1)),
      "shift+arrowleft": onStage(() => nudge(-10, 0)),
      "shift+arrowright": onStage(() => nudge(10, 0)),
      "shift+arrowup": onStage(() => nudge(0, -10)),
      "shift+arrowdown": onStage(() => nudge(0, 10)),
    },
    { scope: "global", inputs: false, enabled },
  );
}

/** Keep the hover state clean when the stage unmounts. */
export function resetStageHover(): void {
  studio.update((s) => (s.hover === null ? s : { ...s, hover: null }));
}
