/**
 * Screen-space overlay above the scene (pointer-events: none): selection box
 * and handles, hover outline, entered-group outline, marquee, zoom rectangle,
 * tool drafts, pending ink, change flashes, agent cursors, the brush cursor,
 * gesture readouts and the paint-layer offer; in the Layout view, the
 * camera's frame.
 */
import { useEffect, useMemo, useState, type CSSProperties } from "react";
import { shallowEqual, useUi } from "../../../lib/store";
import { Button } from "../../../ui";
import { useStudio } from "../state";
import { createPaintLayer, paintLayers, select } from "../tools/actions";
import { penPath } from "../tools/draw";
import { frameBoundsOf, HANDLES, handlePoint, selCorners, selectionBox, type SelBox } from "./geometry";
import { apply, corners, mul, scaleFactor, toSvg, type Box, type Pt } from "./matrix";
import { cameraCorners } from "../tools/cameraMath";
import { boardOf, cameraAt } from "./layout";
import { cameraMat, frameToScreen, patchStage, useStage, viewMat } from "./store";

function poly(pts: readonly Pt[]): string {
  return pts.map((p) => `${round1(p.x)},${round1(p.y)}`).join(" ");
}

function round1(v: number): number {
  return Math.round(v * 10) / 10;
}

const OUTLINE_TOOLS = new Set(["select", "text", "pen", "rect", "ellipse", "ink"]);

/** Selection, hover, drafts and flashes. */
export function Overlay() {
  const v = useStudio((s) => s.viewport);
  const view = useStudio((s) => s.view);
  const hover = useStudio((s) => s.hover);
  const activeGroup = useStudio((s) => s.activeGroup);
  const playing = useStudio((s) => s.timeline.playing && s.view?.scene.kind === "shot");
  const selection = useUi((u) => u.selection);
  const tool = useUi((u) => u.tool);
  const st = useStage(
    (s) => ({ preview: s.preview, draft: s.draft, marquee: s.marquee, zoomRect: s.zoomRect, inks: s.inks, gesture: s.gesture, shown: s.shown, text: s.text }),
    shallowEqual,
  );

  // Recompute boxes whenever the viewport, view, DOM or preview changes.
  const sel = useMemo<SelBox | null>(
    () => (view && selection.length > 0 ? selectionBox(selection, st.preview) : null),
    [view, selection, st.preview, st.shown, v],
  );
  const hoverBox = useMemo<SelBox | null>(
    () => (view && hover && !selection.includes(hover) && !st.gesture ? selectionBox([hover], null) : null),
    [view, hover, selection, st.gesture, st.shown, v],
  );
  const groupBox = useMemo<SelBox | null>(
    () => (view && activeGroup ? selectionBox([activeGroup], null) : null),
    [view, activeGroup, st.preview, st.shown, v],
  );

  if (!view || playing) return null;
  const vm = viewMat();
  const showSel = OUTLINE_TOOLS.has(tool) && !st.text;
  const handles = tool === "select" && sel && st.gesture !== "move" && st.gesture !== "rotate" && st.gesture !== "marquee";

  return (
    <svg className="st-overlay" aria-hidden="true">
      {groupBox && <polygon className="st-ov-group" points={poly(selCorners(groupBox))} />}
      {hoverBox && OUTLINE_TOOLS.has(tool) && <polygon className="st-ov-hover" points={poly(selCorners(hoverBox))} />}
      {sel && showSel && <polygon className="st-ov-sel" points={poly(selCorners(sel))} />}
      {sel && showSel && sel.single === null && selection.length > 1 && st.gesture !== "move" && <SubOutlines ids={selection} />}
      {handles && sel && <Handles sel={sel} />}
      {st.marquee && <rect className="st-ov-marquee" x={st.marquee.x} y={st.marquee.y} width={st.marquee.w} height={st.marquee.h} />}
      {st.zoomRect && <rect className="st-ov-zoom" x={st.zoomRect.x} y={st.zoomRect.y} width={st.zoomRect.w} height={st.zoomRect.h} />}
      {st.inks.map((ink, i) => (
        <InkLine key={i} points={ink.points} width={ink.width} color={ink.color} vm={toSvg(vm)} />
      ))}
      {st.draft && <DraftView />}
      <Flashes />
    </svg>
  );
}

function SubOutlines({ ids }: { ids: string[] }) {
  return (
    <>
      {ids.map((id) => {
        const b = selectionBox([id], null);
        return b ? <polygon key={id} className="st-ov-sub" points={poly(selCorners(b))} /> : null;
      })}
    </>
  );
}

function Handles({ sel }: { sel: SelBox }) {
  const m = mul(viewMat(), sel.mat);
  const [tl, tr, , bl] = corners(m, sel.box);
  const wide = Math.hypot(tr.x - tl.x, tr.y - tl.y) >= 24;
  const tall = Math.hypot(bl.x - tl.x, bl.y - tl.y) >= 24;
  return (
    <>
      {HANDLES.map((h) => {
        if ((h.u === 0.5 && !wide) || (h.v === 0.5 && !tall)) return null;
        const p = apply(m, handlePoint(sel, h));
        return <rect key={h.id} className="st-ov-handle" x={round1(p.x) - 3.5} y={round1(p.y) - 3.5} width={7} height={7} />;
      })}
    </>
  );
}

function InkLine({ points, width, color, vm }: { points: Pt[]; width: number; color: string; vm: string }) {
  if (points.length === 0) return null;
  const d = points.length === 1 ? `M${points[0].x} ${points[0].y}h0.01` : `M${points.map((p) => `${round1(p.x)} ${round1(p.y)}`).join("L")}`;
  return (
    <g transform={vm}>
      <path d={d} fill="none" stroke={color} strokeWidth={width} strokeLinecap="round" strokeLinejoin="round" />
    </g>
  );
}

function DraftView() {
  const draft = useStage((s) => s.draft);
  const color = useStudio((s) => s.color);
  const shape = useStudio((s) => s.shape);
  if (!draft) return null;
  if (draft.kind === "ink") return <InkLine points={draft.points} width={draft.width} color={draft.color} vm={toSvg(viewMat())} />;
  const m = mul(viewMat(), draft.parent);
  const t = toSvg(m);
  const fill = shape.filled ? color : "none";
  const stroke = shape.strokeWidth > 0 ? shape.stroke : undefined;
  if (draft.kind !== "pen") {
    const b: Box = draft.box;
    return (
      <g>
        <g transform={t}>
          {draft.kind === "rect" ? (
            <rect x={b.x} y={b.y} width={b.w} height={b.h} fill={fill} stroke={stroke} strokeWidth={shape.strokeWidth || undefined} opacity={0.85} />
          ) : (
            <ellipse cx={b.x + b.w / 2} cy={b.y + b.h / 2} rx={b.w / 2} ry={b.h / 2} fill={fill} stroke={stroke} strokeWidth={shape.strokeWidth || undefined} opacity={0.85} />
          )}
        </g>
        <polygon className="st-ov-sel" points={poly(corners(m, b))} />
      </g>
    );
  }
  // pen
  const anchors = draft.anchors;
  const d = penPath(anchors, false);
  const last = anchors[anchors.length - 1];
  const rubber = draft.hover && last && !draft.dragging ? [apply(m, last), apply(m, draft.hover)] : null;
  return (
    <g>
      <g transform={t}>
        <path d={d} fill={shape.filled ? color : "none"} fillOpacity={0.25} stroke="none" />
        <path d={d} className="st-ov-pen" vectorEffect="non-scaling-stroke" />
      </g>
      {rubber && <line className="st-ov-rubber" x1={rubber[0].x} y1={rubber[0].y} x2={rubber[1].x} y2={rubber[1].y} />}
      {anchors.map((a, i) => {
        const p = apply(m, a);
        const h = a.out ? apply(m, a.out) : null;
        const hi = a.out ? apply(m, { x: 2 * a.x - a.out.x, y: 2 * a.y - a.out.y }) : null;
        return (
          <g key={i}>
            {h && hi && <line className="st-ov-tangent" x1={hi.x} y1={hi.y} x2={h.x} y2={h.y} />}
            {h && <circle className="st-ov-knob" cx={h.x} cy={h.y} r={2.5} />}
            {hi && <circle className="st-ov-knob" cx={hi.x} cy={hi.y} r={2.5} />}
            <rect
              className="st-ov-anchor"
              data-first={i === 0 && draft.closing ? "" : undefined}
              x={round1(p.x) - 3}
              y={round1(p.y) - 3}
              width={6}
              height={6}
            />
          </g>
        );
      })}
    </g>
  );
}

/** 600 ms outlines in the agent colour around nodes an agent just changed. */
function Flashes() {
  const flashes = useStudio((s) => s.flashes);
  useStage((s) => s.shown);
  const [, tick] = useState(0);
  const now = Date.now();
  const live = flashes.filter((f) => now - f.at < 1500);
  useEffect(() => {
    if (live.length === 0) return undefined;
    const t = window.setTimeout(() => tick((n) => n + 1), 1600);
    return () => window.clearTimeout(t);
  }, [live.length, flashes]);
  return (
    <>
      {live.map((f) => {
        const b = frameBoundsOf(f.id);
        if (!b) return null;
        const pts = corners(viewMat(), { x: b.x - 2, y: b.y - 2, w: b.w + 4, h: b.h + 4 });
        return <polygon key={`${f.id}:${f.at}`} className="st-ov-flash" points={poly(pts)} style={{ stroke: f.color }} />;
      })}
    </>
  );
}

/* ------------------------------------------------------------ HTML overlays */

/** Agent cursors: glide to the focus point, name label, fade after 4 s idle. */
export function AgentCursors() {
  const cursors = useStudio((s) => s.cursors);
  useStudio((s) => s.viewport);
  const playing = useStudio((s) => s.timeline.playing && s.view?.scene.kind === "shot");
  const [, tick] = useState(0);
  const now = Date.now();
  const list = Object.values(cursors);
  const nextFade = list.map((c) => c.at + 4000 - now).filter((ms) => ms > 0);
  useEffect(() => {
    if (nextFade.length === 0) return undefined;
    const t = window.setTimeout(() => tick((n) => n + 1), Math.min(...nextFade) + 20);
    return () => window.clearTimeout(t);
  });
  if (playing) return null;
  return (
    <div className="st-cursors" aria-live="off">
      {list.map((c) => {
        const p = frameToScreen({ x: c.x, y: c.y });
        const idle = now - c.at > 4000;
        return (
          <div
            key={c.session}
            className="st-cursor"
            data-idle={idle ? "" : undefined}
            style={{ transform: `translate3d(${round1(p.x)}px, ${round1(p.y)}px, 0)`, "--agent": c.color } as CSSProperties}
          >
            <svg width="14" height="16" viewBox="0 0 14 16" aria-hidden="true">
              <path d="M1 1l11 6.2-4.9 1.2L4.6 13z" className="st-cursor__arrow" />
            </svg>
            <span className="st-cursor__name">{c.name}</span>
          </div>
        );
      })}
    </div>
  );
}

/** Size / angle readout near the pointer during a gesture. */
export function Readout() {
  const r = useStage((s) => s.readout);
  if (!r) return null;
  return (
    <div className="st-readout mono tnum" style={{ transform: `translate3d(${round1(r.x + 14)}px, ${round1(r.y + 18)}px, 0)` }}>
      {r.text}
    </div>
  );
}

/** Brush / eraser / ink size circle under the pointer. */
export function BrushCursor() {
  const tool = useUi((u) => u.tool);
  const p = useStage((s) => s.pointer);
  const space = useStage((s) => s.space);
  const gesture = useStage((s) => s.gesture);
  const size = useStudio((s) => (tool === "eraser" ? s.eraserSize : tool === "ink" ? s.ink.size : s.brush.size));
  const playing = useStudio((s) => s.timeline.playing && s.view?.scene.kind === "shot");
  useStudio((s) => s.viewport);
  if (!p || space || playing || gesture === "pan" || (tool !== "brush" && tool !== "eraser" && tool !== "ink")) return null;
  const r = Math.max(1.5, (size * viewMat()[0] * scaleFactor(cameraMat())) / 2);
  return (
    <svg className="st-overlay" aria-hidden="true">
      <circle className="st-brush-ring st-brush-ring--outer" cx={p.x} cy={p.y} r={r} />
      <circle className="st-brush-ring" cx={p.x} cy={p.y} r={r} />
      {r > 6 && <circle className="st-brush-dot" cx={p.x} cy={p.y} r={1} />}
    </svg>
  );
}

/** "Brush paints on a paint layer" card, at the click point. */
export function PaintOffer() {
  const at = useStage((s) => s.paintOffer);
  const size = useStage((s) => s.size);
  const tool = useUi((u) => u.tool);
  useStudio((s) => s.view);
  const [busy, setBusy] = useState(false);
  if (!at) return null;
  const layers = paintLayers().slice(0, 3);
  const what = tool === "bucket" ? "Fill" : tool === "eraser" ? "The eraser" : "The brush";
  return (
    <div className="st-offer" role="dialog" aria-label="Choose a paint layer" style={{ transform: `translate3d(${round1(Math.max(8, Math.min(at.x + 12, size.w - 312)))}px, ${round1(Math.max(8, Math.min(at.y + 12, size.h - 96)))}px, 0)` }}>
      <p className="st-offer__text">{what} works on a paint layer.</p>
      <div className="st-offer__actions">
        <Button
          size="sm"
          variant="primary"
          icon="paint-layer"
          loading={busy}
          onClick={() => {
            setBusy(true);
            void createPaintLayer().finally(() => setBusy(false));
          }}
        >
          New paint layer
        </Button>
        {layers.map((l) => (
          <Button
            key={l.id}
            size="sm"
            variant="ghost"
            onClick={() => {
              select([l.id]);
              patchStage({ paintOffer: null });
            }}
          >
            Use {l.name || l.id}
          </Button>
        ))}
      </div>
    </div>
  );
}

/** Layout view: the camera's frame over the world (the outside dimmed), following playback and Camera-tool drafts. */
export function CameraFrame() {
  const v = useStudio((s) => s.viewport);
  const view = useStudio((s) => (s.view?.layout ? s.view : null));
  const frame = useStudio((s) => s.frame);
  const draft = useStage((s) => s.camDraft);
  if (!view) return null;
  const doc = view.scene;
  const cam = draft ?? (frame === view.frame && view.camera_at ? view.camera_at : cameraAt(doc, frame));
  const pts = cameraCorners(cam, boardOf(doc)).map((p) => frameToScreen(p, v ?? undefined));
  const ring = `M${pts.map((p) => `${round1(p.x)} ${round1(p.y)}`).join("L")}Z`;
  const zoom = Math.round((cam.zoom || 1) * 100);
  const turn = Math.round((cam.rotate || 0) * 10) / 10;
  const label = ["Camera", zoom !== 100 ? `${zoom}%` : "", turn !== 0 ? `${turn}°` : ""].filter(Boolean).join(" · ");
  const c = frameToScreen({ x: cam.x, y: cam.y }, v ?? undefined);
  return (
    <svg className="st-overlay st-camframe" aria-hidden="true">
      <path className="st-ov-cam-mask" d={`M-99999 -99999H99999V99999H-99999Z${ring}`} fillRule="evenodd" />
      <path className="st-ov-cam" d={ring} />
      <path className="st-ov-cam-centre" d={`M${round1(c.x - 6)} ${round1(c.y)}h12M${round1(c.x)} ${round1(c.y - 6)}v12`} />
      <text className="st-ov-cam-label" x={round1(pts[0].x)} y={round1(pts[0].y - 6)}>
        {label}
      </text>
    </svg>
  );
}
