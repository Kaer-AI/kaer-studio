/**
 * The scene SVG in the DOM: parse + sanitise once per new markup string, index
 * the `data-node` groups, size the root to the zoomed artboard (vector stays
 * crisp), cache local bounding boxes, and preview transforms by rewriting a
 * node group's `transform` attribute.
 */
import { getServer } from "../../../lib/api";
import { toSvg, type Box, type Mat } from "./matrix";

/** A mounted scene SVG. */
export interface SceneDom {
  svg: string;
  root: SVGSVGElement;
  /** node id → its `<g data-node>`. */
  nodes: Map<string, SVGGElement>;
  /** Artboard size from the markup (viewBox). */
  board: Box;
  bbox: Map<string, Box | null>;
  saved: Map<string, string | null>;
  hidden: Set<string>;
  /** Crop region (frame px) when the root is too large to size fully. */
  crop: Box | null;
}

const DROP_TAGS = new Set(["script", "style", "foreignobject", "iframe", "object", "embed", "audio", "video", "animate", "set", "animatemotion", "animatetransform", "handler", "listener"]);

/**
 * Parse + sanitise SVG markup into an element ready to insert. `prefix`
 * renames ids (and their url(#…) / href="#…" references) so several copies
 * can live in one page; `keepNodes: false` also drops the data-node marks.
 * Throws on bad markup.
 */
export function parseSvg(markup: string, prefix?: string, keepNodes = true): SVGSVGElement {
  const doc = new DOMParser().parseFromString(markup, "image/svg+xml");
  const root = doc.documentElement;
  if (!root || root.nodeName.toLowerCase() !== "svg" || doc.getElementsByTagName("parsererror").length > 0) {
    throw new Error("The scene SVG could not be read");
  }
  sanitize(root, prefix, keepNodes);
  return document.importNode(root, true) as unknown as SVGSVGElement;
}

function sanitize(root: Element, prefix: string | undefined, keepNodes: boolean): void {
  const base = getServer().base;
  const all = [root, ...Array.from(root.getElementsByTagName("*"))];
  for (const el of all) {
    if (DROP_TAGS.has(el.localName.toLowerCase())) {
      el.remove();
      continue;
    }
    for (const attr of Array.from(el.attributes)) {
      const name = attr.name.toLowerCase();
      if (name.startsWith("on")) {
        el.removeAttribute(attr.name);
        continue;
      }
      if (name === "href" || name === "xlink:href") {
        const v = attr.value.trim();
        if (v.startsWith("#")) {
          if (prefix) el.setAttributeNS(attr.namespaceURI, attr.name, `#${prefix}${v.slice(1)}`);
        } else if (v.startsWith("/assets/") || v.startsWith("/layers/")) {
          if (base) el.setAttributeNS(attr.namespaceURI, attr.name, base + v);
        } else if (!/^data:image\/(png|jpeg|webp|gif);/i.test(v)) {
          el.removeAttributeNS(attr.namespaceURI, attr.localName);
        }
        continue;
      }
      if (prefix) {
        if (name === "id") el.setAttribute("id", prefix + attr.value);
        else if (name === "data-node" && !keepNodes) el.removeAttribute(attr.name);
        else if (attr.value.includes("url(#")) el.setAttribute(attr.name, attr.value.replace(/url\(#/g, `url(#${prefix}`));
      }
    }
  }
}

function viewBoxOf(root: SVGSVGElement): Box {
  const vb = (root.getAttribute("viewBox") ?? "").split(/[\s,]+/).map(Number);
  if (vb.length === 4 && vb.every(Number.isFinite) && vb[2] > 0 && vb[3] > 0) return { x: vb[0], y: vb[1], w: vb[2], h: vb[3] };
  const w = Number(root.getAttribute("width")) || 1920;
  const h = Number(root.getAttribute("height")) || 1080;
  return { x: 0, y: 0, w, h };
}

/**
 * Replace the host's content with the parsed SVG and index its node groups.
 * `prefix` keeps def ids unique per host; `ghost` (onion skin) drops the
 * node marks so the copy is never hit-tested, and the scene background so
 * the ghost shows only the drawing instead of veiling the whole frame. A
 * ghost with `only` shows just those nodes (and what is inside them), so
 * what does not move is not tinted over the live frame.
 */
export function mountScene(host: HTMLElement, markup: string, prefix?: string, ghost = false, only?: ReadonlySet<string> | null): SceneDom {
  const root = parseSvg(markup, prefix, !ghost || !!only?.size);
  const board = viewBoxOf(root);
  if (ghost) dropBackground(root, board);
  if (ghost && only?.size) keepOnly(root, only);
  root.removeAttribute("width");
  root.removeAttribute("height");
  root.setAttribute("preserveAspectRatio", "none");
  root.classList.add("st-svg");
  host.replaceChildren(root);
  const nodes = new Map<string, SVGGElement>();
  if (!ghost) {
    for (const el of Array.from(root.querySelectorAll("[data-node]"))) {
      const id = el.getAttribute("data-node");
      if (id && !nodes.has(id)) nodes.set(id, el as SVGGElement);
    }
  }
  return { svg: markup, root, nodes, board, bbox: new Map(), saved: new Map(), hidden: new Set(), crop: null };
}

/**
 * Hide every node group except those in `only`, what is inside them and the
 * groups holding them (their transforms place them); then drop the node marks.
 */
function keepOnly(root: SVGSVGElement, only: ReadonlySet<string>): void {
  const marked = Array.from(root.querySelectorAll("[data-node]"));
  const kept = marked.filter((el) => only.has(el.getAttribute("data-node") ?? ""));
  if (kept.length > 0) {
    const holders = new Set<Element>();
    for (const el of kept) for (let p: Element | null = el.parentElement; p && p !== root; p = p.parentElement) holders.add(p);
    for (const el of marked) {
      if (holders.has(el) || kept.some((k) => k === el || k.contains(el))) continue;
      el.setAttribute("display", "none");
    }
    // Drawing outside any node (rare) is not one of the chosen layers either.
    for (const el of Array.from(root.children)) if (el.localName !== "defs" && !el.hasAttribute("data-node") && !holders.has(el)) el.setAttribute("display", "none");
  }
  for (const el of marked) el.removeAttribute("data-node");
}

/** The engine draws the background as the first element after `<defs>`: a rect covering the whole viewBox. */
function dropBackground(root: SVGSVGElement, board: Box): void {
  const first = Array.from(root.children).find((el) => el.localName !== "defs");
  if (!first || first.localName !== "rect") return;
  const n = (a: string) => Number(first.getAttribute(a) ?? 0);
  const near = (a: number, b: number) => Math.abs(a - b) < 1e-6;
  if (near(n("x"), board.x) && near(n("y"), board.y) && near(n("width"), board.w) && near(n("height"), board.h)) first.remove();
}

/**
 * Tint a mounted ghost: dark pixels (line art) take `rgb` (0–1 channels) and
 * light ones fade towards white, keeping the drawing's shading and alpha.
 * Plain CSS hue filters cannot colour black ink, so prev and next looked alike.
 */
export function tintScene(d: SceneDom, rgb: readonly [number, number, number], id: string): void {
  const ns = "http://www.w3.org/2000/svg";
  const root = d.root;
  let defs = Array.from(root.children).find((el) => el.localName === "defs");
  if (!defs) {
    defs = document.createElementNS(ns, "defs");
    root.prepend(defs);
  }
  const filter = document.createElementNS(ns, "filter");
  filter.setAttribute("id", id);
  filter.setAttribute("color-interpolation-filters", "sRGB");
  filter.setAttribute("filterUnits", "userSpaceOnUse");
  filter.setAttribute("x", String(d.board.x));
  filter.setAttribute("y", String(d.board.y));
  filter.setAttribute("width", String(d.board.w));
  filter.setAttribute("height", String(d.board.h));
  const m = document.createElementNS(ns, "feColorMatrix");
  m.setAttribute("type", "matrix");
  // out = tint + (1 - tint) · luminance, per channel; alpha unchanged.
  const row = (t: number) => `${(1 - t) * 0.2126} ${(1 - t) * 0.7152} ${(1 - t) * 0.0722} 0 ${t}`;
  m.setAttribute("values", `${row(rgb[0])} ${row(rgb[1])} ${row(rgb[2])} 0 0 0 1 0`);
  filter.append(m);
  defs.append(filter);
  const g = document.createElementNS(ns, "g");
  g.setAttribute("filter", `url(#${id})`);
  for (const child of Array.from(root.childNodes)) if (child !== defs) g.append(child);
  root.append(g);
}

/** Largest side (CSS px) the root is sized to before switching to a cropped viewBox. */
const MAX_SIDE = 8192;

/**
 * Size and place the root for a viewport: the SVG is laid out at the zoomed
 * size (re-rasterised as vectors), translated on pan. Very deep zooms crop the
 * viewBox to the visible region (with margin) instead.
 */
export function layoutScene(d: SceneDom, v: { zoom: number; x: number; y: number }, stageSize: { w: number; h: number }): void {
  const { board } = d;
  const fullW = board.w * v.zoom;
  const fullH = board.h * v.zoom;
  const root = d.root;
  if (fullW <= MAX_SIDE && fullH <= MAX_SIDE) {
    if (d.crop) {
      d.crop = null;
      root.setAttribute("viewBox", `${board.x} ${board.y} ${board.w} ${board.h}`);
    }
    setSize(root, fullW, fullH);
    root.style.transform = `translate3d(${v.x + board.x * v.zoom}px, ${v.y + board.y * v.zoom}px, 0)`;
    return;
  }
  // Visible frame region.
  const vis: Box = { x: -v.x / v.zoom, y: -v.y / v.zoom, w: stageSize.w / v.zoom, h: stageSize.h / v.zoom };
  const c = d.crop;
  const inside = c && vis.x >= c.x && vis.y >= c.y && vis.x + vis.w <= c.x + c.w && vis.y + vis.h <= c.y + c.h && Math.abs(c.w * v.zoom - Number(root.dataset.cw)) < 0.5;
  if (!inside) {
    const mx = vis.w * 0.5;
    const my = vis.h * 0.5;
    const crop: Box = { x: vis.x - mx, y: vis.y - my, w: vis.w + mx * 2, h: vis.h + my * 2 };
    d.crop = crop;
    root.setAttribute("viewBox", `${crop.x} ${crop.y} ${crop.w} ${crop.h}`);
    root.dataset.cw = String(crop.w * v.zoom);
    setSize(root, crop.w * v.zoom, crop.h * v.zoom);
  }
  const cr = d.crop!;
  root.style.transform = `translate3d(${v.x + cr.x * v.zoom}px, ${v.y + cr.y * v.zoom}px, 0)`;
}

function setSize(root: SVGSVGElement, w: number, h: number): void {
  const ws = `${Math.max(1, w)}px`;
  const hs = `${Math.max(1, h)}px`;
  if (root.style.width !== ws) root.style.width = ws;
  if (root.style.height !== hs) root.style.height = hs;
}

/** The node's geometry box in its own local space (stroke and effects excluded). */
export function localBox(d: SceneDom, id: string): Box | null {
  if (d.bbox.has(id)) return d.bbox.get(id) ?? null;
  const el = d.nodes.get(id);
  let out: Box | null = null;
  if (el && el.isConnected) {
    try {
      const b = el.getBBox();
      if (Number.isFinite(b.width) && Number.isFinite(b.height) && (b.width > 0 || b.height > 0)) out = { x: b.x, y: b.y, w: b.width, h: b.height };
    } catch {
      out = null;
    }
  }
  d.bbox.set(id, out);
  return out;
}

/** Preview a node's local → parent matrix (null restores the original). */
export function previewTransform(d: SceneDom, id: string, local: Mat | null): void {
  const el = d.nodes.get(id);
  if (!el) return;
  if (!d.saved.has(id)) d.saved.set(id, el.getAttribute("transform"));
  if (local) el.setAttribute("transform", toSvg(local));
  else restoreOne(d, id);
}

function restoreOne(d: SceneDom, id: string): void {
  const el = d.nodes.get(id);
  if (!el || !d.saved.has(id)) return;
  const orig = d.saved.get(id) ?? null;
  if (orig === null) el.removeAttribute("transform");
  else el.setAttribute("transform", orig);
  d.saved.delete(id);
}

/** Undo every preview transform. */
export function restoreAll(d: SceneDom): void {
  for (const id of [...d.saved.keys()]) restoreOne(d, id);
}

/** Hide / show a node while it is edited inline. */
export function setHidden(d: SceneDom, id: string, hidden: boolean): void {
  const el = d.nodes.get(id);
  if (!el) return;
  el.style.visibility = hidden ? "hidden" : "";
  if (hidden) d.hidden.add(id);
  else d.hidden.delete(id);
}

/** The mounted scene of the stage (null while nothing is shown). */
export const live: { scene: SceneDom | null } = { scene: null };
