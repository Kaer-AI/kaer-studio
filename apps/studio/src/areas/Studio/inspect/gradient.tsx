/**
 * Gradient editor for fills: a stop bar (drag stops, click the bar to add one,
 * Delete removes the selected stop), the selected stop's colour and offset, and
 * the direction (linear angle) or centre/radius (radial). One edit per change.
 */
import { useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from "react";
import { ColorField, IconButton, NumberField } from "../../../ui";
import { interpolate } from "./anim";
import { asNumber, type Binding } from "./bindings";
import { Row, useDraft } from "./fields";

/** A gradient fill as the scene stores it (docs/SCENE.md, Gradients). */
export interface GradientValue {
  type?: "linear" | "radial";
  stops: [number, string][];
  units?: string;
  spread?: string;
  x1?: number;
  y1?: number;
  x2?: number;
  y2?: number;
  cx?: number;
  cy?: number;
  r?: number;
  [extra: string]: unknown;
}

/** Normalise stops (`[offset, colour]` or `{offset, colour}`) sorted by offset. */
function normStops(raw: unknown): [number, string][] {
  if (!Array.isArray(raw)) return [];
  const out: [number, string][] = [];
  for (const s of raw) {
    if (Array.isArray(s) && typeof s[0] === "number" && typeof s[1] === "string") out.push([s[0], s[1]]);
    else if (s && typeof s === "object" && typeof (s as { offset?: unknown }).offset === "number") {
      const o = s as { offset: number; color?: unknown };
      out.push([o.offset, typeof o.color === "string" ? o.color : "#000000"]);
    }
  }
  return out.sort((a, b) => a[0] - b[0]);
}

/** True for a gradient object (`{type, stops}`). */
export function isGradient(v: unknown): v is GradientValue {
  return typeof v === "object" && v !== null && !Array.isArray(v) && Array.isArray((v as { stops?: unknown }).stops);
}

function cssGradient(stops: [number, string][]): string {
  if (stops.length === 0) return "transparent";
  return `linear-gradient(90deg, ${stops.map(([o, c]) => `${c} ${(o * 100).toFixed(1)}%`).join(", ")})`;
}

/** Colour at an offset (for a new stop), from the neighbouring stops. */
function colorAt(stops: [number, string][], t: number): string {
  if (stops.length === 0) return "#000000";
  if (t <= stops[0][0]) return stops[0][1];
  for (let i = 0; i < stops.length - 1; i += 1) {
    const [a, ca] = stops[i];
    const [b, cb] = stops[i + 1];
    if (t <= b) {
      const v = interpolate(ca, cb, b > a ? (t - a) / (b - a) : 0);
      return typeof v === "string" ? v : ca;
    }
  }
  return stops[stops.length - 1][1];
}

const round3 = (n: number) => Math.round(n * 1000) / 1000;

/** Linear angle in degrees (0 = left → right, 90 = top → bottom), box units. */
function angleOf(g: GradientValue): number {
  const dx = (g.x2 ?? 0) - (g.x1 ?? 0);
  const dy = (g.y2 ?? 1) - (g.y1 ?? 0);
  const a = (Math.atan2(dy, dx) * 180) / Math.PI;
  return Math.round(((a % 360) + 360) % 360);
}

function withAngle(g: GradientValue, deg: number): GradientValue {
  const r = (deg * Math.PI) / 180;
  const c = Math.cos(r) / 2;
  const s = Math.sin(r) / 2;
  return { ...g, x1: round3(0.5 - c), y1: round3(0.5 - s), x2: round3(0.5 + c), y2: round3(0.5 + s) };
}

/** The gradient editor rows (inside the Fill section). */
export function GradientEditor({ b }: { b: Binding }) {
  const server = isGradient(b.value) ? b.value : null;
  const [draft, setDraft] = useDraft<GradientValue | null>(server);
  const g = draft ?? server;
  const [sel, setSel] = useState(0);
  const bar = useRef<HTMLDivElement | null>(null);
  // While a stop is dragged, its own unsorted list is the source of truth so the
  // dragged index keeps pointing at the same stop when it crosses a neighbour.
  const drag = useRef<{ index: number; moved: boolean; stops: [number, string][] } | null>(null);
  if (!g) return null;
  const stops = drag.current ? drag.current.stops : normStops(g.stops);
  const barStops = drag.current ? [...stops].sort((a, c) => a[0] - c[0]) : stops;
  const selected = Math.min(sel, stops.length - 1);
  const box = g.units !== "user";

  const commit = (next: GradientValue) => {
    setDraft(next);
    void b.commit({ ...next, stops: normStops(next.stops) }).then((ok) => {
      if (!ok) setDraft(undefined);
    });
  };
  const setStops = (next: [number, string][], live = false) => {
    const v = { ...g, stops: next };
    if (live) setDraft(v);
    else commit(v);
  };
  const offsetFromPointer = (clientX: number) => {
    const r = bar.current?.getBoundingClientRect();
    if (!r || r.width <= 0) return 0;
    return round3(Math.min(1, Math.max(0, (clientX - r.left) / r.width)));
  };

  const onBarPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || e.target !== e.currentTarget) return;
    const t = offsetFromPointer(e.clientX);
    const next = [...stops, [t, colorAt(stops, t)] as [number, string]].sort((a, c) => a[0] - c[0]);
    setSel(next.findIndex((s) => s[0] === t));
    setStops(next);
  };
  const onStopPointerDown = (i: number) => (e: PointerEvent<HTMLButtonElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    e.currentTarget.focus();
    setSel(i);
    drag.current = { index: i, moved: false, stops: stops.map((s) => [s[0], s[1]] as [number, string]) };
  };
  const onStopPointerMove = (e: PointerEvent<HTMLButtonElement>) => {
    const d = drag.current;
    if (!d) return;
    d.moved = true;
    d.stops = d.stops.map((s, j) => (j === d.index ? ([offsetFromPointer(e.clientX), s[1]] as [number, string]) : s));
    setStops(d.stops, true);
  };
  const onStopPointerUp = (e: PointerEvent<HTMLButtonElement>) => {
    const d = drag.current;
    drag.current = null;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    if (d?.moved) {
      const moved = d.stops[d.index];
      const sorted = [...d.stops].sort((a, c) => a[0] - c[0]);
      setSel(sorted.indexOf(moved));
      setStops(sorted);
    }
  };
  const removeStop = (i: number) => {
    if (stops.length <= 2) return;
    setSel(Math.max(0, i - 1));
    setStops(stops.filter((_, j) => j !== i));
  };
  const onStopKey = (i: number) => (e: KeyboardEvent<HTMLButtonElement>) => {
    if (e.key === "Delete" || e.key === "Backspace") {
      e.preventDefault();
      e.stopPropagation();
      removeStop(i);
    } else if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
      e.preventDefault();
      const delta = (e.key === "ArrowLeft" ? -1 : 1) * (e.shiftKey ? 0.1 : 0.01);
      const next = stops.map((s, j) => (j === i ? ([round3(Math.min(1, Math.max(0, s[0] + delta))), s[1]] as [number, string]) : s));
      setStops(next);
    }
  };

  const stop = stops[selected];
  return (
    <>
      <div className="insp-grad">
        <div
          ref={bar}
          className="insp-grad__bar"
          style={{ "--grad": cssGradient(barStops) } as CSSProperties}
          onPointerDown={onBarPointerDown}
          title="Click to add a stop"
        >
          {stops.map((s, i) => (
            <button
              key={i}
              type="button"
              className="insp-grad__stop"
              data-selected={i === selected ? "" : undefined}
              style={{ left: `${s[0] * 100}%`, "--stop": s[1] } as CSSProperties}
              aria-label={`Stop ${i + 1} at ${Math.round(s[0] * 100)}%`}
              onPointerDown={onStopPointerDown(i)}
              onPointerMove={onStopPointerMove}
              onPointerUp={onStopPointerUp}
              onPointerCancel={onStopPointerUp}
              onKeyDown={onStopKey(i)}
              onFocus={() => setSel(i)}
            />
          ))}
        </div>
      </div>
      {stop && (
        <Row label="Stop">
          <div className="insp-cell insp-cell--grow">
            <ColorField
              size="sm"
              aria-label={`Stop ${selected + 1} colour`}
              value={stop[1]}
              onChange={(c) => setStops(stops.map((s, j) => (j === selected ? ([s[0], c] as [number, string]) : s)), true)}
              onCommit={(c) => setStops(stops.map((s, j) => (j === selected ? ([s[0], c] as [number, string]) : s)))}
            />
          </div>
          <div className="insp-cell insp-cell--num">
            <NumberField
              size="sm"
              aria-label={`Stop ${selected + 1} offset`}
              unit="%"
              min={0}
              max={100}
              value={Math.round(stop[0] * 100)}
              onChange={(v) => setStops(stops.map((s, j) => (j === selected ? ([v / 100, s[1]] as [number, string]) : s)), true)}
              onCommit={(v) => setStops(stops.map((s, j) => (j === selected ? ([v / 100, s[1]] as [number, string]) : s)).sort((a, c) => a[0] - c[0]))}
            />
            <IconButton size="sm" icon="minus" iconSize={12} label="Remove stop" disabled={stops.length <= 2} onClick={() => removeStop(selected)} />
          </div>
        </Row>
      )}
      {g.type !== "radial" && box && (
        <Row label="Angle">
          <div className="insp-cell">
            <NumberField size="sm" label="°" aria-label="Gradient angle" step={1} value={angleOf(g)} onChange={(v) => setDraft(withAngle(g, v))} onCommit={(v) => commit(withAngle(g, v))} />
            <span className="insp-key-gap" />
          </div>
          <span className="insp-cell" />
        </Row>
      )}
      {g.type === "radial" && (
        <>
          <Row label="Centre">
            <div className="insp-cell">
              <NumberField size="sm" label="X" aria-label="Gradient centre X" unit={box ? "%" : undefined} value={asNumber(g.cx, 0.5) * (box ? 100 : 1)} onChange={(v) => setDraft({ ...g, cx: box ? v / 100 : v })} onCommit={(v) => commit({ ...g, cx: box ? v / 100 : v })} />
              <span className="insp-key-gap" />
            </div>
            <div className="insp-cell">
              <NumberField size="sm" label="Y" aria-label="Gradient centre Y" unit={box ? "%" : undefined} value={asNumber(g.cy, 0.5) * (box ? 100 : 1)} onChange={(v) => setDraft({ ...g, cy: box ? v / 100 : v })} onCommit={(v) => commit({ ...g, cy: box ? v / 100 : v })} />
              <span className="insp-key-gap" />
            </div>
          </Row>
          <Row label="Radius">
            <div className="insp-cell">
              <NumberField size="sm" label="R" aria-label="Gradient radius" unit={box ? "%" : undefined} min={0} value={asNumber(g.r, 0.5) * (box ? 100 : 1)} onChange={(v) => setDraft({ ...g, r: box ? v / 100 : v })} onCommit={(v) => commit({ ...g, r: box ? v / 100 : v })} />
              <span className="insp-key-gap" />
            </div>
            <span className="insp-cell" />
          </Row>
        </>
      )}
    </>
  );
}
