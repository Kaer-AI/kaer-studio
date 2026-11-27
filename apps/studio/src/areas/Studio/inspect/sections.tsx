/**
 * Inspect sections for a node selection: Transform, Appearance, Fill, Stroke,
 * Effects, Type and Animation (docs/UI.md, Right pane). Multi-selection shows
 * the fields every selected node has; differing values show as mixed.
 */
import type { ReactNode } from "react";
import { Icon } from "../../../icons";
import { IconButton } from "../../../ui";
import { geomOf, setStudioFrame, useStudio, type SceneDoc, type SceneNode } from "../state";
import { findTrack, propLabel, shadowOf, strokeOf, trackIndex, type EditOp } from "./anim";
import { runOps, useDoc, useFrame, useNodeBinding, type Binding } from "./bindings";
import { BindingKey, ColorProp, NumProp, Row, Section, SectionAction, SegProp, SelectProp, TextAreaProp, TextProp, ToggleProp } from "./fields";
import { GradientEditor, isGradient } from "./gradient";

const SHAPES = new Set(["rect", "ellipse", "path", "text"]);

/** A field plus its key diamond. */
function Cell({ b, label, children }: { b: Binding; label: string; children: ReactNode }) {
  return (
    <div className="insp-cell">
      {children}
      <BindingKey b={b} label={label} />
    </div>
  );
}

/** Map a binding's value both ways (e.g. numeric weight ↔ string option). */
function mapBinding(b: Binding, read: (v: unknown) => unknown, write: (v: unknown) => unknown): Binding {
  return { ...b, value: read(b.value), commit: (v) => b.commit(write(v)) };
}

/* ------------------------------------------------------------------ transform */

/** Local geometry centre: the inverse CTM applied to the centre of the frame-space bounds. */
function pivotFallback(node: SceneNode): [number, number] | null {
  const w = typeof node.w === "number" ? node.w : null;
  const h = typeof node.h === "number" ? node.h : null;
  if (w != null && h != null) return [w / 2, h / 2];
  if (node.type === "ellipse") return [0, 0];
  const g = geomOf(node.id);
  if (!g) return null;
  const [a, b, c, d, e, f] = g.ctm;
  const det = a * d - b * c;
  if (Math.abs(det) < 1e-12) return null;
  const px = g.bounds[0] + g.bounds[2] / 2 - e;
  const py = g.bounds[1] + g.bounds[3] / 2 - f;
  return [(d * px - c * py) / det, (-b * px + a * py) / det];
}

function Transform({ nodes }: { nodes: SceneNode[] }) {
  const x = useNodeBinding(nodes, "x");
  const y = useNodeBinding(nodes, "y");
  const rot = useNodeBinding(nodes, "rotate");
  const sx = useNodeBinding(nodes, "scale_x");
  const sy = useNodeBinding(nodes, "scale_y");
  const pivot = useNodeBinding(nodes, "pivot");
  const opacity = useNodeBinding(nodes, "opacity");
  const allHave = (p: string) => nodes.every((n) => typeof n[p] === "number");
  const sized = allHave("w") && allHave("h");
  const w = useNodeBinding(nodes, "w");
  const h = useNodeBinding(nodes, "h");
  const isRect = nodes.every((n) => n.type === "rect");
  const r = useNodeBinding(nodes, "r");
  const isEllipse = nodes.every((n) => n.type === "ellipse");
  const rx = useNodeBinding(nodes, "rx");
  const ry = useNodeBinding(nodes, "ry");
  const fallback = nodes.length === 1 ? pivotFallback(nodes[0]) : null;
  const pv = (v: unknown): [number, number] | null => (Array.isArray(v) && v.length === 2 && v.every((n) => typeof n === "number") ? (v as [number, number]) : fallback);
  return (
    <Section title="Transform">
      <Row label="Position">
        <Cell b={x} label="x">
          <NumProp b={x} label="X" name="X position" />
        </Cell>
        <Cell b={y} label="y">
          <NumProp b={y} label="Y" name="Y position" />
        </Cell>
      </Row>
      <Row label="Rotate">
        <Cell b={rot} label="rotate">
          <NumProp b={rot} label="°" name="Rotation" step={1} precision={1} />
        </Cell>
        <Cell b={opacity} label="opacity">
          <NumProp b={opacity} label="α" name="Opacity" unit="%" scale={100} min={0} max={100} fallback={100} />
        </Cell>
      </Row>
      <Row label="Scale">
        <Cell b={sx} label="scale x">
          <NumProp b={sx} label="W" name="Scale X" step={0.01} precision={2} fallback={1} />
        </Cell>
        <Cell b={sy} label="scale y">
          <NumProp b={sy} label="H" name="Scale Y" step={0.01} precision={2} fallback={1} />
        </Cell>
      </Row>
      <Row label="Pivot">
        <Cell b={pivot} label="pivot">
          <NumProp b={pivot} label="X" name="Pivot X" fromValue={(v) => pv(v)?.[0] ?? null} toValue={(n) => [n, pv(pivot.value)?.[1] ?? 0]} />
        </Cell>
        <div className="insp-cell">
          <NumProp b={pivot} label="Y" name="Pivot Y" fromValue={(v) => pv(v)?.[1] ?? null} toValue={(n) => [pv(pivot.value)?.[0] ?? 0, n]} />
          <span className="insp-key-gap" />
        </div>
      </Row>
      {sized && (
        <Row label="Size">
          <Cell b={w} label="width">
            <NumProp b={w} label="W" name="Width" min={0} />
          </Cell>
          <Cell b={h} label="height">
            <NumProp b={h} label="H" name="Height" min={0} />
          </Cell>
        </Row>
      )}
      {isRect && (
        <Row label="Radius">
          <Cell b={r} label="radius">
            <NumProp b={r} label="R" name="Corner radius" min={0} />
          </Cell>
          <span className="insp-cell" />
        </Row>
      )}
      {isEllipse && (
        <Row label="Radii">
          <Cell b={rx} label="rx">
            <NumProp b={rx} label="RX" name="Horizontal radius" min={0} />
          </Cell>
          <Cell b={ry} label="ry">
            <NumProp b={ry} label="RY" name="Vertical radius" min={0} />
          </Cell>
        </Row>
      )}
    </Section>
  );
}

/* ------------------------------------------------------------------ appearance */

const BLENDS = [
  "normal",
  "multiply",
  "screen",
  "overlay",
  "darken",
  "lighten",
  "color-dodge",
  "color-burn",
  "hard-light",
  "soft-light",
  "difference",
  "exclusion",
  "hue",
  "saturation",
  "color",
  "luminosity",
] as const;

const BLEND_OPTIONS = BLENDS.map((b) => ({ value: b, label: b.replace(/-/g, " ").replace(/^\w/, (c) => c.toUpperCase()) }));

function Appearance({ nodes }: { nodes: SceneNode[] }) {
  const blend = useNodeBinding(nodes, "blend");
  const visible = useNodeBinding(nodes, "visible");
  return (
    <Section title="Appearance">
      <Row label="Blend">
        <Cell b={blend} label="blend">
          <SelectProp b={blend} name="Blend mode" options={BLEND_OPTIONS} />
        </Cell>
      </Row>
      <Row label="Visible">
        <Cell b={visible} label="visible">
          <ToggleProp b={visible} name="Visible" />
        </Cell>
      </Row>
    </Section>
  );
}

/* ------------------------------------------------------------------ switch */

/** Select value for "no switch" (every child drawn); not a name a child can have. */
const ALL_CHILDREN = "\u0000all";

/** Child names every selected group has, in the first group's order. */
export function switchChoices(doc: SceneDoc | null, nodes: SceneNode[]): string[] {
  if (!doc || nodes.length === 0) return [];
  const lists = nodes.map((n) => (n.children ?? []).map((c) => doc.nodes[c]?.name ?? "").filter(Boolean));
  const [first, ...rest] = lists;
  return [...new Set(first)].filter((name) => rest.every((l) => l.includes(name)));
}

/**
 * A group's `switch`: the one child it draws (replacement animation: eyes,
 * mouth shapes, poses). Keyed values hold until the next key.
 */
function Switch({ nodes }: { nodes: SceneNode[] }) {
  const doc = useDoc();
  const sw = useNodeBinding(nodes, "switch");
  const names = switchChoices(doc, nodes);
  if (names.length < 2 && (sw.value == null || sw.value === "") && !sw.key) return null;
  const shown = mapBinding(
    sw,
    (v) => (v == null || v === "" ? ALL_CHILDREN : String(v)),
    (v) => (v === ALL_CHILDREN ? null : v),
  );
  const options = [{ value: ALL_CHILDREN, label: "All children" }, ...names.map((n) => ({ value: n, label: n }))];
  return (
    <Section title="Switch">
      <Row label="Shows">
        <Cell b={sw} label="switch">
          <SelectProp b={shown} name="Child shown" options={options} />
        </Cell>
      </Row>
      <p className="insp-note insp-note--row insp-note--wrap">One child at a time. Key it for blinks, mouth shapes and poses, or use Add motion in the timeline.</p>
    </Section>
  );
}

/* ------------------------------------------------------------------ fill */

type FillMode = "none" | "solid" | "linear" | "radial";

function fillMode(v: unknown): FillMode {
  if (v == null || v === "none") return "none";
  if (isGradient(v)) return (v as { type?: string }).type === "radial" ? "radial" : "linear";
  return "solid";
}

function Fill({ nodes }: { nodes: SceneNode[] }) {
  const fill = useNodeBinding(nodes, "fill");
  const mode: FillMode | "" = fill.mixed ? "" : fillMode(fill.value);
  const setMode = (m: FillMode) => {
    const cur = fill.value;
    const firstColor = typeof cur === "string" && cur !== "none" ? cur : isGradient(cur) ? (cur.stops[0]?.[1] ?? "#000000") : "#141414";
    if (m === "none") void fill.commit("none");
    else if (m === "solid") void fill.commit(firstColor);
    else {
      const stops = isGradient(cur) ? cur.stops : [[0, firstColor], [1, "#ffffff"]];
      void fill.commit(m === "linear" ? { type: "linear", x1: 0, y1: 0, x2: 0, y2: 1, stops } : { type: "radial", cx: 0.5, cy: 0.5, r: 0.5, stops });
    }
  };
  const segMode: Binding = {
    value: mode,
    mixed: fill.mixed,
    key: null,
    commit: (v) => {
      setMode(v as FillMode);
      return Promise.resolve(true);
    },
  };
  return (
    <Section title="Fill" actions={<BindingKey b={fill} label="fill" />}>
      <Row label="Type">
        <SegProp
          b={segMode}
          name="Fill type"
          options={[
            { value: "none", label: "None" },
            { value: "solid", label: "Solid" },
            { value: "linear", label: "Linear" },
            { value: "radial", label: "Radial" },
          ]}
        />
      </Row>
      {(mode === "solid" || (fill.mixed && !isGradient(fill.value))) && (
        <Row label="Colour">
          <ColorProp b={fill} name="Fill colour" />
        </Row>
      )}
      {(mode === "linear" || mode === "radial") && <GradientEditor b={fill} />}
    </Section>
  );
}

/* ------------------------------------------------------------------ stroke */

function parseDash(s: string): number[] {
  return s
    .split(/[\s,]+/)
    .map((p) => Number(p))
    .filter((n) => Number.isFinite(n) && n >= 0);
}

function Stroke({ nodes }: { nodes: SceneNode[] }) {
  const stroke = useNodeBinding(nodes, "stroke");
  const color = useNodeBinding(nodes, "stroke.color");
  const width = useNodeBinding(nodes, "stroke.width");
  const cap = useNodeBinding(nodes, "stroke.cap");
  const join = useNodeBinding(nodes, "stroke.join");
  const dash = useNodeBinding(nodes, "stroke.dash");
  const has = nodes.some((n) => strokeOf(n.stroke) !== null) || (stroke.key !== null && stroke.key !== "none");
  const dashText = mapBinding(dash, (v) => (Array.isArray(v) ? v.join(" ") : ""), (v) => parseDash(String(v)));
  const gradient = !color.mixed && isGradient(color.value);
  return (
    <Section
      title="Stroke"
      actions={
        has ? (
          <SectionAction icon="minus" label="Remove stroke" onClick={() => void stroke.commit("none")} />
        ) : (
          <SectionAction icon="plus" label="Add stroke" onClick={() => void stroke.commit({ color: "#141414", width: 2, cap: "round", join: "round" })} />
        )
      }
    >
      {has ? (
        <>
          <Row label="Colour">
            <Cell b={color} label="stroke colour">
              {gradient ? <span className="insp-note">Gradient</span> : <ColorProp b={color} name="Stroke colour" />}
            </Cell>
          </Row>
          <Row label="Width">
            <Cell b={width} label="stroke width">
              <NumProp b={width} label="W" name="Stroke width" min={0} step={0.5} precision={1} fallback={2} />
            </Cell>
            <div className="insp-cell">
              <TextProp b={dashText} name="Dash pattern" placeholder="Dash" mono />
              <span className="insp-key-gap" />
            </div>
          </Row>
          <Row label="Cap">
            <Cell b={cap} label="stroke cap">
              <SegProp
                b={cap}
                name="Line cap"
                options={[
                  { value: "butt", label: "Butt" },
                  { value: "round", label: "Round" },
                  { value: "square", label: "Square" },
                ]}
              />
            </Cell>
          </Row>
          <Row label="Join">
            <Cell b={join} label="stroke join">
              <SegProp
                b={join}
                name="Line join"
                options={[
                  { value: "miter", label: "Miter" },
                  { value: "round", label: "Round" },
                  { value: "bevel", label: "Bevel" },
                ]}
              />
            </Cell>
          </Row>
        </>
      ) : (
        <p className="insp-empty">No stroke.</p>
      )}
    </Section>
  );
}

/* ------------------------------------------------------------------ effects */

function Effects({ nodes }: { nodes: SceneNode[] }) {
  const blur = useNodeBinding(nodes, "blur");
  const shadow = useNodeBinding(nodes, "shadow");
  const dx = useNodeBinding(nodes, "shadow.dx");
  const dy = useNodeBinding(nodes, "shadow.dy");
  const sblur = useNodeBinding(nodes, "shadow.blur");
  const scolor = useNodeBinding(nodes, "shadow.color");
  const has = nodes.some((n) => shadowOf(n.shadow) !== null) || (shadow.key !== null && shadow.key !== "none");
  return (
    <Section title="Effects">
      <Row label="Blur">
        <Cell b={blur} label="blur">
          <NumProp b={blur} label="px" name="Blur" min={0} step={0.5} precision={1} />
        </Cell>
      </Row>
      <Row label="Shadow">
        {has ? (
          <>
            <Cell b={scolor} label="shadow colour">
              <ColorProp b={scolor} name="Shadow colour" />
            </Cell>
            <IconButton size="sm" icon="minus" label="Remove shadow" iconSize={14} onClick={() => void shadow.commit(null)} />
          </>
        ) : (
          <button type="button" className="insp-add" onClick={() => void shadow.commit({ dx: 0, dy: 4, blur: 8, color: "#00000066" })}>
            <Icon name="plus" size={12} /> Add shadow
          </button>
        )}
      </Row>
      {has && (
        <>
          <Row label="Offset">
            <Cell b={dx} label="shadow x">
              <NumProp b={dx} label="X" name="Shadow X offset" />
            </Cell>
            <Cell b={dy} label="shadow y">
              <NumProp b={dy} label="Y" name="Shadow Y offset" />
            </Cell>
          </Row>
          <Row label="Softness">
            <Cell b={sblur} label="shadow blur">
              <NumProp b={sblur} label="px" name="Shadow blur" min={0} step={0.5} precision={1} />
            </Cell>
          </Row>
        </>
      )}
    </Section>
  );
}

/* ------------------------------------------------------------------ type */

const WEIGHTS = [100, 200, 300, 400, 500, 600, 700, 800, 900].map((w) => ({ value: String(w), label: String(w) }));

function TypeSection({ nodes }: { nodes: SceneNode[] }) {
  const text = useNodeBinding(nodes, "text");
  const font = useNodeBinding(nodes, "font");
  const size = useNodeBinding(nodes, "size");
  const weight = useNodeBinding(nodes, "weight");
  const align = useNodeBinding(nodes, "align");
  const lh = useNodeBinding(nodes, "line_height");
  const ls = useNodeBinding(nodes, "letter_spacing");
  const weightStr = mapBinding(weight, (v) => (typeof v === "number" ? String(Math.round(v / 100) * 100) : v), (v) => Number(v));
  return (
    <Section title="Type">
      <Row label="Text" wide>
        <Cell b={text} label="text">
          <TextAreaProp b={text} name="Text" placeholder="Text" />
        </Cell>
      </Row>
      <Row label="Font">
        <Cell b={font} label="font">
          <TextProp b={font} name="Font family" placeholder="Inter" />
        </Cell>
      </Row>
      <Row label="Size">
        <Cell b={size} label="size">
          <NumProp b={size} label="px" name="Font size" min={1} fallback={48} />
        </Cell>
        <Cell b={weightStr} label="weight">
          <SelectProp b={weightStr} name="Font weight" options={WEIGHTS} />
        </Cell>
      </Row>
      <Row label="Align">
        <Cell b={align} label="align">
          <SegProp
            b={align}
            name="Text align"
            options={[
              { value: "start", label: "Left" },
              { value: "middle", label: "Centre" },
              { value: "end", label: "Right" },
            ]}
          />
        </Cell>
      </Row>
      <Row label="Spacing">
        <Cell b={lh} label="line height">
          <NumProp b={lh} label="↕" name="Line height" step={0.05} precision={2} min={0} fallback={1.2} />
        </Cell>
        <Cell b={ls} label="letter spacing">
          <NumProp b={ls} label="↔" name="Letter spacing" step={0.1} precision={1} />
        </Cell>
      </Row>
    </Section>
  );
}

/* ------------------------------------------------------------------ animation */

function Animation({ nodes }: { nodes: SceneNode[] }) {
  const doc = useDoc();
  const frame = useFrame();
  const shot = doc?.kind === "shot";
  const idx = trackIndex(doc);
  const groups = nodes.map((n) => ({ node: n, tracks: idx.get(n.id) ?? [] })).filter((g) => g.tracks.length > 0);
  if (!shot && groups.length === 0) return null;
  const clear = (id: string, prop: string) => {
    const t = findTrack(doc, id, prop);
    if (!t) return;
    const ops: EditOp[] = t.keys.map((k) => ({ op: "unkey", target: id, prop: t.prop, frame: k.frame }));
    void runOps(ops, `Remove ${propLabel(prop).toLowerCase()} animation`);
  };
  return (
    <Section title="Animation">
      {groups.length === 0 ? (
        <p className="insp-empty">
          No keys yet. Click a <span className="insp-inline-key" role="img" aria-label="key" /> next to a field to key it at frame <span className="mono">{frame}</span>.
        </p>
      ) : (
        groups.map((g) => (
          <div key={g.node.id} className="insp-anim">
            {nodes.length > 1 && <div className="insp-anim__node truncate">{g.node.name}</div>}
            {g.tracks.map((t) => (
              <div key={t.prop} className="insp-anim__track">
                <span className="insp-anim__prop truncate" title={t.prop}>
                  {propLabel(t.prop)}
                </span>
                <div className="insp-anim__keys">
                  {t.keys.map((k) => (
                    <button
                      key={k.frame}
                      type="button"
                      className="insp-anim__key mono"
                      data-current={k.frame === frame ? "" : undefined}
                      title={`Frame ${k.frame}${k.ease && k.ease !== "linear" ? ` · ${k.ease}` : ""}`}
                      onClick={() => setStudioFrame(k.frame)}
                    >
                      {k.frame}
                    </button>
                  ))}
                </div>
                <IconButton size="sm" icon="trash" iconSize={12} label={`Remove ${propLabel(t.prop).toLowerCase()} animation`} onClick={() => clear(g.node.id, t.prop)} />
              </div>
            ))}
          </div>
        ))
      )}
    </Section>
  );
}

/* ------------------------------------------------------------------ node inspector */

/** Everything Inspect shows for a selection. */
export function NodeInspector({ nodes }: { nodes: SceneNode[] }) {
  const touched = useStudio((s) => (nodes.length === 1 ? s.touchedBy[nodes[0].id] ?? null : null));
  const shapes = nodes.every((n) => SHAPES.has(n.type));
  const texts = nodes.every((n) => n.type === "text");
  const groups = nodes.every((n) => n.type === "group");
  const title = nodes.length === 1 ? nodes[0].name || nodes[0].id : `${nodes.length} layers`;
  const types = [...new Set(nodes.map((n) => n.type))];
  const typeLabel = types.length === 1 ? types[0] : "mixed";
  return (
    <div className="insp">
      <div className="insp-head">
        <Icon name={glyphFor(types.length === 1 ? types[0] : "group")} size={14} />
        <span className="insp-head__name truncate">{title}</span>
        <span className="insp-head__type">{typeLabel}</span>
        {touched && (
          <span className="insp-head__agent" title={`Last changed by ${touched.name}`}>
            <span className="insp-dot" style={{ background: touched.color }} />
            {touched.name}
          </span>
        )}
      </div>
      <Transform nodes={nodes} />
      <Appearance nodes={nodes} />
      {groups && <Switch nodes={nodes} />}
      {shapes && <Fill nodes={nodes} />}
      {shapes && <Stroke nodes={nodes} />}
      <Effects nodes={nodes} />
      {texts && <TypeSection nodes={nodes} />}
      <Animation nodes={nodes} />
    </div>
  );
}

/** Type glyph for a node type. */
export function glyphFor(type: string): "group" | "rect" | "ellipse" | "path" | "text" | "image" | "paint-layer" {
  switch (type) {
    case "rect":
      return "rect";
    case "ellipse":
      return "ellipse";
    case "path":
      return "path";
    case "text":
      return "text";
    case "image":
      return "image";
    case "paint":
      return "paint-layer";
    default:
      return "group";
  }
}
