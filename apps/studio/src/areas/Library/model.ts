/**
 * Library data: `library {action:"list", kind}` for pieces (items), assets and
 * palettes, cached per project and refetched on `project.changed`, plus the
 * place / import / palette actions the Library area and drops on the stage use.
 *
 * Drag payloads (read by the Studio stage):
 * - `application/x-kaer-piece` = JSON `{item: "<item id>", width?, height?}` (the saved size, so a drop centres it)
 * - `application/x-kaer-asset` = JSON `{hash: "<asset hash>", kind?, width?, height?}`
 * - `text/plain` = `kaer:piece:<id>` / `kaer:asset:<hash>` fallback
 */
import { useEffect } from "react";
import { call, upload, ToolError, type AssetMeta } from "../../lib/api";
import { events } from "../../lib/events";
import { app, createStore, toast, useStore } from "../../lib/store";

/* ------------------------------------------------------------ types */

/** A saved piece (character, prop) as listed. */
export interface Piece {
  id: string;
  name: string;
  tags: string[];
  notes: string;
  /** [x, y, w, h] at save time. */
  bounds: [number, number, number, number] | null;
  /** Thumbnail asset hash. */
  thumb: string | null;
  nodes: number | null;
  created?: number;
}

/** Asset kinds shown in the library (tiles are internal). */
export type AssetKind = "image" | "audio" | "video" | "file";

/** An imported asset. */
export interface Asset {
  hash: string;
  kind: AssetKind;
  mime: string;
  name: string;
  size: number;
  width?: number;
  height?: number;
  durationMs?: number;
  source?: string;
  created?: number;
}

/** One palette colour. */
export interface Swatch {
  name?: string;
  color: string;
}

/** A project palette. */
export interface Palette {
  id: string;
  name: string;
  colors: Swatch[];
}

export type LibraryKind = "items" | "assets" | "palettes";

/* ------------------------------------------------------------ parsing */

function rec(v: unknown): Record<string, unknown> | null {
  return typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}
function str(v: unknown): string | undefined {
  return typeof v === "string" && v ? v : undefined;
}
function num(v: unknown): number | undefined {
  return typeof v === "number" && Number.isFinite(v) ? v : undefined;
}

/** Pull the list out of `data` (an array, or `{items|assets|palettes|<kind>}`). */
export function listOf(data: unknown, kind: LibraryKind): unknown[] {
  if (Array.isArray(data)) return data;
  const r = rec(data);
  if (!r) return [];
  for (const k of [kind, "items", "list", "results"]) if (Array.isArray(r[k])) return r[k] as unknown[];
  return [];
}

export function toPiece(raw: unknown): Piece | null {
  const r = rec(raw);
  const id = r && (str(r.id) ?? str(r.item));
  if (!r || !id) return null;
  const b = Array.isArray(r.bounds) && r.bounds.length === 4 && r.bounds.every((x) => typeof x === "number") ? (r.bounds as [number, number, number, number]) : null;
  const nodes = num(r.nodes) ?? num(r.node_count) ?? (rec(r.nodes) ? Object.keys(rec(r.nodes)!).length : Array.isArray(r.nodes) ? r.nodes.length : undefined);
  return {
    id,
    name: str(r.name) ?? id,
    tags: Array.isArray(r.tags) ? r.tags.filter((t): t is string => typeof t === "string") : [],
    notes: str(r.notes) ?? "",
    bounds: b,
    thumb: str(r.thumb) ?? null,
    nodes: nodes ?? null,
    created: num(r.created),
  };
}

export function toAsset(raw: unknown): Asset | null {
  const r = rec(raw);
  const hash = r && str(r.hash);
  if (!r || !hash) return null;
  const mime = str(r.mime) ?? "application/octet-stream";
  const k = str(r.kind);
  if (k === "tile") return null;
  const kind: AssetKind =
    k === "image" || k === "audio" || k === "video" || k === "file"
      ? k
      : mime.startsWith("image/")
        ? "image"
        : mime.startsWith("audio/")
          ? "audio"
          : mime.startsWith("video/")
            ? "video"
            : "file";
  return {
    hash,
    kind,
    mime,
    name: str(r.name) ?? hash.slice(0, 8),
    size: num(r.size) ?? 0,
    width: num(r.width),
    height: num(r.height),
    durationMs: num(r.duration_ms),
    source: str(r.source),
    created: num(r.created),
  };
}

export function toSwatch(raw: unknown): Swatch | null {
  if (typeof raw === "string" && raw) return { color: raw };
  const r = rec(raw);
  const color = r && str(r.color);
  return color ? { color, name: str(r.name) } : null;
}

export function toPalette(raw: unknown): Palette | null {
  const r = rec(raw);
  const name = r && str(r.name);
  if (!r || !name) return null;
  const colors = Array.isArray(r.colors) ? r.colors.map(toSwatch).filter((s): s is Swatch => s !== null) : [];
  return { id: str(r.id) ?? name, name, colors };
}

/* ------------------------------------------------------------ cache */

interface Slot<T> {
  rows: T[];
  loading: boolean;
  loaded: boolean;
  error: string | null;
}

type Cache = Record<string, Slot<unknown>>;
const cache = createStore<Cache>({});
const inflight = new Map<string, Promise<void>>();
const PARSE: Record<LibraryKind, (raw: unknown) => unknown> = { items: toPiece, assets: toAsset, palettes: toPalette };

const key = (project: string, kind: LibraryKind) => `${project}\u0000${kind}`;

function patchSlot(k: string, patch: Partial<Slot<unknown>>): void {
  cache.update((c) => {
    const prev: Slot<unknown> = c[k] ?? { rows: [], loading: false, loaded: false, error: null };
    return { ...c, [k]: { ...prev, ...patch } };
  });
}

/** Fetch (or refetch) one list into the cache. Concurrent calls share one request. */
export function loadLibrary(project: string, kind: LibraryKind): Promise<void> {
  const k = key(project, kind);
  const running = inflight.get(k);
  if (running) return running;
  patchSlot(k, { loading: true });
  const p = (async () => {
    try {
      const r = await call<unknown>("library", { action: "list", project, kind });
      const rows = listOf(r.data, kind).map(PARSE[kind]).filter((x) => x !== null);
      patchSlot(k, { rows, loading: false, loaded: true, error: null });
    } catch (err) {
      patchSlot(k, { loading: false, loaded: true, error: err instanceof ToolError ? err.message : "Could not load the library" });
    } finally {
      inflight.delete(k);
    }
  })();
  inflight.set(k, p);
  return p;
}

/** Refetch every cached list of a project. */
export function reloadProject(project: string): void {
  for (const kind of ["items", "assets", "palettes"] as const) {
    if (cache.get()[key(project, kind)]) void loadLibrary(project, kind);
  }
}

let wired = false;
function wire(): void {
  if (wired) return;
  wired = true;
  events.subscribe("project.changed", (e) => reloadProject(e.project));
  events.subscribe("resync", () => {
    const p = app.get().server.focus.project;
    if (p) reloadProject(p);
  });
}

const EMPTY: Slot<never> = { rows: [], loading: false, loaded: false, error: null };

/** React: one library list of a project (fetched on first use, live after). */
export function useLibrary<T extends Piece | Asset | Palette>(project: string | null, kind: LibraryKind): Slot<T> {
  wire();
  const slot = useStore(cache, (c) => (project ? (c[key(project, kind)] as Slot<T> | undefined) : undefined));
  useEffect(() => {
    if (project && !cache.get()[key(project, kind)]) void loadLibrary(project, kind);
  }, [project, kind]);
  return slot ?? (EMPTY as Slot<T>);
}

/** Replace a palette locally until the refetch lands (instant inline edits). */
export function setPaletteLocal(project: string, next: Palette[]): void {
  patchSlot(key(project, "palettes"), { rows: next, loaded: true });
}

/* ------------------------------------------------------------ actions */

function fail(err: unknown, fallback: string): void {
  const msg = err instanceof ToolError ? (err.hint ? `${err.message} — ${err.hint}` : err.message) : fallback;
  toast(msg, { tone: "danger" });
}

/** Size of the open scene (falls back to the project's, then 1920×1080). */
export function sceneSize(): { w: number; h: number } {
  const s = app.get().server;
  const scene = s.scenes.find((x) => x.id === s.focus.scene);
  const proj = s.projects.find((p) => p.id === s.focus.project);
  return { w: scene?.width ?? proj?.width ?? 1920, h: scene?.height ?? proj?.height ?? 1080 };
}

/** Top-left that centres a box of `w×h` in the open scene. */
export function centreFor(w: number, h: number): { x: number; y: number } {
  const { w: W, h: H } = sceneSize();
  return { x: Math.round((W - w) / 2), y: Math.round((H - h) / 2) };
}

/** `library place` a piece into the open scene, its bounds centred on `at` (default: the scene's centre). Returns the placed root ids. */
export async function placePiece(piece: Piece, at?: { x: number; y: number }): Promise<string[] | null> {
  const { project, scene } = app.get().server.focus;
  if (!project || !scene) {
    toast("Open a scene first", { tone: "warn" });
    return null;
  }
  const { w: W, h: H } = sceneSize();
  const pos = at ?? { x: Math.round(W / 2), y: Math.round(H / 2) };
  try {
    const r = await call<unknown>("library", { action: "place", project, scene, item: piece.id, x: pos.x, y: pos.y, anchor: "center" });
    const d = rec(r.data) ?? {};
    const strings = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string" && x !== "") : []);
    const roots = strings(d.roots);
    const ids = roots.length ? roots : typeof d.root === "string" && d.root ? [d.root] : strings(d.created).slice(0, 1);
    toast(`Placed ${piece.name}`, { tone: "ok", duration: 1800 });
    return ids;
  } catch (err) {
    fail(err, "Could not place the piece");
    return null;
  }
}

/**
 * `library place_asset` an image into the open scene, centred, at most the
 * scene width. Accepts a full {@link Asset} or a drop payload
 * ({@link AssetDrop}); a missing kind is treated as an image.
 */
export async function placeAsset(asset: Asset | AssetDrop, at?: { x: number; y: number }): Promise<boolean> {
  const { project, scene } = app.get().server.focus;
  if (!project || !scene) {
    toast("Open a scene first", { tone: "warn" });
    return false;
  }
  if ((asset.kind ?? "image") !== "image") {
    toast("Only images can be placed on the stage; add audio from the Board's film strip.", { tone: "warn" });
    return false;
  }
  const { w: W } = sceneSize();
  const w = Math.round(Math.min(asset.width ?? W / 2, W));
  const h = asset.width && asset.height ? Math.round((w * asset.height) / asset.width) : w;
  const pos = at ?? centreFor(w, h);
  try {
    await call("library", { action: "place_asset", project, scene, asset: asset.hash, x: pos.x, y: pos.y, w });
    toast(`Placed ${("name" in asset && asset.name) || "image"}`, { tone: "ok", duration: 1800 });
    return true;
  } catch (err) {
    fail(err, "Could not place the image");
    return false;
  }
}

/** Upload files as assets (POST /api/upload). Returns the assets that made it. */
export async function importFiles(project: string, files: File[]): Promise<AssetMeta[]> {
  const out: AssetMeta[] = [];
  for (const f of files) {
    try {
      out.push(await upload(f, project));
    } catch (err) {
      fail(err, `${f.name}: upload failed`);
    }
  }
  if (out.length) {
    toast(`Imported ${out.length} file${out.length === 1 ? "" : "s"}`, { tone: "ok" });
    void loadLibrary(project, "assets");
  }
  return out;
}

/** `library import {url}`. */
export async function importUrl(project: string, url: string): Promise<boolean> {
  try {
    await call("library", { action: "import", project, url });
    toast("Imported from URL", { tone: "ok" });
    void loadLibrary(project, "assets");
    return true;
  } catch (err) {
    fail(err, "Import failed");
    return false;
  }
}

/** Lower-case ASCII letters only, as the engine compares palette names. */
function asciiLower(s: string): string {
  return s.replace(/[A-Z]/g, (c) => c.toLowerCase());
}

/**
 * True when saving under `name` would land on a palette other than `selfId`:
 * the engine matches a palette by its exact id or by its name ignoring case.
 */
export function paletteTaken(all: readonly Palette[], name: string, selfId?: string): boolean {
  const lower = asciiLower(name);
  return all.some((p) => p.id !== selfId && (p.id === name || asciiLower(p.name) === lower));
}

/**
 * `library palette {name, colors}`: create, or replace the palette the engine
 * matches by id or by name ignoring case. Returns the id it was saved under
 * ("" when the reply names none), or null after a toast.
 */
export async function savePalette(project: string, name: string, colors: Swatch[]): Promise<string | null> {
  try {
    const r = await call<unknown>("library", { action: "palette", project, name, colors: colors.map((c) => (c.name ? { name: c.name, color: c.color } : c.color)) });
    return toPalette(rec(r.data)?.palette)?.id ?? "";
  } catch (err) {
    fail(err, "Could not save the palette");
    void loadLibrary(project, "palettes");
    return null;
  }
}

/** `library palette_delete {name}`. */
export async function deletePalette(project: string, name: string): Promise<boolean> {
  try {
    await call("library", { action: "palette_delete", project, name });
    return true;
  } catch (err) {
    fail(err, "Could not delete the palette");
    void loadLibrary(project, "palettes");
    return false;
  }
}

/**
 * Rename = save under the new name, then delete the old palette by id. The
 * engine saves its name in another case ("Warm" → "warm") in place, so
 * nothing is deleted then. A name equal to the palette's own id would match
 * it by id and keep the old name, so that rename deletes and recreates it.
 * A name another palette of `all` answers to is refused instead of
 * overwriting it.
 */
export async function renamePalette(project: string, from: Palette, to: string, all: readonly Palette[]): Promise<boolean> {
  if (from.name === to) return true;
  if (paletteTaken(all, to, from.id)) {
    toast(`Another palette is already called “${to}”`, { tone: "warn" });
    void loadLibrary(project, "palettes");
    return false;
  }
  if (to === from.id) {
    if (!(await deletePalette(project, from.id))) return false;
    if ((await savePalette(project, to, from.colors)) !== null) return true;
    await savePalette(project, from.name, from.colors);
    return false;
  }
  const id = await savePalette(project, to, from.colors);
  if (id === null) return false;
  const inPlace = id === from.id || asciiLower(to) === asciiLower(from.name);
  return inPlace || deletePalette(project, from.id);
}

/* ------------------------------------------------------------ drag */

/** MIME types of the drag payloads. */
export const PIECE_MIME = "application/x-kaer-piece";
export const ASSET_MIME = "application/x-kaer-asset";

/** Fill a dataTransfer for dragging a piece onto the stage. */
export function dragPiece(dt: DataTransfer, piece: Piece): void {
  dt.effectAllowed = "copy";
  const size = piece.bounds ? { width: piece.bounds[2], height: piece.bounds[3] } : {};
  dt.setData(PIECE_MIME, JSON.stringify({ item: piece.id, ...size }));
  dt.setData("text/plain", `kaer:piece:${piece.id}`);
}

/** Fill a dataTransfer for dragging an asset onto the stage. */
export function dragAsset(dt: DataTransfer, asset: Asset): void {
  dt.effectAllowed = "copy";
  dt.setData(ASSET_MIME, JSON.stringify({ hash: asset.hash, kind: asset.kind, width: asset.width, height: asset.height }));
  dt.setData("text/plain", `kaer:asset:${asset.hash}`);
}

/** Asset drag payload as read back by {@link readDrop}. */
export interface AssetDrop {
  hash: string;
  /** Defaults to "image" when the payload has no kind (text/plain fallback). */
  kind: AssetKind;
  width?: number;
  height?: number;
}

const ASSET_KINDS: readonly AssetKind[] = ["image", "audio", "video", "file"];

function posNum(v: unknown): number | undefined {
  return typeof v === "number" && Number.isFinite(v) && v > 0 ? v : undefined;
}

/** Parse the `application/x-kaer-asset` JSON payload. */
function assetDrop(v: Record<string, unknown>): AssetDrop | null {
  const hash = str(v.hash);
  if (!hash) return null;
  const k = str(v.kind);
  const kind = k && (ASSET_KINDS as readonly string[]).includes(k) ? (k as AssetKind) : "image";
  return { hash, kind, width: posNum(v.width), height: posNum(v.height) };
}

/**
 * Read a library drag payload (for drop targets). Pass the asset result
 * straight to {@link placeAsset}.
 */
export function readDrop(dt: DataTransfer): { piece: string } | { asset: AssetDrop } | null {
  try {
    const p = dt.getData(PIECE_MIME);
    if (p) {
      const v = rec(JSON.parse(p));
      if (v && str(v.item)) return { piece: str(v.item)! };
    }
    const a = dt.getData(ASSET_MIME);
    if (a) {
      const v = rec(JSON.parse(a));
      const d = v ? assetDrop(v) : null;
      if (d) return { asset: d };
    }
  } catch {
    /* fall through to text */
  }
  const t = dt.getData("text/plain");
  const m = /^kaer:(piece|asset):(.+)$/.exec(t);
  if (!m) return null;
  return m[1] === "piece" ? { piece: m[2] } : { asset: { hash: m[2], kind: "image" } };
}
