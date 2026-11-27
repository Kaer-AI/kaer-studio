/** Settings → Shortcuts: registered commands with shortcuts, plus the stage tools and fixed keys. */
import { useMemo } from "react";
import { useCommands } from "../../lib/commands";
import { Kbd } from "../../ui";

/** Keys that are not palette commands (stage tools, palette, editing). */
const FIXED: ReadonlyArray<{ group: string; rows: ReadonlyArray<{ title: string; combo: string | string[] }> }> = [
  {
    group: "Everywhere",
    rows: [
      { title: "Search and commands", combo: "mod+k" },
      { title: "Undo my last change", combo: "mod+z" },
      { title: "Redo", combo: ["mod+shift+z", "mod+y"] },
    ],
  },
  {
    group: "Stage tools",
    rows: [
      { title: "Select", combo: "v" },
      { title: "Hand", combo: "h" },
      { title: "Camera", combo: "c" },
      { title: "Pen", combo: "p" },
      { title: "Rectangle", combo: "r" },
      { title: "Ellipse", combo: "o" },
      { title: "Ink", combo: "i" },
      { title: "Text", combo: "t" },
      { title: "Brush", combo: "b" },
      { title: "Eraser", combo: "e" },
      { title: "Fill", combo: "g" },
      { title: "Eyedropper", combo: "k" },
      { title: "Zoom", combo: "z" },
      { title: "Brush size down / up", combo: ["[", "]"] },
      { title: "Last colour (line ↔ fill)", combo: "x" },
    ],
  },
  {
    group: "View",
    rows: [
      { title: "Zoom to fit", combo: "mod+0" },
      { title: "Zoom to 100%", combo: "mod+1" },
      { title: "Zoom in / out", combo: ["mod+=", "mod+-"] },
      { title: "Safe-area guides", combo: "mod+;" },
    ],
  },
  {
    group: "Animation",
    rows: [
      { title: "Play / pause", combo: "space" },
      { title: "Previous / next frame", combo: [",", "."] },
      { title: "Previous / next key", combo: ["<", ">"] },
      { title: "First / last frame (of the loop range)", combo: ["home", "end"] },
      { title: "New cel on the selected paint layers", combo: "shift+n" },
      { title: "Insert frame (hold longer)", combo: "f5" },
      { title: "Remove frame (hold shorter)", combo: "shift+f5" },
    ],
  },
  {
    group: "Film preview",
    rows: [
      { title: "Play / pause", combo: "space" },
      { title: "Previous / next frame", combo: ["arrowleft", "arrowright"] },
      { title: "Previous / next shot", combo: ["[", "]"] },
      { title: "Start / end of the film", combo: ["home", "end"] },
      { title: "Mute sound", combo: "m" },
      { title: "Close", combo: "escape" },
    ],
  },
];

const GROUP_ORDER = ["Everywhere", "Go to", "Project", "Edit", "Export", "Stage tools", "View", "Animation", "Film preview"];

/** Shortcuts list. */
export function ShortcutsSection() {
  const commands = useCommands();
  const groups = useMemo(() => {
    const map = new Map<string, Array<{ title: string; combo: string | string[] }>>();
    for (const g of FIXED) map.set(g.group, [...g.rows]);
    const fixedCombos = new Set(FIXED.flatMap((g) => g.rows.flatMap((r) => (Array.isArray(r.combo) ? r.combo : [r.combo]))));
    for (const c of commands) {
      if (!c.shortcut || fixedCombos.has(c.shortcut)) continue;
      const g = c.group ?? "Commands";
      const list = map.get(g) ?? [];
      if (!list.some((r) => r.title === c.title)) list.push({ title: c.title, combo: c.shortcut });
      map.set(g, list);
    }
    const rank = (g: string) => {
      const i = GROUP_ORDER.indexOf(g);
      return i < 0 ? GROUP_ORDER.length : i;
    };
    return [...map.entries()].sort((a, b) => rank(a[0]) - rank(b[0]) || a[0].localeCompare(b[0]));
  }, [commands]);

  return (
    <div className="st-keys">
      {groups.map(([group, rows]) => (
        <div key={group} className="st-keys__group">
          <h3 className="st-keys__title">{group}</h3>
          <dl className="st-keys__list">
            {rows.map((r) => (
              <div key={r.title} className="st-keys__row">
                <dt>{r.title}</dt>
                <dd>
                  {(Array.isArray(r.combo) ? r.combo : [r.combo]).map((c, i) => (
                    <span key={c} className="st-keys__combo">
                      {i > 0 && <span className="st-muted">or</span>}
                      <Kbd combo={c} />
                    </span>
                  ))}
                </dd>
              </div>
            ))}
          </dl>
        </div>
      ))}
      <p className="st-note">Stage tool keys work in the Studio while you are not typing.</p>
    </div>
  );
}
