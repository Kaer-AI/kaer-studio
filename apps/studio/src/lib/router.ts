/**
 * Hash routing: `#/<area>/<rest…>?query`. Areas are listed in shell/areas.tsx.
 *
 * ```ts
 * navigate("board");                       // #/board
 * navigate("studio", ["shot-02"]);         // #/studio/shot-02
 * const { area, path } = useRoute();
 * ```
 */
import { useSyncExternalStore } from "react";
import type { Area } from "./store";

/** All routable areas (including the dev-only kitchen). */
export const AREAS: readonly Area[] = ["studio", "board", "library", "agents", "skills", "connections", "renders", "settings", "kitchen"];

/** A parsed hash route. */
export interface Route {
  area: Area;
  /** Segments after the area. */
  path: string[];
  query: URLSearchParams;
}

const DEFAULT_AREA: Area = "studio";

/** Parse a location hash. Unknown areas fall back to Studio. */
export function parseHash(hash: string): Route {
  const raw = hash.replace(/^#\/?/, "");
  const [pathPart, queryPart = ""] = raw.split("?");
  const segs = pathPart.split("/").filter(Boolean).map((s) => {
    try {
      return decodeURIComponent(s);
    } catch {
      return s;
    }
  });
  const first = segs[0] as Area | undefined;
  const area = first && AREAS.includes(first) ? first : DEFAULT_AREA;
  return { area, path: first && AREAS.includes(first) ? segs.slice(1) : [], query: new URLSearchParams(queryPart) };
}

/** Build a hash for an area + path + query. */
export function hrefFor(area: Area, path: string[] = [], query?: Record<string, string>): string {
  const p = [area, ...path].map(encodeURIComponent).join("/");
  const q = query ? new URLSearchParams(query).toString() : "";
  return `#/${p}${q ? `?${q}` : ""}`;
}

/** Go to an area (pushes history). */
export function navigate(area: Area, path: string[] = [], query?: Record<string, string>): void {
  const next = hrefFor(area, path, query);
  if (location.hash !== next) location.hash = next;
}

let cachedHash = "";
let cachedRoute: Route = parseHash("");

function snapshot(): Route {
  const h = typeof location === "undefined" ? "" : location.hash;
  if (h !== cachedHash || !cachedRoute) {
    cachedHash = h;
    cachedRoute = parseHash(h);
  }
  return cachedRoute;
}

function subscribe(fn: () => void): () => void {
  window.addEventListener("hashchange", fn);
  return () => window.removeEventListener("hashchange", fn);
}

/** Current route (re-renders on hash change). */
export function useRoute(): Route {
  return useSyncExternalStore(subscribe, snapshot, snapshot);
}

/** Current route without subscribing. */
export function currentRoute(): Route {
  return snapshot();
}
