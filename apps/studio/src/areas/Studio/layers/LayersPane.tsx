/**
 * Layers pane (docs/UI.md, Left pane): the open scene's node tree, top of the
 * list = top of the stack. 26 px rows with eye, lock, type glyph, name and the
 * agent dot; drag to reorder / reparent; context menu; keyboard navigation;
 * selection shared with the stage (lib/store). Every change is one `edit`.
 * Only the rows in or near view are mounted (ui/useWindow).
 */
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type DragEvent, type KeyboardEvent, type MouseEvent, type ReactNode } from "react";
import { Icon } from "../../../icons";
import { app, setSelection, toast, useUi } from "../../../lib/store";
import { Empty, GridLoader, IconButton, Menu, MenuItem, MenuSection, MenuSeparator, MenuSurface, TextInput, useWindow, type VirtualAnchor } from "../../../ui";
import { edit, studio, tool, useStudio, type SceneDoc } from "../state";
import { cameraValueAt, setPropOps, type EditOp } from "../inspect/anim";
import { glyphFor } from "../inspect/sections";
import { addCel, celAt, celsOf, showCelOps } from "./cels";
import { nextName, nextPaintName } from "../tools/actions";
import { ancestors, canDrop, dropZone, filterTree, flattenTree, inListOrder, moveOps, rangeIds, rangeStart, topmostOnly, type DropZone, type FilteredRows, type LayerRow } from "./tree";
import "./layers.css";
import { plural } from "../../../lib/format";

/** Row height (px): the CSS (--lyr-row-h) and the windowing math both use it. */
const ROW_H = 26;
/** Space above the first row (px): the tree's top padding (--lyr-top), where row 0 starts in the scroller. */
const TOP_PAD = 4;

/** A row's React key; a layer row's is its node id. */
const rowKey = (row: LayerRow) => (row.kind === "cels" ? `${row.id}:cels` : row.id);

/* ------------------------------------------------------------------ actions */

/** Ids from an edit/draw result's `created` (strings or `{id}` objects). */
function createdIds(data: unknown): string[] {
  const c = data && typeof data === "object" ? (data as { created?: unknown }).created : null;
  if (!Array.isArray(c)) return [];
  return c.map((x) => (typeof x === "string" ? x : x && typeof x === "object" && typeof (x as { id?: unknown }).id === "string" ? (x as { id: string }).id : "")).filter(Boolean);
}

/** What `draw` added: its new group (`{group, created_group}`), else the shapes (`ids`). */
function drawnIds(data: unknown): string[] {
  if (!data || typeof data !== "object") return [];
  const d = data as { group?: unknown; created_group?: unknown; ids?: unknown };
  if (d.created_group === true && typeof d.group === "string") return [d.group];
  if (Array.isArray(d.ids)) return d.ids.filter((x): x is string => typeof x === "string");
  return createdIds(data);
}

/** Ids to select once the next view (containing them) arrives. */
let pendingSelect: string[] | null = null;

async function run(ops: EditOp[], message: string, selectCreated = false): Promise<void> {
  if (ops.length === 0) return;
  const r = await edit(ops, message);
  if (r && selectCreated) {
    const ids = createdIds(r.data);
    if (ids.length) pendingSelect = ids;
  }
}

function selectedInScene(doc: SceneDoc): string[] {
  return inListOrder(
    doc,
    app.get().ui.selection.filter((id) => doc.nodes[id]),
  );
}

function deleteSelected(doc: SceneDoc): void {
  const ids = topmostOnly(doc, selectedInScene(doc));
  if (ids.length === 0) return;
  void run([{ op: "delete", targets: ids }], ids.length === 1 ? `Delete ${doc.nodes[ids[0]]?.name ?? "layer"}` : `Delete ${ids.length} layers`);
  setSelection([]);
}

function duplicateSelected(doc: SceneDoc): void {
  const ids = topmostOnly(doc, selectedInScene(doc));
  if (ids.length === 0) return;
  void run(
    ids.map((id) => ({ op: "duplicate", target: id })),
    ids.length === 1 ? `Duplicate ${doc.nodes[ids[0]]?.name ?? "layer"}` : `Duplicate ${ids.length} layers`,
    true,
  );
}

function groupSelected(doc: SceneDoc): void {
  const ids = topmostOnly(doc, selectedInScene(doc));
  if (ids.length === 0) return;
  void run([{ op: "group", targets: ids, name: nextName("Group") }], "Group layers", true);
}

function ungroupSelected(doc: SceneDoc): void {
  const groups = selectedInScene(doc).filter((id) => doc.nodes[id]?.type === "group");
  if (groups.length === 0) return;
  void run(groups.map((id) => ({ op: "ungroup", target: id })), groups.length === 1 ? "Ungroup" : `Ungroup ${groups.length} groups`);
}

function arrangeSelected(doc: SceneDoc, to: "forward" | "backward"): void {
  const ids = topmostOnly(doc, selectedInScene(doc));
  if (ids.length === 0) return;
  // Forward: move the top-most first so neighbours don't swap back.
  const ordered = to === "forward" ? ids : [...ids].reverse();
  void run(ordered.map((id) => ({ op: "move", target: id, to })), to === "forward" ? "Bring forward" : "Send backward");
}

async function saveSelected(doc: SceneDoc): Promise<void> {
  const ids = topmostOnly(doc, selectedInScene(doc));
  if (ids.length === 0) return;
  const name = ids.length === 1 ? doc.nodes[ids[0]]?.name || ids[0] : `${doc.nodes[ids[0]]?.name || ids[0]} + ${ids.length - 1}`;
  const r = await tool("library", { action: "save", targets: ids, name });
  if (r) toast(`Saved “${name}” to the library`, { tone: "ok" });
}

function setVisible(doc: SceneDoc, ids: string[], visible: boolean): void {
  const frame = studio.get().frame;
  void run(setPropOps(doc, ids, "visible", visible, frame), visible ? "Show layer" : "Hide layer");
}

function setLocked(ids: string[], locked: boolean): void {
  void run([ids.length === 1 ? { op: "update", target: ids[0], set: { locked } } : { op: "update", targets: ids, set: { locked } }], locked ? "Lock layer" : "Unlock layer");
}

function rename(id: string, name: string): void {
  void run([{ op: "update", target: id, set: { name } }], `Rename to ${name}`);
}

/* ------------------------------------------------------------------ add menu */

type AddKind = "paint" | "group" | "rect" | "ellipse" | "text" | "star" | "polygon" | "burst" | "speed_lines" | "bubble" | "arrow";

async function addLayer(kind: AddKind): Promise<void> {
  const s = studio.get();
  const doc = s.view?.scene;
  if (!doc) return;
  const cx = Math.round(cameraValueAt(doc, "x", s.frame));
  const cy = Math.round(cameraValueAt(doc, "y", s.frame));
  const unit = Math.round(Math.min(doc.width, doc.height) / 4);
  const fill = s.color;
  const create = (node: Record<string, unknown>, message: string) => run([{ op: "create", node }], message, true);
  const draw = async (shape: Record<string, unknown>) => {
    const r = await tool("draw", { shapes: [shape] });
    const ids = r ? drawnIds(r.data) : [];
    if (ids.length) pendingSelect = ids;
  };
  switch (kind) {
    case "paint":
      return create({ type: "paint", name: nextPaintName(), w: doc.width, h: doc.height }, "Add paint layer");
    case "group":
      return create({ type: "group", name: nextName("Group") }, "Add group");
    case "rect":
      return create({ type: "rect", name: nextName("Rectangle"), x: cx - unit / 2, y: cy - unit / 2, w: unit, h: unit, fill }, "Add rectangle");
    case "ellipse":
      return create({ type: "ellipse", name: nextName("Ellipse"), x: cx, y: cy, rx: unit / 2, ry: unit / 2, fill }, "Add ellipse");
    case "text":
      return create({ type: "text", name: "Text", text: "Text", x: cx, y: cy - s.text.size / 2, align: "middle", font: s.text.font, size: s.text.size, weight: s.text.weight, fill }, "Add text");
    case "star":
      return draw({ kind: "star", x: cx, y: cy, points: 5, r1: unit / 2, r2: unit / 4.6, fill });
    case "polygon":
      return draw({ kind: "polygon", x: cx, y: cy, sides: 6, r: unit / 2, fill });
    case "burst":
      return draw({ kind: "burst", x: cx, y: cy, rays: 24, r1: unit / 2, r2: unit * 1.4, fill });
    case "speed_lines":
      return draw({ kind: "speed_lines", x: cx, y: cy, count: 60, r1: unit, r2: Math.max(doc.width, doc.height) * 0.75, color: fill, width: 3 });
    case "bubble":
      return draw({ kind: "bubble", x: cx, y: cy, w: unit * 1.6, h: unit * 0.65, tail: [cx - unit * 0.4, cy + unit * 0.75], text: "…", fill: "#ffffff", stroke: "#111111" });
    case "arrow":
      return draw({ kind: "arrow", from: [cx - unit / 2, cy], to: [cx + unit / 2, cy], width: 6, fill });
  }
}

function AddMenu({ disabled }: { disabled: boolean }) {
  return (
    <Menu label="Add layer" placement="bottom-end" trigger={<IconButton icon="plus" label="Add layer" size="sm" disabled={disabled} />}>
      <MenuSection label="Layers">
        <MenuItem icon="paint-layer" onSelect={() => void addLayer("paint")}>
          Paint layer
        </MenuItem>
        <MenuItem icon="group" onSelect={() => void addLayer("group")}>
          Group
        </MenuItem>
      </MenuSection>
      <MenuSection label="Shapes">
        <MenuItem icon="rect" onSelect={() => void addLayer("rect")}>
          Rectangle
        </MenuItem>
        <MenuItem icon="ellipse" onSelect={() => void addLayer("ellipse")}>
          Ellipse
        </MenuItem>
        <MenuItem icon="text" onSelect={() => void addLayer("text")}>
          Text
        </MenuItem>
        <MenuItem icon="sparkle" onSelect={() => void addLayer("star")}>
          Star
        </MenuItem>
        <MenuItem icon="path" onSelect={() => void addLayer("polygon")}>
          Polygon
        </MenuItem>
        <MenuItem icon="sun" onSelect={() => void addLayer("burst")}>
          Burst
        </MenuItem>
        <MenuItem icon="zoom" onSelect={() => void addLayer("speed_lines")}>
          Speed lines
        </MenuItem>
        <MenuItem icon="comment" onSelect={() => void addLayer("bubble")}>
          Speech bubble
        </MenuItem>
        <MenuItem icon="chevron-right" onSelect={() => void addLayer("arrow")}>
          Arrow
        </MenuItem>
      </MenuSection>
    </Menu>
  );
}

/* ------------------------------------------------------------------ context menu */

function LayerMenu({ doc, onRename }: { doc: SceneDoc; onRename: () => void }) {
  const ids = selectedInScene(doc);
  const one = ids.length === 1;
  const hasGroup = ids.some((id) => doc.nodes[id]?.type === "group");
  return (
    <>
      <MenuSection>
        <MenuItem disabled={!one} shortcut="enter" onSelect={onRename}>
          Rename
        </MenuItem>
        <MenuItem icon="copy" shortcut="mod+d" onSelect={() => duplicateSelected(doc)}>
          Duplicate
        </MenuItem>
      </MenuSection>
      <MenuSeparator />
      <MenuSection>
        <MenuItem icon="group" shortcut="mod+g" onSelect={() => groupSelected(doc)}>
          Group
        </MenuItem>
        <MenuItem disabled={!hasGroup} shortcut="mod+shift+g" onSelect={() => ungroupSelected(doc)}>
          Ungroup
        </MenuItem>
        <MenuItem icon="chevron-up" shortcut="mod+]" onSelect={() => arrangeSelected(doc, "forward")}>
          Bring forward
        </MenuItem>
        <MenuItem icon="chevron-down" shortcut="mod+[" onSelect={() => arrangeSelected(doc, "backward")}>
          Send backward
        </MenuItem>
      </MenuSection>
      <MenuSeparator />
      <MenuSection>
        <MenuItem icon="library" onSelect={() => void saveSelected(doc)}>
          Save to library
        </MenuItem>
        <MenuItem icon="trash" danger shortcut="backspace" onSelect={() => deleteSelected(doc)}>
          Delete
        </MenuItem>
      </MenuSection>
    </>
  );
}

/* ------------------------------------------------------------------ row */

interface RowProps {
  row: LayerRow;
  doc: SceneDoc;
  selected: boolean;
  focused: boolean;
  renaming: boolean;
  drop: DropZone | null;
  agent: { name: string; color: string } | null;
  onSelect: (id: string, e: MouseEvent) => void;
  onToggle: (id: string) => void;
  onRenameStart: (id: string) => void;
  onRenameEnd: (id: string, name: string | null) => void;
  onContext: (id: string, e: MouseEvent) => void;
  onDragStart: (id: string, e: DragEvent) => void;
  onDragOver: (row: LayerRow, e: DragEvent<HTMLDivElement>) => void;
  onDrop: (e: DragEvent) => void;
  /** Focus landed in the row (it or a control in it), by row key. */
  onFocusRow: (key: string) => void;
  rowRef: (id: string, el: HTMLDivElement | null) => void;
}

function RenameInput({ initial, onDone }: { initial: string; onDone: (name: string | null) => void }) {
  const [v, setV] = useState(initial);
  const done = useRef(false);
  const finish = (name: string | null) => {
    if (done.current) return;
    done.current = true;
    onDone(name);
  };
  return (
    <input
      className="lyr-rename"
      aria-label="Layer name"
      value={v}
      autoFocus
      onFocus={(e) => e.currentTarget.select()}
      onChange={(e) => setV(e.target.value)}
      onClick={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Enter") finish(v.trim() || null);
        else if (e.key === "Escape") finish(null);
      }}
      onBlur={() => finish(v.trim() || null)}
    />
  );
}

function CelRow({ row, doc, onFocusRow }: { row: LayerRow; doc: SceneDoc; onFocusRow: (key: string) => void }) {
  const frame = useStudio((s) => s.frame);
  const cels = celsOf(row.node).length;
  // The drawing shown at the playhead (`cel` may be keyed: it holds from key to key).
  const cel = celAt(doc, row.node, frame);
  const step = (d: number) => {
    const next = (cel + d + cels) % cels;
    // From the playhead on: earlier frames keep their drawing.
    void run(showCelOps(doc, row.node, frame, next), `Show cel ${next + 1}${doc.kind === "shot" && frame > 0 ? ` from frame ${frame}` : ""}`);
  };
  return (
    <div className="lyr-row lyr-row--cels" style={{ "--depth": row.depth } as CSSProperties} role="none" onFocus={() => onFocusRow(rowKey(row))}>
      <span className="lyr-row__lead" />
      <span className="lyr-row__indent" />
      <span className="lyr-cels mono" title={`Drawing ${cel + 1} of ${cels} shows at frame ${frame}`}>
        cel {cel + 1}/{cels}
      </span>
      <span className="lyr-cels__step">
        {cels > 1 && (
          <>
            <IconButton size="sm" icon="chevron-left" iconSize={12} label="Previous cel" onClick={() => step(-1)} />
            <IconButton size="sm" icon="chevron-right" iconSize={12} label="Next cel" onClick={() => step(1)} />
          </>
        )}
        {doc.kind === "shot" && (
          <>
            <IconButton size="sm" icon="plus" iconSize={12} label={`New cel from frame ${frame}`} shortcut="shift+n" onClick={() => void addCel(row.id)} />
            <IconButton size="sm" icon="copy" iconSize={12} label={`Copy this drawing to a new cel from frame ${frame}`} onClick={() => void addCel(row.id, true)} />
          </>
        )}
      </span>
    </div>
  );
}

function LayerRowView({ row, doc, selected, focused, renaming, drop, agent, onSelect, onToggle, onRenameStart, onRenameEnd, onContext, onDragStart, onDragOver, onDrop, onFocusRow, rowRef }: RowProps) {
  const n = row.node;
  const hidden = n.visible === false;
  const locked = n.locked === true;
  return (
    <div
      ref={(el) => rowRef(row.id, el)}
      className="lyr-row"
      role="treeitem"
      aria-level={row.depth + 1}
      aria-setsize={row.size}
      aria-posinset={row.pos}
      aria-selected={selected}
      aria-expanded={row.branch ? row.expanded : undefined}
      aria-label={n.name || n.id}
      tabIndex={focused ? 0 : -1}
      data-selected={selected ? "" : undefined}
      data-hidden={hidden ? "" : undefined}
      data-drop={drop ?? undefined}
      data-match={row.match === false ? "context" : undefined}
      draggable={!renaming && row.match === undefined}
      style={{ "--depth": row.depth } as CSSProperties}
      onClick={(e) => onSelect(row.id, e)}
      onDoubleClick={() => onRenameStart(row.id)}
      onContextMenu={(e) => onContext(row.id, e)}
      onDragStart={(e) => onDragStart(row.id, e)}
      onDragOver={(e) => onDragOver(row, e)}
      onDrop={onDrop}
      onFocus={() => onFocusRow(row.id)}
    >
      <span className="lyr-row__lead">
        <button
          type="button"
          className="lyr-btn"
          data-on={hidden ? "" : undefined}
          tabIndex={-1}
          aria-label={hidden ? `Show ${n.name}` : `Hide ${n.name}`}
          title={hidden ? "Show" : "Hide"}
          onClick={(e) => {
            e.stopPropagation();
            setVisible(doc, selected ? selectedInScene(doc) : [row.id], hidden);
          }}
        >
          <Icon name={hidden ? "eye-off" : "eye"} size={14} />
        </button>
        <button
          type="button"
          className="lyr-btn lyr-btn--lock"
          data-on={locked ? "" : undefined}
          tabIndex={-1}
          aria-label={locked ? `Unlock ${n.name}` : `Lock ${n.name}`}
          title={locked ? "Unlock" : "Lock"}
          onClick={(e) => {
            e.stopPropagation();
            setLocked(selected ? selectedInScene(doc) : [row.id], !locked);
          }}
        >
          <Icon name={locked ? "lock" : "unlock"} size={13} />
        </button>
      </span>
      <span className="lyr-row__indent" />
      {row.branch ? (
        <button
          type="button"
          className="lyr-twisty"
          tabIndex={-1}
          aria-label={row.expanded ? "Collapse" : "Expand"}
          onClick={(e) => {
            e.stopPropagation();
            onToggle(row.id);
          }}
        >
          <Icon name={row.expanded ? "chevron-down" : "chevron-right"} size={12} />
        </button>
      ) : (
        <span className="lyr-twisty" />
      )}
      <Icon name={glyphFor(n.type)} size={14} className="lyr-glyph" />
      {renaming ? (
        <RenameInput initial={n.name || n.id} onDone={(name) => onRenameEnd(row.id, name)} />
      ) : (
        <span className="lyr-name truncate">{n.name || n.id}</span>
      )}
      {agent && <span className="lyr-agent" style={{ background: agent.color }} title={`Last changed by ${agent.name}`} aria-label={`Last changed by ${agent.name}`} />}
    </div>
  );
}

/* ------------------------------------------------------------------ tree */

/** The tree inside `scroller` (the pane body), windowed to the rows in or near view. */
function LayerTree({ doc, scroller, filtered }: { doc: SceneDoc; scroller: HTMLElement | null; filtered: FilteredRows | null }) {
  const selection = useUi((u) => u.selection);
  const touchedBy = useStudio((s) => s.touchedBy);
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());
  const [focusId, setFocusId] = useState<string | null>(null);
  // Row (key) that last had DOM focus, kept mounted: if it unmounted, focus would fall to
  // the page, where arrows and Delete act on the stage.
  const [focusKey, setFocusKey] = useState<string | null>(null);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  // `source`: the dragged row, kept mounted so its dragend still reaches the tree.
  const [drag, setDrag] = useState<{ ids: string[]; source: string; over: { id: string | null; zone: DropZone } | null } | null>(null);
  const anchor = useRef<string | null>(null);
  const rowEls = useRef(new Map<string, HTMLDivElement>());
  // Row to focus once mounted (keyboard moved to a row outside the window).
  const wantFocus = useRef<string | null>(null);
  const treeRef = useRef<HTMLDivElement | null>(null);
  const selSet = useMemo(() => new Set(selection), [selection]);

  // Selected nodes inside collapsed groups (from the stage): open their ancestors.
  useEffect(() => {
    const need: string[] = [];
    for (const id of selection) for (const a of ancestors(doc, id)) if (!expanded.has(a)) need.push(a);
    if (need.length) setExpanded((e) => new Set([...e, ...need]));
    // `expanded` is read, not tracked: collapsing a group by hand must stick.
  }, [selection, doc]);

  // Created nodes become the selection once they are in the view.
  useEffect(() => {
    if (!pendingSelect) return;
    const ids = pendingSelect.filter((id) => doc.nodes[id]);
    if (ids.length === 0) return;
    pendingSelect = null;
    setSelection(topmostOnly(doc, ids));
  }, [doc]);

  // A filter shows its matches instead (no reordering there: hidden siblings would make drops a guess).
  const rows = useMemo(() => filtered?.rows ?? flattenTree(doc, expanded), [filtered, doc, expanded]);
  const nodeRows = useMemo(() => rows.filter((r) => r.kind === "node"), [rows]);
  /** Row key → index in `rows` (a layer row's key is its node id). */
  const indexOf = useMemo(() => {
    const m = new Map<string, number>();
    rows.forEach((r, i) => m.set(rowKey(r), i));
    return m;
  }, [rows]);
  const current = focusId && nodeRows.some((r) => r.id === focusId) ? focusId : selection.find((id) => nodeRows.some((r) => r.id === id)) ?? nodeRows[0]?.id ?? null;

  // Mounted wherever they are: the tab stop, the focused row, the rename field, the drag source.
  const pinned: number[] = [];
  for (const key of [current, focusKey, renaming, drag?.source]) {
    const i = key ? indexOf.get(key) : undefined;
    if (i !== undefined) pinned.push(i);
  }
  const win = useWindow({ scroller, count: rows.length, rowHeight: ROW_H, offset: TOP_PAD, pinned, keyAt: (i) => rowKey(rows[i]) });
  const { scrollToIndex } = win;

  // Bring the first selected row into view when the selection changes elsewhere
  // (by index: it may not be mounted; before paint, so its rows mount with it).
  // Once per selection: a row not listed yet (its group opens after this render)
  // is revealed when it appears, but later list changes (edits, agents, a frame
  // step: each brings a new scene object) leave the scroll where the person put it.
  const revealed = useRef<{ selection: string[]; scrollToIndex: typeof scrollToIndex } | null>(null);
  // Leaving a filter: bring the selection (often matches just picked) into view in the
  // full list, and make its first layer the tab stop, where the keyboard carries on.
  const wasFiltered = useRef(filtered !== null);
  useLayoutEffect(() => {
    if (wasFiltered.current && !filtered) {
      revealed.current = null;
      const first = selection.find((id) => doc.nodes[id]);
      if (first) setFocusId(first);
    }
    wasFiltered.current = filtered !== null;
    // Only the filter's coming and going matters here; the selection is read as it is then.
  }, [filtered]);
  useLayoutEffect(() => {
    const first = selection[0];
    const done = revealed.current;
    if (!first || (done && done.selection === selection && done.scrollToIndex === scrollToIndex)) return;
    const i = indexOf.get(first);
    if (i === undefined) return;
    revealed.current = { selection, scrollToIndex };
    scrollToIndex(i);
  }, [selection, rows, scrollToIndex]);

  // A row reached by keyboard from outside the window is mounted now: focus it.
  useLayoutEffect(() => {
    const id = wantFocus.current;
    if (!id) return;
    wantFocus.current = null;
    rowEls.current.get(id)?.focus({ preventScroll: true });
  });

  const toggle = (id: string) =>
    setExpanded((e) => {
      const n = new Set(e);
      if (n.has(id)) n.delete(id);
      else n.add(id);
      return n;
    });

  const select = (id: string, e: { shiftKey: boolean; metaKey: boolean; ctrlKey: boolean }) => {
    setFocusId(id);
    const from = e.shiftKey ? rangeStart(anchor.current, selection) : null;
    if (from) {
      anchor.current = from;
      setSelection(rangeIds(rows, from, id));
      return;
    }
    if (e.metaKey || e.ctrlKey) {
      anchor.current = id;
      setSelection(selSet.has(id) ? selection.filter((x) => x !== id) : [...selection, id]);
      return;
    }
    anchor.current = id;
    setSelection([id]);
  };

  /** Move focus to a row: scroll it into view by index, then focus it (now, or once it mounts). */
  const focusRow = (id: string) => {
    setFocusId(id);
    const i = indexOf.get(id);
    if (i === undefined) return;
    scrollToIndex(i);
    const el = rowEls.current.get(id);
    if (el) el.focus({ preventScroll: true });
    else wantFocus.current = id;
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (renaming) return;
    const i = nodeRows.findIndex((r) => r.id === current);
    const row = nodeRows[i];
    const mod = e.metaKey || e.ctrlKey;
    const move = (j: number) => {
      const next = nodeRows[Math.max(0, Math.min(nodeRows.length - 1, j))];
      if (!next) return;
      e.preventDefault();
      const from = e.shiftKey ? rangeStart(anchor.current, selection) : null;
      if (from) {
        anchor.current = from;
        setSelection(rangeIds(rows, from, next.id));
      } else {
        anchor.current = next.id;
        setSelection([next.id]);
      }
      focusRow(next.id);
    };
    switch (e.key) {
      case "ArrowDown":
        return move(i + 1);
      case "ArrowUp":
        return move(i - 1);
      case "Home":
        return move(0);
      case "End":
        return move(nodeRows.length - 1);
      case "ArrowRight":
        if (row?.branch && !row.expanded) {
          e.preventDefault();
          toggle(row.id);
        } else if (row?.branch) move(i + 1);
        return;
      case "ArrowLeft":
        if (row?.branch && row.expanded) {
          e.preventDefault();
          toggle(row.id);
        } else if (row?.parent) {
          e.preventDefault();
          anchor.current = row.parent;
          setSelection([row.parent]);
          focusRow(row.parent);
        }
        return;
      case "Enter":
        if (row) {
          e.preventDefault();
          setRenaming(row.id);
        }
        return;
      case "Escape":
        if (selection.length) {
          e.preventDefault();
          setSelection([]);
        }
        return;
      case "Delete":
      case "Backspace":
        e.preventDefault();
        deleteSelected(doc);
        return;
      default:
        break;
    }
    if (mod && e.key.toLowerCase() === "d") {
      e.preventDefault();
      duplicateSelected(doc);
    } else if (mod && e.key.toLowerCase() === "g") {
      e.preventDefault();
      if (e.shiftKey) ungroupSelected(doc);
      else groupSelected(doc);
    } else if (mod && e.key === "]") {
      e.preventDefault();
      arrangeSelected(doc, "forward");
    } else if (mod && e.key === "[") {
      e.preventDefault();
      arrangeSelected(doc, "backward");
    } else if (mod && e.key.toLowerCase() === "a") {
      e.preventDefault();
      setSelection(filtered ? topmostOnly(doc, nodeRows.filter((r) => r.match).map((r) => r.id)) : nodeRows.filter((r) => r.depth === 0).map((r) => r.id));
    }
  };

  const onContext = (id: string, e: MouseEvent) => {
    e.preventDefault();
    if (!selSet.has(id)) {
      anchor.current = id;
      setSelection([id]);
    }
    setFocusId(id);
    setMenu({ x: e.clientX, y: e.clientY });
  };

  const onDragStart = (id: string, e: DragEvent) => {
    const ids = selSet.has(id) ? selectedInScene(doc) : [id];
    e.dataTransfer.effectAllowed = "move";
    e.dataTransfer.setData("text/plain", ids.join(","));
    setDrag({ ids, source: id, over: null });
  };
  const onDragOver = (row: LayerRow, e: DragEvent<HTMLDivElement>) => {
    if (!drag) return;
    const r = e.currentTarget.getBoundingClientRect();
    const zone = dropZone(row, e.clientY - r.top, r.height);
    if (!canDrop(doc, drag.ids, row.id, zone)) {
      if (drag.over) setDrag({ ...drag, over: null });
      return;
    }
    e.preventDefault();
    e.dataTransfer.dropEffect = "move";
    if (drag.over?.id !== row.id || drag.over.zone !== zone) setDrag({ ...drag, over: { id: row.id, zone } });
  };
  const onDragOverEnd = (e: DragEvent<HTMLDivElement>) => {
    if (!drag || e.target !== e.currentTarget) return;
    e.preventDefault();
    if (drag.over?.id !== null) setDrag({ ...drag, over: { id: null, zone: "after" } });
  };
  const onDrop = (e: DragEvent) => {
    e.preventDefault();
    e.stopPropagation();
    const d = drag;
    setDrag(null);
    if (!d?.over) return;
    const ops = moveOps(doc, d.ids, d.over.id, d.over.zone);
    if (d.over.zone === "inside" && d.over.id) setExpanded((x) => new Set([...x, d.over!.id!]));
    void run(ops, d.ids.length === 1 ? `Move ${doc.nodes[d.ids[0]]?.name ?? "layer"}` : `Move ${d.ids.length} layers`);
  };

  const menuAnchor: VirtualAnchor | null = menu ? { getBoundingClientRect: () => ({ left: menu.x, top: menu.y, width: 0, height: 0 }), contextElement: treeRef.current ?? undefined } : null;

  return (
    <div
      ref={treeRef}
      className="lyr-tree"
      role="tree"
      aria-label="Layers"
      aria-multiselectable="true"
      onKeyDown={onKeyDown}
      onDragOver={onDragOverEnd}
      onDrop={onDrop}
      onDragEnd={() => setDrag(null)}
      onClick={(e) => {
        if (e.target === e.currentTarget) setSelection([]);
      }}
      data-dragging={drag ? "" : undefined}
      data-drop-end={drag?.over && drag.over.id === null ? "" : undefined}
      style={{ "--lyr-row-h": `${ROW_H}px`, "--lyr-top": `${TOP_PAD}px` } as CSSProperties}
    >
      {win.items.map((it) => {
        // Unmounted rows: one block per run, so the scroll height stays the full list's.
        if (typeof it !== "number") return <div key={it.key} className="lyr-gap" style={{ height: it.height }} aria-hidden="true" />;
        const row = rows[it];
        return row.kind === "cels" ? (
          <CelRow key={rowKey(row)} row={row} doc={doc} onFocusRow={setFocusKey} />
        ) : (
          <LayerRowView
            key={row.id}
            row={row}
            doc={doc}
            selected={selSet.has(row.id)}
            focused={row.id === current}
            renaming={renaming === row.id}
            drop={drag?.over?.id === row.id ? drag.over.zone : null}
            agent={touchedBy[row.id] ?? null}
            onSelect={(id, e) => select(id, e)}
            onToggle={toggle}
            onRenameStart={(id) => setRenaming(id)}
            onRenameEnd={(id, name) => {
              setRenaming(null);
              if (name && name !== (doc.nodes[id]?.name ?? "")) rename(id, name);
              requestAnimationFrame(() => rowEls.current.get(id)?.focus({ preventScroll: true }));
            }}
            onContext={onContext}
            onDragStart={onDragStart}
            onDragOver={onDragOver}
            onDrop={onDrop}
            onFocusRow={setFocusKey}
            rowRef={(id, el) => {
              if (el) rowEls.current.set(id, el);
              else rowEls.current.delete(id);
            }}
          />
        );
      })}
      {menu && menuAnchor && (
        <MenuSurface open anchor={menuAnchor} joined={false} label="Layer actions" initialFocus="menu" onClose={() => setMenu(null)}>
          <LayerMenu
            doc={doc}
            onRename={() => {
              const id = selectedInScene(doc)[0];
              if (id) setRenaming(id);
            }}
          />
        </MenuSurface>
      )}
    </div>
  );
}

/* ------------------------------------------------------------------ pane */

/** Tab-panel attributes for the pane's body (when the pane's head holds tabs). */
export type PanelProps = { role: "tabpanel"; id: string; "aria-labelledby": string; tabIndex?: number };

/** Left pane: the layer tree of the open scene (`tabs` replace the title in the head). */
export function LayersPane({ tabs, panel }: { tabs?: ReactNode; panel?: PanelProps } = {}) {
  const doc = useStudio((s) => s.view?.scene ?? null);
  const loading = useStudio((s) => s.loading && !s.view);
  const error = useStudio((s) => (s.view ? null : s.error));
  const count = useStudio((s) => (s.view ? Object.keys(s.view.scene.nodes).length : 0));
  const selCount = useUi((u) => u.selection.length);
  // The body scrolls the tree; held in state so the tree's window attaches once it exists.
  const [body, setBody] = useState<HTMLDivElement | null>(null);
  // Layer filter (the search button, or ⌘F in the pane): virtual rows are out of reach of
  // the browser's find, and big scenes need a way to a layer by name. Escape clears it.
  const [filterOpen, setFilterOpen] = useState(false);
  const [query, setQuery] = useState("");
  // A filter belongs to the scene it was typed in: another scene or project opens unfiltered
  // (else a new project's layers hide behind "No layers match").
  const viewKey = useStudio((s) => s.viewKey);
  const [filterScene, setFilterScene] = useState(viewKey);
  if (filterScene !== viewKey) {
    setFilterScene(viewKey);
    setFilterOpen(false);
    setQuery("");
  }
  const filterInput = useRef<HTMLInputElement | null>(null);
  const filtered = useMemo(() => (doc && query.trim() ? filterTree(doc, query) : null), [doc, query]);
  // After the commit (a timer, not a frame: frames stop in a hidden window).
  const openFilter = () => {
    setFilterOpen(true);
    setTimeout(() => filterInput.current?.select(), 0);
  };
  const closeFilter = (refocus: boolean) => {
    setFilterOpen(false);
    setQuery("");
    // The tree's tab stop (the focused or first selected layer) is always mounted.
    if (refocus) setTimeout(() => body?.querySelector<HTMLElement>('[role="treeitem"][tabindex="0"]')?.focus({ preventScroll: true }), 0);
  };
  return (
    <div
      className="pane lyr"
      onKeyDown={(e) => {
        if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "f" && doc) {
          e.preventDefault();
          openFilter();
        }
      }}
    >
      <div className="pane__head">
        {tabs ?? <span className="pane__title">Layers</span>}
        {doc && count > 0 && (
          <span className="lyr-count mono" aria-label={`${plural(count, "layer")}${selCount ? `, ${selCount} selected` : ""}`}>
            {selCount ? `${selCount}/` : ""}
            {count}
          </span>
        )}
        <IconButton
          icon="search"
          label="Filter layers"
          shortcut="mod+f"
          size="sm"
          active={filterOpen}
          disabled={!doc}
          onClick={() => (filterOpen ? closeFilter(false) : openFilter())}
        />
        <AddMenu disabled={!doc} />
      </div>
      {filterOpen && doc && (
        <div className="lyr-filter">
          <TextInput
            ref={filterInput}
            size="sm"
            variant="sunken"
            icon="search"
            placeholder="Filter by name or id"
            aria-label="Filter layers"
            aria-describedby="lyr-filter-count"
            autoFocus
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                e.stopPropagation();
                closeFilter(true);
              } else if (e.key === "Enter" && filtered && filtered.matches > 0) {
                // Select every match (then act on them all: hide, move, group).
                e.preventDefault();
                setSelection(topmostOnly(doc, filtered.rows.filter((r) => r.match).map((r) => r.id)));
              }
            }}
            trailing={
              query.trim() ? (
                <span id="lyr-filter-count" className="lyr-filter__count mono" aria-live="polite">
                  {filtered ? plural(filtered.matches, "match", "matches") : ""}
                </span>
              ) : undefined
            }
          />
        </div>
      )}
      <div ref={setBody} className="pane__body lyr-body" {...panel}>
        {doc ? (
          doc.roots.length > 0 ? (
            <>
              {filtered && filtered.matches === 0 && <Empty size="sm" icon="search" title="No layers match" description={`Nothing named “${query.trim()}”. Escape clears the filter.`} />}
              <LayerTree key={doc.id} doc={doc} scroller={body} filtered={filtered} />
            </>
          ) : (
            <Empty size="sm" icon="layers" title="No layers yet" description="Draw on the stage, add one with +, or ask an agent to block in the scene." />
          )
        ) : loading ? (
          <div className="lyr-center">
            <GridLoader label="Loading layers" />
          </div>
        ) : error ? (
          <Empty size="sm" icon="warning" title="Couldn't load layers" description={error} />
        ) : (
          <Empty size="sm" icon="layers" title="No scene open" description="Pick a scene from the breadcrumb to see its layers." />
        )}
      </div>
    </div>
  );
}
