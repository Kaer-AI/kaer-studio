/**
 * The vertical tool strip on the left of the stage. Single-key shortcuts are
 * bound while the Studio is mounted (never while typing). On a short stage it
 * folds into 2–4 columns so every tool stays above the zoom chip.
 */
import { useLayoutEffect, useRef, useState, type KeyboardEvent, type RefObject } from "react";
import { useHotkeys } from "../../../lib/hotkeys";
import { setTool, useUi } from "../../../lib/store";
import { IconButton } from "../../../ui";
import { STUDIO_TOOLS } from "./catalog";
import { stripColumns } from "./stripLayout";
import "./tools.css";

const GROUPS = STUDIO_TOOLS.map((t) => t.group);
/** Space kept clear under the strip when the stage has no zoom chip. */
const BOTTOM_ROOM = 44;

/** Columns that fit the stage under the strip, re-checked as the stage resizes. */
function useStripColumns(ref: RefObject<HTMLDivElement | null>): number {
  const [cols, setCols] = useState(1);
  useLayoutEffect(() => {
    const el = ref.current;
    const stage = el?.offsetParent as HTMLElement | null;
    if (!el || !stage) return;
    const fit = () => {
      const btn = el.querySelector("button");
      const row = (btn?.offsetHeight || 28) + 2;
      const box = stage.getBoundingClientRect();
      const top = el.getBoundingClientRect().top - box.top;
      const zoom = stage.querySelector<HTMLElement>(".st-zoom")?.getBoundingClientRect();
      const bottom = zoom && zoom.height > 0 ? box.bottom - zoom.top + 8 : BOTTOM_ROOM;
      const room = box.height - top - bottom;
      setCols(stripColumns(GROUPS, room, { row, sep: 7, pad: 10 }));
    };
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(stage);
    return () => ro.disconnect();
  }, [ref]);
  return cols;
}

/** Tool strip (role toolbar, arrow keys move between tools). */
export function ToolStrip() {
  const tool = useUi((u) => u.tool);
  const ref = useRef<HTMLDivElement>(null);
  const cols = useStripColumns(ref);
  useHotkeys(Object.fromEntries(STUDIO_TOOLS.map((t) => [t.key, () => setTool(t.id)])), { scope: "global" });
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const btns = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>("button"));
    const i = btns.indexOf(document.activeElement as HTMLButtonElement);
    if (i < 0) return;
    e.preventDefault();
    btns[(i + (e.key === "ArrowDown" ? 1 : btns.length - 1)) % btns.length]?.focus();
  };
  return (
    <div
      ref={ref}
      className="studio-tools"
      data-cols={cols > 1 ? cols : undefined}
      style={cols > 1 ? { gridTemplateColumns: `repeat(${cols}, auto)` } : undefined}
      role="toolbar"
      aria-label="Tools"
      aria-orientation="vertical"
      onKeyDown={onKeyDown}
    >
      {STUDIO_TOOLS.map((t, i) => (
        <div key={t.id} style={{ display: "contents" }}>
          {i > 0 && STUDIO_TOOLS[i - 1].group !== t.group && <div className="studio-tools__sep" role="separator" />}
          <IconButton
            icon={t.icon}
            label={t.label}
            shortcut={t.key}
            active={tool === t.id}
            tone="neutral"
            tooltipPlacement="right"
            tabIndex={tool === t.id ? 0 : -1}
            onClick={() => setTool(t.id)}
          />
        </div>
      ))}
    </div>
  );
}
