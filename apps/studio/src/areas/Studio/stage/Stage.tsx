/**
 * The Studio stage: the open scene's SVG on the artboard, the viewport (pan,
 * zoom), the pointer pipeline that drives the active tool, drops from the
 * library and the OS, and the empty / loading / error states.
 */
import { useEffect, useRef, useState, type DragEvent, type ReactNode, type RefObject } from "react";
import { upload } from "../../../lib/api";
import { isEditableTarget } from "../../../lib/hotkeys";
import { isMac } from "../../../lib/platform";
import { app, openSheet, toast, useServer, useUi, type ToolId } from "../../../lib/store";
import { loadScenes, openScene } from "../../../lib/sync";
import { Button, Empty, GridLoader, Menu, MenuItem, MenuSeparator } from "../../../ui";
import { Icon } from "../../../icons";
import { currentTarget, loadView, patchStudio, studio, toggleLayout, tool as callTool, useStudio } from "../state";
import { createdIds, placedRoots, select } from "../tools/actions";
import { TOOL_IMPLS } from "../tools/catalog";
import { ToolStrip } from "../tools/ToolStrip";
import type { PointerCtx, Sample, Tool } from "../tools/types";
import { useStageHotkeys } from "../tools/useStageHotkeys";
import { cancelPick, finishPick, panGesture, picking } from "../tools/view";
import { attachBrushCanvases, clearPending, resizeBrushCanvases } from "./brushCanvas";
import { AgentCursors, BrushCursor, CameraFrame, Overlay, PaintOffer, Readout } from "./Overlay";
import { OnionLayer, SceneLayer } from "./SceneLayer";
import { artboard, dom, editable, panBy, patchStage, screenToFrame, screenToWorld, stage, useStage, zoomBy, zoomFit, zoomStep, zoomTo } from "./store";
import { TextEditor } from "./TextEditor";
import "./stage.css";

const PIECE = "application/x-kaer-piece";
const ASSET = "application/x-kaer-asset";
/** Tools that work while the stage is not editable (playback). */
const VIEW_TOOLS = new Set<ToolId>(["hand", "zoom", "eyedropper"]);

/* ------------------------------------------------------------ pointer pipeline */

interface Active {
  pan: boolean;
  tool: Tool;
  pointerId: number;
  start: { x: number; y: number };
  startFrame: { x: number; y: number };
  samples: Sample[];
  last: PointerEvent;
}

interface GestureLike extends Event {
  scale: number;
  clientX: number;
  clientY: number;
}

/** Pen pressure 0–1; −1 for a mouse, which has none (tools then send none: full strength, ink pressure from speed). */
function pressureOf(e: PointerEvent): number {
  if (e.pointerType === "mouse") return -1;
  return e.pressure > 0 ? e.pressure : 0.5;
}

/** Overlay UI that keeps its own pointer events (text editor, offer card). */
function isUiTarget(t: EventTarget | null): boolean {
  return t instanceof Element && !!t.closest(".st-text, .st-offer");
}

function currentTool(): Tool {
  return TOOL_IMPLS[app.get().ui.tool] ?? TOOL_IMPLS.select;
}

/** Wire pointer, wheel, gesture and key handling to the stage root. */
function usePipeline(ref: RefObject<HTMLDivElement | null>): void {
  useEffect(() => {
    const root = ref.current;
    if (!root) return undefined;
    dom.root = root;
    let rect = root.getBoundingClientRect();
    let active: Active | null = null;
    let hoverEv: PointerEvent | null = null;
    let raf = 0;

    const measure = () => {
      rect = root.getBoundingClientRect();
      const size = { w: root.clientWidth, h: root.clientHeight };
      const cur = stage.get().size;
      if (cur.w !== size.w || cur.h !== size.h) patchStage({ size });
      resizeBrushCanvases(size.w, size.h);
    };
    const ro = new ResizeObserver(measure);
    ro.observe(root);
    measure();

    const toScreen = (e: { clientX: number; clientY: number }) => ({ x: e.clientX - rect.left, y: e.clientY - rect.top });
    const samplesOf = (e: PointerEvent): Sample[] => {
      const list = typeof e.getCoalescedEvents === "function" ? e.getCoalescedEvents() : [];
      const evs = list.length > 0 ? list : [e];
      return evs.map((ev) => ({ ...toScreen(ev), p: pressureOf(ev) }));
    };
    const ctxOf = (e: PointerEvent | MouseEvent, samples: Sample[], start: { x: number; y: number } | null): PointerCtx => {
      const screen = toScreen(e);
      const s = start ?? screen;
      return {
        e,
        screen,
        frame: screenToFrame(screen),
        start: s,
        startFrame: screenToFrame(s),
        samples,
        shift: e.shiftKey,
        alt: e.altKey,
        mod: isMac ? e.metaKey : e.ctrlKey,
      };
    };
    const applyCursor = (c: PointerCtx | null) => {
      const s = stage.get();
      let cur: string;
      if (s.gesture === "pan") cur = "grabbing";
      else if (s.space) cur = "grab";
      else if (s.picking) cur = "crosshair";
      else if (!editable() && !VIEW_TOOLS.has(app.get().ui.tool)) cur = "default";
      else cur = currentTool().cursor?.(c) ?? "crosshair";
      if (root.style.cursor !== cur) root.style.cursor = cur;
    };

    const flush = () => {
      raf = 0;
      if (active) {
        const a = active;
        const samples = a.samples;
        a.samples = [];
        const c = ctxOf(a.last, samples, a.start);
        c.startFrame = a.startFrame;
        if (a.pan) panGesture.move(c);
        else a.tool.move?.(c);
        patchStage({ pointer: c.screen });
        return;
      }
      if (hoverEv) {
        const e = hoverEv;
        hoverEv = null;
        const c = ctxOf(e, [], null);
        patchStage({ pointer: c.screen });
        const s = stage.get();
        if (!s.space && !s.picking && (editable() || VIEW_TOOLS.has(app.get().ui.tool))) currentTool().hover?.(c);
        applyCursor(c);
      }
    };
    const schedule = () => {
      if (!raf) raf = requestAnimationFrame(flush);
    };

    const onDown = (e: PointerEvent) => {
      if (isUiTarget(e.target)) return;
      rect = root.getBoundingClientRect();
      const s = stage.get();
      if (s.text) {
        // Clicking away commits the inline text edit.
        e.preventDefault();
        (document.activeElement as HTMLElement | null)?.blur?.();
        return;
      }
      if (document.activeElement !== root) root.focus({ preventScroll: true });
      if (s.paintOffer) patchStage({ paintOffer: null });
      const c = ctxOf(e, samplesOf(e), null);
      if (picking() && e.button === 0) {
        e.preventDefault();
        finishPick(c.frame.x, c.frame.y);
        return;
      }
      const toolId = app.get().ui.tool;
      const t = currentTool();
      const pan = e.button === 1 || s.space || toolId === "hand";
      if (pan) {
        e.preventDefault();
        panGesture.start(c);
        active = { pan: true, tool: t, pointerId: e.pointerId, start: c.screen, startFrame: c.frame, samples: [], last: e };
        root.setPointerCapture(e.pointerId);
        applyCursor(c);
        return;
      }
      if (e.button !== 0) return;
      if (!editable() && !VIEW_TOOLS.has(toolId)) return;
      const r = t.down(c);
      if (r === false) {
        applyCursor(c);
        return;
      }
      e.preventDefault();
      active = { pan: false, tool: t, pointerId: e.pointerId, start: c.screen, startFrame: c.frame, samples: [], last: e };
      root.setPointerCapture(e.pointerId);
    };
    const onMove = (e: PointerEvent) => {
      if (active && e.pointerId === active.pointerId) {
        for (const smp of samplesOf(e)) active.samples.push(smp);
        active.last = e;
        schedule();
        return;
      }
      if (isUiTarget(e.target)) return;
      hoverEv = e;
      schedule();
    };
    const finish = (e: PointerEvent, cancelled: boolean) => {
      if (!active || e.pointerId !== active.pointerId) return;
      const a = active;
      active = null;
      if (raf) {
        cancelAnimationFrame(raf);
        raf = 0;
      }
      const c = ctxOf(e, a.samples, a.start);
      c.startFrame = a.startFrame;
      if (cancelled) {
        if (a.pan) panGesture.end();
        else a.tool.cancel?.();
      } else {
        if (a.samples.length > 0) {
          if (a.pan) panGesture.move(c);
          else a.tool.move?.(c);
        }
        c.samples = [];
        if (a.pan) panGesture.end();
        else a.tool.up?.(c);
      }
      try {
        root.releasePointerCapture(e.pointerId);
      } catch {
        /* already released */
      }
      applyCursor(c);
    };
    const onUp = (e: PointerEvent) => finish(e, false);
    const onCancel = (e: PointerEvent) => finish(e, true);
    const onLeave = () => {
      if (active) return;
      hoverEv = null;
      patchStage({ pointer: null });
      studio.update((st) => (st.hover === null ? st : { ...st, hover: null }));
    };
    const onDbl = (e: MouseEvent) => {
      if (isUiTarget(e.target) || stage.get().space) return;
      rect = root.getBoundingClientRect();
      if (editable()) currentTool().dblclick?.(ctxOf(e, [], null));
    };

    // Wheel: trackpad scroll pans, ⌘/Ctrl + wheel and pinch zoom about the pointer.
    const acc = { dx: 0, dy: 0, zoom: 1, at: null as { x: number; y: number } | null, raf: 0 };
    const applyWheel = () => {
      acc.raf = 0;
      if (acc.zoom !== 1) zoomBy(acc.zoom, acc.at ?? undefined);
      if (acc.dx !== 0 || acc.dy !== 0) panBy(acc.dx, acc.dy);
      acc.dx = 0;
      acc.dy = 0;
      acc.zoom = 1;
    };
    const onWheel = (e: WheelEvent) => {
      if (isUiTarget(e.target)) return;
      e.preventDefault();
      rect = root.getBoundingClientRect();
      const k = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? rect.height : 1;
      if (e.ctrlKey || e.metaKey) {
        const d = Math.max(-40, Math.min(40, e.deltaY * k));
        acc.zoom *= Math.exp(-d * 0.01);
        acc.at = toScreen(e);
      } else {
        let dx = e.deltaX * k;
        let dy = e.deltaY * k;
        if (e.shiftKey && dx === 0) {
          dx = dy;
          dy = 0;
        }
        acc.dx -= dx;
        acc.dy -= dy;
      }
      if (!acc.raf) acc.raf = requestAnimationFrame(applyWheel);
    };
    // Safari / WebKit pinch.
    let gestureScale = 1;
    const onGestureStart = (e: Event) => {
      e.preventDefault();
      gestureScale = 1;
    };
    const onGestureChange = (e: Event) => {
      e.preventDefault();
      const g = e as GestureLike;
      if (!Number.isFinite(g.scale) || g.scale <= 0) return;
      zoomBy(g.scale / gestureScale, toScreen(g));
      gestureScale = g.scale;
    };

    // Keys: Space = temporary hand over the stage; the active tool gets first look.
    const onKeyDown = (e: KeyboardEvent) => {
      if (isEditableTarget(e.target)) return;
      if (e.code === "Space" && !e.metaKey && !e.ctrlKey && !e.altKey) {
        const s = stage.get();
        if (s.pointer || s.space) {
          // No stopPropagation: the timeline still sees Space and toggles
          // playback on a tap (it skips holds that had a pointer-down).
          e.preventDefault();
          if (!s.space) {
            patchStage({ space: true });
            applyCursor(null);
          }
        }
        return;
      }
      if (e.key === "Escape" && active) {
        e.preventDefault();
        e.stopPropagation();
        const a = active;
        active = null;
        if (a.pan) panGesture.end();
        else {
          a.tool.cancel?.();
          // The key goes on to the tool too, so the pen drops the path it is drawing.
          a.tool.key?.(e);
        }
        try {
          root.releasePointerCapture(a.pointerId);
        } catch {
          /* already released */
        }
        applyCursor(null);
        return;
      }
      if (e.key === "Escape" && picking()) {
        e.preventDefault();
        e.stopPropagation();
        cancelPick();
        return;
      }
      const t = currentTool();
      if (t.key && t.key(e)) {
        e.preventDefault();
        e.stopPropagation();
      }
    };
    const onKeyUp = (e: KeyboardEvent) => {
      if (e.code !== "Space" || !stage.get().space) return;
      patchStage({ space: false });
      applyCursor(null);
    };
    const onBlur = () => {
      if (stage.get().space) patchStage({ space: false });
    };

    // Tool switches: let the old tool finish, refresh the cursor.
    let lastTool = app.get().ui.tool;
    const offApp = app.subscribe(() => {
      const t = app.get().ui.tool;
      if (t === lastTool) return;
      const prev = TOOL_IMPLS[lastTool];
      lastTool = t;
      if (active && !active.pan) {
        active.tool.cancel?.();
        active = null;
      }
      prev?.deactivate?.();
      patchStage({ paintOffer: null });
      applyCursor(null);
    });

    // Keep focus where the pointer pipeline puts it (stage root, text editor).
    const onMouseDown = (e: MouseEvent) => {
      if (!isUiTarget(e.target)) e.preventDefault();
    };
    root.addEventListener("mousedown", onMouseDown);
    root.addEventListener("pointerdown", onDown);
    root.addEventListener("pointermove", onMove);
    root.addEventListener("pointerup", onUp);
    root.addEventListener("pointercancel", onCancel);
    root.addEventListener("pointerleave", onLeave);
    root.addEventListener("dblclick", onDbl);
    root.addEventListener("wheel", onWheel, { passive: false });
    root.addEventListener("gesturestart", onGestureStart);
    root.addEventListener("gesturechange", onGestureChange);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    window.addEventListener("blur", onBlur);
    applyCursor(null);
    return () => {
      ro.disconnect();
      offApp();
      if (raf) cancelAnimationFrame(raf);
      if (acc.raf) cancelAnimationFrame(acc.raf);
      root.removeEventListener("mousedown", onMouseDown);
      root.removeEventListener("pointerdown", onDown);
      root.removeEventListener("pointermove", onMove);
      root.removeEventListener("pointerup", onUp);
      root.removeEventListener("pointercancel", onCancel);
      root.removeEventListener("pointerleave", onLeave);
      root.removeEventListener("dblclick", onDbl);
      root.removeEventListener("wheel", onWheel);
      root.removeEventListener("gesturestart", onGestureStart);
      root.removeEventListener("gesturechange", onGestureChange);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
      window.removeEventListener("blur", onBlur);
      currentTool().deactivate?.();
      cancelPick();
      dom.root = null;
      patchStage({ pointer: null, gesture: null, space: false, paintOffer: null, draft: null, marquee: null, zoomRect: null, readout: null });
    };
  }, [ref]);
}

/* ------------------------------------------------------------ drops */

function hasDroppable(e: DragEvent): boolean {
  const types = Array.from(e.dataTransfer?.types ?? []);
  return types.includes(PIECE) || types.includes(ASSET) || types.includes("Files");
}

function parseJson(raw: string): Record<string, unknown> | null {
  try {
    const v = JSON.parse(raw) as unknown;
    return v && typeof v === "object" ? (v as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

/** Place a dropped piece, asset or image files at a world point. */
async function handleDrop(dt: DataTransfer, at: { x: number; y: number }): Promise<void> {
  const x = Math.round(at.x * 100) / 100;
  const y = Math.round(at.y * 100) / 100;
  const piece = dt.getData(PIECE);
  if (piece) {
    const j = parseJson(piece);
    if (typeof j?.item !== "string" || !j.item) return;
    await placePiece(j.item, x, y);
    return;
  }
  const asset = dt.getData(ASSET);
  if (asset) {
    const j = parseJson(asset);
    const hash = typeof j?.hash === "string" ? j.hash : typeof j?.asset === "string" ? j.asset : null;
    if (!hash) return;
    await placeAsset(hash, x, y, numOrNull(j?.width), numOrNull(j?.height));
    return;
  }
  const files = Array.from(dt.files ?? []);
  const images = files.filter((f) => f.type.startsWith("image/"));
  if (files.length > 0 && images.length === 0) {
    toast("Only images can be placed on the stage", { tone: "warn" });
    return;
  }
  const { project } = currentTarget();
  if (!project) return;
  for (let i = 0; i < images.length; i += 1) {
    try {
      const meta = await upload(images[i], project);
      if (!meta.hash) continue;
      await placeAsset(meta.hash, x + i * 24, y + i * 24, numOrNull(meta.width), numOrNull(meta.height));
    } catch (err) {
      toast(`Couldn't import ${images[i].name}${err instanceof Error ? ` — ${err.message}` : ""}`, { tone: "danger" });
    }
  }
}

function numOrNull(v: unknown): number | null {
  return typeof v === "number" && Number.isFinite(v) && v > 0 ? v : null;
}

/** `library place` with the piece's bounds centred on the drop point; selects what was placed. */
async function placePiece(item: string, x: number, y: number): Promise<void> {
  const res = await callTool("library", { action: "place", item, x, y, anchor: "center" });
  const roots = placedRoots(res?.data);
  if (roots.length > 0) select(roots);
}

/** `library place_asset` centred on the drop point, at most 80 % of the artboard wide. */
async function placeAsset(hash: string, x: number, y: number, w: number | null, h: number | null): Promise<void> {
  const args: Record<string, unknown> = { action: "place_asset", asset: hash, x, y };
  if (w && h) {
    const board = artboard();
    const width = Math.min(w, board.w * 0.8);
    const height = (width * h) / w;
    args.w = Math.round(width * 100) / 100;
    args.x = Math.round((x - width / 2) * 100) / 100;
    args.y = Math.round((y - height / 2) * 100) / 100;
  }
  const res = await callTool("library", args);
  const made = res ? createdIds(res.data) : [];
  if (made.length > 0) select(made.slice(0, 1));
}

/* ------------------------------------------------------------ chrome */

function pct(z: number): string {
  const p = z * 100;
  return `${p < 10 ? Math.round(p * 10) / 10 : Math.round(p)}%`;
}

/** Zoom badge: click for fit / 100 % / 200 % / in / out. */
/** Show or hide the safe-area guides (title / action safe, centre). */
export function toggleGuides(): void {
  patchStudio((s) => ({ guides: !s.guides }));
}

function ZoomBadge() {
  const zoom = useStudio((s) => s.viewport?.zoom ?? null);
  const guides = useStudio((s) => s.guides);
  const layout = useStudio((s) => s.layout);
  const label = zoom === null ? "Fit" : pct(zoom);
  return (
    <div className="st-zoom">
      <Menu
        label="Zoom"
        placement="top-start"
        trigger={
          <button type="button" className="st-zoom__btn mono tnum" aria-label={`Zoom ${label}`}>
            {label}
            <Icon name="chevron-up" size={12} />
          </button>
        }
      >
        <MenuItem shortcut="mod+0" onSelect={zoomFit}>
          Zoom to fit
        </MenuItem>
        <MenuItem shortcut="mod+1" onSelect={() => zoomTo(1)}>
          100%
        </MenuItem>
        <MenuItem onSelect={() => zoomTo(2)}>200%</MenuItem>
        <MenuSeparator />
        <MenuItem shortcut="mod+=" onSelect={() => zoomStep(1)}>
          Zoom in
        </MenuItem>
        <MenuItem shortcut="mod+-" onSelect={() => zoomStep(-1)}>
          Zoom out
        </MenuItem>
        <MenuSeparator />
        <MenuItem kind="checkbox" checked={guides} shortcut="mod+;" onSelect={toggleGuides}>
          Safe-area guides
        </MenuItem>
        <MenuItem kind="checkbox" checked={layout} shortcut="shift+c" onSelect={toggleLayout}>
          Layout view
        </MenuItem>
      </Menu>
    </div>
  );
}

/** Shown in the Layout view: says so, and goes back to the camera's view. */
function LayoutChip() {
  const on = useStudio((s) => s.view?.layout === true);
  if (!on) return null;
  return (
    <button type="button" className="st-layout-chip" onClick={toggleLayout} title="Back to the camera's view (Shift+C)">
      <Icon name="camera" size={12} />
      Layout view
      <Icon name="close" size={10} />
    </button>
  );
}

/** Refetch indicator and refresh errors (the old view stays on screen). */
function ViewStatus() {
  const loading = useStudio((s) => s.loading);
  const error = useStudio((s) => s.error);
  // Only show the loader for refetches that take a moment (no flicker).
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    if (!loading) {
      setSlow(false);
      return undefined;
    }
    const t = window.setTimeout(() => setSlow(true), 350);
    return () => window.clearTimeout(t);
  }, [loading]);
  if (error) {
    return (
      <button type="button" className="st-status" data-tone="danger" onClick={() => loadView()} title={error}>
        <Icon name="warning" size={12} />
        <span className="truncate">Couldn't refresh</span>
        <span className="st-status__action">Retry</span>
      </button>
    );
  }
  if (!loading || !slow) return null;
  return (
    <span className="st-status" aria-live="polite">
      <GridLoader size={10} label="Updating" />
    </span>
  );
}

/** Two canvases for the brush preview (live stroke + strokes waiting for the refetch). */
function BrushCanvases() {
  const live = useRef<HTMLCanvasElement | null>(null);
  const pending = useRef<HTMLCanvasElement | null>(null);
  useEffect(() => {
    attachBrushCanvases(live.current, pending.current);
    const s = stage.get().size;
    resizeBrushCanvases(s.w, s.h);
    // Panning or zooming invalidates screen-space previews.
    let lastV = studio.get().viewport;
    const off = studio.subscribe(() => {
      const v = studio.get().viewport;
      if (v === lastV) return;
      lastV = v;
      clearPending();
    });
    return () => {
      off();
      attachBrushCanvases(null, null);
    };
  }, []);
  return (
    <>
      <canvas ref={pending} className="st-brush-canvas" aria-hidden="true" />
      <canvas ref={live} className="st-brush-canvas" aria-hidden="true" />
    </>
  );
}

/* ------------------------------------------------------------ surface */

function StageSurface() {
  const ref = useRef<HTMLDivElement | null>(null);
  const [svgError, setSvgError] = useState<string | null>(null);
  const dropping = useStage((s) => s.dropping);
  const pickingNow = useStage((s) => s.picking);
  const playing = useStudio((s) => s.timeline.playing && s.view?.scene.kind === "shot");
  const sceneName = useStudio((s) => s.view?.scene.name ?? "Scene");
  const layoutView = useStudio((s) => s.view?.layout === true);
  usePipeline(ref);
  useStageHotkeys(true);

  return (
    <>
      <div
        ref={ref}
        className="st-root"
        tabIndex={0}
        role="application"
        aria-roledescription="canvas"
        aria-label={`Stage: ${sceneName}`}
        data-dropping={dropping ? "" : undefined}
        data-picking={pickingNow ? "" : undefined}
        data-layout={layoutView ? "" : undefined}
        onDragOver={(e) => {
          if (!hasDroppable(e)) return;
          e.preventDefault();
          e.dataTransfer.dropEffect = "copy";
          if (!stage.get().dropping) patchStage({ dropping: true });
        }}
        onDragLeave={(e) => {
          const next = e.relatedTarget as Node | null;
          if (!next || !e.currentTarget.contains(next)) patchStage({ dropping: false });
        }}
        onDrop={(e) => {
          patchStage({ dropping: false });
          if (!hasDroppable(e)) return;
          e.preventDefault();
          const r = e.currentTarget.getBoundingClientRect();
          const at = screenToWorld({ x: e.clientX - r.left, y: e.clientY - r.top });
          void handleDrop(e.dataTransfer, at);
        }}
      >
        <SceneLayer onError={setSvgError} />
        <OnionLayer />
        <BrushCanvases />
        <CameraFrame />
        <Overlay />
        <AgentCursors />
        <BrushCursor />
        <Readout />
        <TextEditor />
        <PaintOffer />
        {svgError && (
          <div className="st-banner" role="alert">
            <Icon name="warning" size={14} />
            <span className="truncate">{svgError}</span>
            <Button size="sm" variant="ghost" onClick={() => loadView()}>
              Retry
            </Button>
          </div>
        )}
        {pickingNow && <div className="st-hint">Click the stage to pick a colour · Esc cancels</div>}
        {playing && <div className="st-hint">Playing · editing pauses until you stop</div>}
      </div>
      <ToolStrip />
      <div className="st-corner">
        <ZoomBadge />
        <LayoutChip />
        <ViewStatus />
      </div>
    </>
  );
}

/* ------------------------------------------------------------ states */

async function newScene(): Promise<void> {
  const { project } = currentTarget();
  if (!project) return;
  const res = await callTool("scene", { action: "create", name: "Untitled", kind: "still" }, { scene: false });
  if (!res) return;
  const d = (res.data ?? {}) as Record<string, unknown>;
  const nested = d.scene && typeof d.scene === "object" ? (d.scene as Record<string, unknown>).id : undefined;
  const id = typeof d.id === "string" ? d.id : typeof nested === "string" ? nested : createdIds(d)[0];
  if (!id) return;
  await loadScenes(project);
  await openScene(id);
}

/** The stage area with its states. */
export function Stage() {
  const project = useServer((s) => s.focus.project);
  const scene = useServer((s) => s.focus.scene);
  const loaded = useServer((s) => s.loaded);
  const online = useServer((s) => s.status === "online");
  const hasView = useStudio((s) => s.view !== null);
  const loading = useStudio((s) => s.loading);
  const error = useStudio((s) => s.error);
  const tool = useUi((u) => u.tool);
  const [creating, setCreating] = useState(false);

  let body: ReactNode;
  if (hasView) {
    body = <StageSurface />;
  } else if (!project) {
    body = loaded || online ? (
      <Empty
        icon="studio"
        title="No project open"
        description="Start a project, or pick one from the project menu. Agents can open one for you too."
        action={{ label: "New project", icon: "plus", variant: "primary", onClick: () => openSheet("create-project") }}
      />
    ) : (
      <div className="st-state">
        <GridLoader size={16} label="Connecting" />
      </div>
    );
  } else if (!scene) {
    body = (
      <Empty
        icon="studio"
        title="No scene open"
        description="Add a still to paint or draw on, or open a shot from the board."
        action={{
          label: creating ? "Creating…" : "New scene",
          icon: "plus",
          variant: "primary",
          onClick: () => {
            if (creating) return;
            setCreating(true);
            void newScene().finally(() => setCreating(false));
          },
        }}
      />
    );
  } else if (error && !loading) {
    body = (
      <div className="st-state" role="alert">
        <p className="st-state__line">
          <Icon name="warning" size={14} />
          <span>{error}</span>
        </p>
        <Button size="sm" icon="refresh" onClick={() => loadView()}>
          Retry
        </Button>
      </div>
    );
  } else {
    body = (
      <div className="st-state">
        <GridLoader size={16} label="Loading scene" />
      </div>
    );
  }

  return (
    <div className="studio-stage" data-tool={tool}>
      {body}
    </div>
  );
}
