/**
 * The 32 px options bar above the stage: the active tool's settings, saved
 * through the Studio store (persisted per device).
 */
import { useEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";
import { shallowEqual, useUi, type ToolId } from "../../../lib/store";
import { Button, ColorField, IconButton, Kbd, Menu, MenuItem, MenuSeparator, NumberField, Popover, Segmented, Select, Slider, Toggle, Tooltip } from "../../../ui";
import { otherColor, patchStudio, swapColor, toggleLayout, useStudio, type BrushPreset } from "../state";
import { zoomFit, zoomTo } from "../stage/store";
import { addCels, celAt, celsOf } from "../layers/cels";
import { CAMERA, findTrack } from "../inspect/anim";
import { cameraAt, keyCamera, resetCamera } from "./camera";
import { createPaintLayer, paintLayers, setActiveGroup, setPaintTarget } from "./actions";
import { toolMeta } from "./catalog";
import { useSwatches } from "./palettes";
import { pickFromStage } from "./view";
import "./tools.css";

/* ------------------------------------------------------------ pieces */

function Opt({ label, children, wide, bare }: { label: string; children: ReactNode; wide?: boolean; bare?: boolean }) {
  return (
    <div className="opt" data-wide={wide ? "" : undefined} title={bare ? undefined : label}>
      {bare ? null : <span className="opt__label">{label}</span>}
      {children}
    </div>
  );
}

function Sep() {
  return <span className="opt-sep" role="separator" aria-orientation="vertical" />;
}

const pct = (v: number) => `${Math.round(v * 100)}%`;

function ColorOpt({ label = "Colour", value, onChange, bare }: { label?: string; value: string; onChange: (c: string) => void; bare?: boolean }) {
  const swatches = useSwatches();
  return (
    <Opt label={label} bare={bare}>
      <ColorField size="sm" value={value} onChange={onChange} swatches={swatches} onEyedropper={pickFromStage} aria-label={label} className="opt-color" />
    </Opt>
  );
}

function CurrentColor() {
  const color = useStudio((s) => s.color);
  const other = useStudio((s) => otherColor(s));
  // The one colour of the tool: the swatch says what it is, so no label (room in narrow windows).
  // Beside it, the other of the last two colours used: line and fill swap with X, no picker.
  return (
    <>
      <ColorOpt value={color} onChange={(c) => patchStudio({ color: c })} bare />
      {other && (
        <Tooltip label={`Last colour, ${other}`} shortcut="x">
          <button type="button" className="opt-other-color" style={{ "--swatch": other } as CSSProperties} aria-label={`Switch to the last colour, ${other}`} aria-keyshortcuts="X" onClick={() => swapColor()} />
        </Tooltip>
      )}
    </>
  );
}

/** A number field's class: narrow windows size it to the digits its largest value needs. */
function numClass(max: number): string {
  const digits = String(Math.floor(Math.abs(max))).length;
  return digits >= 4 ? "opt-num opt-num--4" : digits === 3 ? "opt-num opt-num--3" : "opt-num";
}

function Size({ value, onChange, label = "Size", max = 2000 }: { value: number; onChange: (v: number) => void; label?: string; max?: number }) {
  return (
    <Opt label={label}>
      <NumberField size="sm" value={value} onChange={(v) => onChange(Math.max(1, Math.min(max, v)))} min={1} max={max} step={1} unit="px" aria-label={label} className={numClass(max)} />
    </Opt>
  );
}

/**
 * A 0–1 amount as a slider with its value. In the narrowest bars the slider
 * folds into its value, a button that opens the slider (tools.css swaps them).
 */
function Amount({ label, value, onChange, min = 0, max = 1, step = 0.01 }: { label: string; value: number; onChange: (v: number) => void; min?: number; max?: number; step?: number }) {
  const slider = (
    <Slider value={value} onChange={onChange} min={min} max={max} step={step} aria-label={label} valueText={pct} showValue={pct} className="opt-slider" />
  );
  return (
    <Opt label={label}>
      {slider}
      <Popover
        label={label}
        placement="bottom-start"
        trigger={
          <Button size="sm" variant="ghost" className="opt-amount" title={`${label}: ${pct(value)}`} aria-label={`${label}: ${pct(value)}`}>
            <span className="mono tnum">{pct(value)}</span>
          </Button>
        }
      >
        <div className="opt-amount__pop">
          <span className="opt__label">{label}</span>
          {slider}
        </div>
      </Popover>
    </Opt>
  );
}

/* ------------------------------------------------------------ per tool */

/** Brush presets, as the engine names them (`paint` brush), with what each is for. */
const PRESETS: { value: BrushPreset; name: string; desc: string }[] = [
  { value: "round", name: "Round", desc: "Soft or hard, set by hardness" },
  { value: "pencil", name: "Pencil", desc: "Grainy and thin" },
  { value: "ink", name: "Ink", desc: "Hard edge; pressure sets the size" },
  { value: "marker", name: "Marker", desc: "Flat; builds up where strokes overlap" },
  { value: "airbrush", name: "Airbrush", desc: "Very soft, for glow and mist" },
  { value: "watercolor", name: "Watercolour", desc: "Soft wash with darker edges" },
  { value: "chalk", name: "Chalk", desc: "Coarse texture, broken edges" },
  { value: "blur", name: "Blur", desc: "Softens what is already painted; no colour" },
];

/**
 * The brush preset and its less-used settings (hardness, flow) in one popover,
 * so the bar keeps to what changes stroke by stroke: colour, size, opacity.
 */
function BrushPicker() {
  const b = useStudio((s) => s.brush);
  const set = (p: Partial<typeof b>) => patchStudio((s) => ({ brush: { ...s.brush, ...p } }));
  const value = b.preset === "eraser" ? "round" : b.preset;
  const current = PRESETS.find((p) => p.value === value) ?? PRESETS[0];
  const list = useRef<HTMLDivElement | null>(null);
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const i = PRESETS.indexOf(current);
    const step = e.key === "ArrowDown" || e.key === "ArrowRight" ? 1 : e.key === "ArrowUp" || e.key === "ArrowLeft" ? -1 : 0;
    const to = e.key === "Home" ? 0 : e.key === "End" ? PRESETS.length - 1 : step ? (i + step + PRESETS.length) % PRESETS.length : -1;
    if (to < 0) return;
    e.preventDefault();
    set({ preset: PRESETS[to].value });
    list.current?.querySelectorAll<HTMLElement>("[role=radio]")[to]?.focus();
  };
  return (
    <Popover
      label="Brush"
      placement="bottom-start"
      trigger={
        <Button size="sm" variant="ghost" iconRight="chevron-down" className="opt-brush" title={`${current.name}: ${current.desc}`} aria-label={`Brush: ${current.name}`}>
          {current.name}
        </Button>
      }
    >
      <div className="brush-pick">
        <div ref={list} role="radiogroup" aria-label="Brush preset" className="brush-pick__list" onKeyDown={onKeyDown}>
          {PRESETS.map((p) => (
            <button
              key={p.value}
              type="button"
              role="radio"
              aria-checked={p.value === value}
              tabIndex={p.value === value ? 0 : -1}
              data-autofocus={p.value === value ? "" : undefined}
              className="brush-pick__item"
              onClick={() => set({ preset: p.value })}
            >
              <span className="brush-pick__name">{p.name}</span>
              <span className="brush-pick__desc">{p.desc}</span>
            </button>
          ))}
        </div>
        <div className="brush-pick__amounts">
          {/* Blur has no edge or build-up to set. */}
          {value === "blur" ? null : (
            <>
              <Amount label="Hardness" value={b.hardness} onChange={(v) => set({ hardness: v })} />
              <Amount label="Flow" value={b.flow} onChange={(v) => set({ flow: Math.max(0.01, v) })} />
            </>
          )}
          <Stabilize />
        </div>
      </div>
    </Popover>
  );
}

/**
 * Where the raster tools paint: the selected paint layer, picked from a menu of
 * the scene's paint layers or made new. First in the bar, so it never scrolls
 * out of a narrow window: nothing paints without it.
 */
function PaintLayerOpt() {
  const selection = useUi((u) => u.selection);
  const nodes = useStudio((s) => s.view?.scene.nodes ?? null);
  const [busy, setBusy] = useState(false);
  const target = selection.map((id) => nodes?.[id]).find((n) => n?.type === "paint") ?? null;
  const layers = nodes ? paintLayers() : [];
  const make = () => {
    setBusy(true);
    void createPaintLayer().finally(() => setBusy(false));
  };
  if (!target && layers.length === 0) {
    return (
      <Button size="sm" variant="secondary" icon="paint-layer" loading={busy} onClick={make} className="opt-new-layer" aria-label="New paint layer" title="New paint layer: brush, eraser and fill paint on a paint layer">
        <span className="opt-new-layer__text">New paint layer</span>
      </Button>
    );
  }
  const name = target ? target.name || target.id : "Pick a layer";
  return (
    <Opt label="Layer">
      <Menu
        label="Paint layer"
        placement="bottom-start"
        trigger={
          <Button
            size="sm"
            variant="ghost"
            iconRight="chevron-down"
            loading={busy}
            className="opt-layer"
            data-missing={target ? undefined : ""}
            title={target ? `Painting on ${name}` : "Pick the paint layer to paint on"}
            aria-label={target ? `Paint layer: ${name}` : "Pick a paint layer"}
          >
            <span className="truncate">{name}</span>
          </Button>
        }
      >
        {layers.map((n) => (
          <MenuItem key={n.id} checked={n.id === target?.id} onSelect={() => setPaintTarget(n.id)} textValue={n.name || n.id}>
            {n.name || n.id}
          </MenuItem>
        ))}
        <MenuSeparator />
        <MenuItem icon="plus" onSelect={make}>
          New paint layer
        </MenuItem>
      </Menu>
    </Opt>
  );
}

/** Frame by frame (shots): the drawing shown at this frame and a new one from here. */
function CelOpt() {
  const selection = useUi((u) => u.selection);
  const scene = useStudio((s) => s.view?.scene ?? null);
  const frame = useStudio((s) => s.frame);
  const [busy, setBusy] = useState(false);
  const target = selection.map((id) => scene?.nodes[id]).find((n) => n?.type === "paint") ?? null;
  if (!scene || scene.kind !== "shot" || !target) return null;
  const count = celsOf(target).length;
  const shown = celAt(scene, target, frame);
  const targets = selection.filter((id) => scene.nodes[id]?.type === "paint");
  const add = () => {
    setBusy(true);
    void addCels(targets).finally(() => setBusy(false));
  };
  return (
    <>
      <Sep />
      <Opt label="Cel">
        {targets.length > 1 ? (
          <span className="opt-cel mono" title={`${targets.length} paint layers selected: a new cel lands on each`}>
            {targets.length} layers
          </span>
        ) : (
          <span className="opt-cel mono" title={`Drawing ${shown + 1} of ${count} shows at frame ${frame}`}>
            {shown + 1}/{count}
          </span>
        )}
        <IconButton size="sm" icon="plus" iconSize={14} label={targets.length > 1 ? `New cel on ${targets.length} layers from frame ${frame}` : `New cel from frame ${frame}`} shortcut="shift+n" disabled={busy} onClick={add} />
      </Opt>
    </>
  );
}

/** Stabiliser string for the brush and eraser (shared: one hand, one setting). */
function Stabilize() {
  const v = useStudio((s) => s.brush.stabilize ?? 0);
  return <Amount label="Stabilizer" value={v} onChange={(x) => patchStudio((s) => ({ brush: { ...s.brush, stabilize: x } }))} />;
}

function BrushOptions() {
  const b = useStudio((s) => s.brush);
  const set = (p: Partial<typeof b>) => patchStudio((s) => ({ brush: { ...s.brush, ...p } }));
  return (
    <>
      <PaintLayerOpt />
      <CelOpt />
      <Sep />
      <CurrentColor />
      <Sep />
      <BrushPicker />
      <Sep />
      <Size value={b.size} onChange={(v) => set({ size: v })} />
      {/* Blur has no colour: its opacity is how strongly it softens. */}
      <Amount label={b.preset === "blur" ? "Strength" : "Opacity"} value={b.opacity} onChange={(v) => set({ opacity: v })} />
    </>
  );
}

function EraserOptions() {
  const size = useStudio((s) => s.eraserSize);
  return (
    <>
      <PaintLayerOpt />
      <CelOpt />
      <Sep />
      <Size value={size} onChange={(v) => patchStudio({ eraserSize: v })} />
      <Stabilize />
    </>
  );
}

function InkOptions() {
  const ink = useStudio((s) => s.ink);
  const set = (p: Partial<typeof ink>) => patchStudio((s) => ({ ink: { ...s.ink, ...p } }));
  return (
    <>
      <CurrentColor />
      <Sep />
      <Size value={ink.size} onChange={(v) => set({ size: v })} max={500} />
      <Amount label="Thinning" value={ink.thinning} onChange={(v) => set({ thinning: v })} />
      <Amount label="Taper" value={ink.taper} onChange={(v) => set({ taper: v })} />
      <Amount label="Smoothing" value={ink.smoothing} onChange={(v) => set({ smoothing: v })} />
    </>
  );
}

function FillOptions() {
  const f = useStudio((s) => s.fill);
  const set = (p: Partial<typeof f>) => patchStudio((s) => ({ fill: { ...s.fill, ...p } }));
  return (
    <>
      <PaintLayerOpt />
      <CelOpt />
      <Sep />
      <CurrentColor />
      <Sep />
      <Amount label="Tolerance" value={f.tolerance} onChange={(v) => set({ tolerance: v })} />
      <Opt label="Expand">
        <NumberField size="sm" value={f.expand} onChange={(v) => set({ expand: Math.max(0, Math.min(64, v)) })} min={0} max={64} step={1} unit="px" aria-label="Expand" className="opt-num" />
      </Opt>
      <Opt label="Sample">
        <Segmented
          size="sm"
          label="Sample"
          value={f.sample}
          onChange={(v) => set({ sample: v })}
          options={[
            { value: "layer", label: "Layer", title: "Regions of this layer" },
            { value: "merged", label: "Merged", title: "Regions bounded by line art on all layers" },
          ]}
        />
      </Opt>
    </>
  );
}

function ShapeOptions() {
  const sh = useStudio((s) => s.shape);
  const set = (p: Partial<typeof sh>) => patchStudio((s) => ({ shape: { ...s.shape, ...p } }));
  return (
    <>
      <Opt label="Fill">
        <Toggle checked={sh.filled} onChange={(v) => set({ filled: v })} aria-label="Fill shapes" />
      </Opt>
      <CurrentColor />
      <Sep />
      <Opt label="Stroke">
        <NumberField size="sm" value={sh.strokeWidth} onChange={(v) => set({ strokeWidth: Math.max(0, Math.min(500, v)) })} min={0} max={500} step={1} unit="px" aria-label="Stroke width" className={numClass(500)} />
      </Opt>
      <ColorOpt label="Stroke colour" value={sh.stroke} onChange={(c) => set({ stroke: c })} />
    </>
  );
}

const FONTS = ["Inter", "Instrument Serif", "Helvetica", "Arial", "Georgia", "Times New Roman", "Courier New", "Menlo"];
const WEIGHTS = [
  { value: "300", label: "Light" },
  { value: "400", label: "Regular" },
  { value: "500", label: "Medium" },
  { value: "600", label: "Semibold" },
  { value: "700", label: "Bold" },
  { value: "800", label: "Extra bold" },
  { value: "900", label: "Black" },
];

function TextOptions() {
  const t = useStudio((s) => s.text);
  const set = (p: Partial<typeof t>) => patchStudio((s) => ({ text: { ...s.text, ...p } }));
  const fonts = FONTS.includes(t.font) ? FONTS : [t.font, ...FONTS];
  return (
    <>
      <CurrentColor />
      <Sep />
      <Opt label="Font">
        <Select size="sm" variant="ghost" value={t.font} onChange={(v) => set({ font: v })} options={fonts.map((f) => ({ value: f, label: f }))} aria-label="Font" />
      </Opt>
      <Size value={t.size} onChange={(v) => set({ size: v })} max={1000} />
      <Opt label="Weight">
        <Select
          size="sm"
          variant="ghost"
          value={String(t.weight)}
          onChange={(v) => set({ weight: Number(v) })}
          options={WEIGHTS.some((w) => w.value === String(t.weight)) ? WEIGHTS : [{ value: String(t.weight), label: String(t.weight) }, ...WEIGHTS]}
          aria-label="Weight"
        />
      </Opt>
    </>
  );
}

function SelectOptions() {
  const count = useUi((u) => u.selection.length);
  const group = useStudio(
    (s) => (s.activeGroup ? { id: s.activeGroup, name: s.view?.scene.nodes?.[s.activeGroup]?.name ?? s.activeGroup } : null),
    shallowEqual,
  );
  return (
    <>
      <span className="opt-text mono tnum">{count === 0 ? "Nothing selected" : `${count} selected`}</span>
      {group && (
        <>
          <Sep />
          <span className="opt-text">
            In <strong>{group.name}</strong>
          </span>
          <Button size="sm" variant="ghost" kbd="escape" onClick={() => setActiveGroup(null)}>
            Leave group
          </Button>
        </>
      )}
    </>
  );
}

function ViewOptions() {
  const zoom = useStudio((s) => s.viewport?.zoom ?? 1);
  return (
    <>
      <span className="opt-text mono tnum">{Math.round(zoom * 1000) / 10}%</span>
      <Button size="sm" variant="ghost" kbd="mod+0" onClick={zoomFit}>
        Fit
      </Button>
      <Button size="sm" variant="ghost" kbd="mod+1" onClick={() => zoomTo(1)}>
        100%
      </Button>
    </>
  );
}

const CAMERA_MODES = [
  { value: "move", label: "Move" },
  { value: "zoom", label: "Zoom" },
  { value: "turn", label: "Turn" },
] as const;

function CameraOptions() {
  const mode = useStudio((s) => s.cameraMode);
  const doc = useStudio((s) => s.view?.scene ?? null);
  const frame = useStudio((s) => s.frame);
  const layout = useStudio((s) => s.view?.layout === true);
  if (!doc) return null;
  const cam = cameraAt(doc, frame);
  const shot = doc.kind === "shot";
  const animated = shot && (["x", "y", "zoom", "rotate"] as const).some((p) => findTrack(doc, CAMERA, p));
  const r1 = (v: number) => Math.round(v * 10) / 10;
  return (
    <>
      <Opt label="Drag">
        <Segmented size="sm" label="What a drag does" value={mode} options={CAMERA_MODES} onChange={(v) => patchStudio({ cameraMode: v })} />
      </Opt>
      <span className="opt-text opt-readout mono tnum" title={`Camera at frame ${frame}: centre, zoom, turn`}>
        {r1(cam.x)}, {r1(cam.y)} · {r1(cam.zoom * 100)}% · {r1(cam.rotate)}°
      </span>
      {shot && (
        <Button size="sm" variant="ghost" icon="keyframe" onClick={keyCamera} aria-label="Key camera" title={`Key x, y, zoom and turn at frame ${frame}: start a camera move here`}>
          <span className="opt-key-camera__text">Key camera</span>
        </Button>
      )}
      <Button size="sm" variant="ghost" onClick={resetCamera} title="Centre the camera on the artboard at 100%, level">
        Reset
      </Button>
      <Button size="sm" variant={layout ? "secondary" : "ghost"} icon="layers" aria-pressed={layout} onClick={toggleLayout} title="Layout view: see the whole scene with the camera's frame over it (Shift+C)">
        Layout
      </Button>
      {animated && <span className="opt-text">Animated · drags key frame {frame}</span>}
    </>
  );
}

function EyedropperOptions() {
  return <CurrentColor />;
}

function optionsFor(tool: ToolId): ReactNode {
  switch (tool) {
    case "select":
      return <SelectOptions />;
    case "hand":
    case "zoom":
      return <ViewOptions />;
    case "camera":
      return <CameraOptions />;
    case "pen":
    case "rect":
    case "ellipse":
      return <ShapeOptions />;
    case "text":
      return <TextOptions />;
    case "ink":
      return <InkOptions />;
    case "brush":
      return <BrushOptions />;
    case "eraser":
      return <EraserOptions />;
    case "bucket":
      return <FillOptions />;
    case "eyedropper":
      return <EyedropperOptions />;
    default:
      return null;
  }
}

/**
 * The tool's settings. When they are wider than the bar, the cut edge fades
 * (`data-more-left` / `data-more-right`) and the mouse wheel scrolls them sideways.
 */
function OptionsBody({ children }: { children: ReactNode }) {
  const ref = useRef<HTMLDivElement | null>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el) return undefined;
    const mark = () => {
      const left = el.scrollLeft > 1;
      const right = el.scrollLeft + el.clientWidth < el.scrollWidth - 1;
      if (left !== el.hasAttribute("data-more-left")) el.toggleAttribute("data-more-left", left);
      if (right !== el.hasAttribute("data-more-right")) el.toggleAttribute("data-more-right", right);
    };
    const onWheel = (e: WheelEvent) => {
      if (el.scrollWidth <= el.clientWidth || Math.abs(e.deltaY) <= Math.abs(e.deltaX)) return;
      e.preventDefault();
      el.scrollLeft += e.deltaY;
    };
    mark();
    el.addEventListener("scroll", mark, { passive: true });
    el.addEventListener("wheel", onWheel, { passive: false });
    const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(mark);
    ro?.observe(el);
    // Content changes width too (another tool, a preset with other settings).
    const mo = new MutationObserver(mark);
    mo.observe(el, { childList: true, subtree: true });
    return () => {
      el.removeEventListener("scroll", mark);
      el.removeEventListener("wheel", onWheel);
      ro?.disconnect();
      mo.disconnect();
    };
  }, []);
  return (
    <div ref={ref} className="studio-options__body">
      {children}
    </div>
  );
}

/** Options bar for the active tool. */
export function OptionsBar() {
  const tool = useUi((u) => u.tool);
  const hasView = useStudio((s) => s.view !== null);
  const meta = toolMeta(tool);
  return (
    <div className="studio-options" role="toolbar" aria-label={`${meta.label} options`}>
      <span className="studio-options__name">
        {meta.label}
        <Kbd combo={meta.key} className="studio-options__key" />
      </span>
      {hasView && (
        <OptionsBody>
          <Sep />
          {optionsFor(tool)}
        </OptionsBody>
      )}
      <span className="studio-options__hint truncate" title={meta.hint}>
        <span>{meta.hint}</span>
      </span>
    </div>
  );
}
