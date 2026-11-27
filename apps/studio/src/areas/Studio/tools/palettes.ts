/**
 * Project palette swatches for the colour pickers: `library {action:"list",
 * kind:"palettes"}`, cached per project and refreshed on `project.changed`.
 */
import { useEffect, useState } from "react";
import { call } from "../../../lib/api";
import { events } from "../../../lib/events";
import { useServer } from "../../../lib/store";
import { DEFAULT_SWATCHES } from "../../../ui";

const cache = new Map<string, string[]>();
const inflight = new Map<string, Promise<string[]>>();

function colorOf(v: unknown): string | null {
  if (typeof v === "string") return v;
  if (v && typeof v === "object") {
    const c = (v as { color?: unknown; hex?: unknown }).color ?? (v as { hex?: unknown }).hex;
    return typeof c === "string" ? c : null;
  }
  return null;
}

/** Colours of every palette in a `library list palettes` result (tolerant). */
export function paletteColors(data: unknown): string[] {
  const d = data as Record<string, unknown> | unknown[] | null;
  const list = Array.isArray(d) ? d : Array.isArray(d?.palettes) ? d.palettes : Array.isArray(d?.items) ? d.items : [];
  const out: string[] = [];
  for (const p of list as unknown[]) {
    const colors = p && typeof p === "object" ? (p as { colors?: unknown }).colors : null;
    if (!Array.isArray(colors)) continue;
    for (const c of colors) {
      const hex = colorOf(c);
      if (hex && /^#[0-9a-f]{3,8}$/i.test(hex) && !out.includes(hex.toLowerCase())) out.push(hex.toLowerCase());
    }
  }
  return out;
}

async function load(project: string): Promise<string[]> {
  const hit = inflight.get(project);
  if (hit) return hit;
  const p = call("library", { action: "list", kind: "palettes", project })
    .then((r) => paletteColors(r.data))
    .catch(() => [] as string[])
    .then((colors) => {
      cache.set(project, colors);
      inflight.delete(project);
      return colors;
    });
  inflight.set(project, p);
  return p;
}

let listening = false;
const listeners = new Set<() => void>();

function listen(): void {
  if (listening) return;
  listening = true;
  events.subscribe("project.changed", (e) => {
    const id = (e as { project?: string }).project;
    if (id) cache.delete(id);
    else cache.clear();
    listeners.forEach((fn) => fn());
  });
}

/** Swatches for pickers: project palette colours first, then the defaults. */
export function useSwatches(): readonly string[] {
  const project = useServer((s) => s.focus.project);
  const [colors, setColors] = useState<string[]>(() => (project ? cache.get(project) ?? [] : []));
  useEffect(() => {
    listen();
    if (!project) {
      setColors([]);
      return undefined;
    }
    let alive = true;
    const refresh = () => {
      void load(project).then((c) => {
        if (alive) setColors(c);
      });
    };
    const cached = cache.get(project);
    if (cached) setColors(cached);
    else refresh();
    const fn = () => {
      if (!cache.has(project)) refresh();
    };
    listeners.add(fn);
    return () => {
      alive = false;
      listeners.delete(fn);
    };
  }, [project]);
  if (colors.length === 0) return DEFAULT_SWATCHES;
  const rest = DEFAULT_SWATCHES.filter((c) => !colors.includes(c.toLowerCase()));
  return [...colors.slice(0, 24), ...rest].slice(0, 32);
}
