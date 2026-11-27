/**
 * Area registry: one entry per hash route. Each area is a lazy, self-contained
 * component in src/areas/<Name>/index.tsx (default export).
 */
import { lazy, type ComponentType, type LazyExoticComponent } from "react";
import type { IconName } from "../icons";
import type { Area } from "../lib/store";
import { loadFresh } from "../lib/staleBuild";

/** One area of the app. */
export interface AreaDef {
  id: Area;
  title: string;
  icon: IconName;
  /** Global shortcut (mod+1..7, mod+,). */
  shortcut?: string;
  /** Where it appears in the rail. */
  rail: "top" | "bottom" | null;
  /** Shows the onboarding state instead when there are no projects. */
  needsProject: boolean;
  /** Shows the scene crumb in the top bar. */
  usesScene: boolean;
  component: LazyExoticComponent<ComponentType>;
}

/** All areas, rail order. */
export const AREA_DEFS: readonly AreaDef[] = [
  { id: "studio", title: "Studio", icon: "studio", shortcut: "mod+1", rail: "top", needsProject: true, usesScene: true, component: lazy(loadFresh(() => import("../areas/Studio"))) },
  { id: "board", title: "Board", icon: "board", shortcut: "mod+2", rail: "top", needsProject: true, usesScene: false, component: lazy(loadFresh(() => import("../areas/Board"))) },
  { id: "library", title: "Library", icon: "library", shortcut: "mod+3", rail: "top", needsProject: true, usesScene: false, component: lazy(loadFresh(() => import("../areas/Library"))) },
  { id: "agents", title: "Agents", icon: "agents", shortcut: "mod+4", rail: "top", needsProject: false, usesScene: false, component: lazy(loadFresh(() => import("../areas/Agents"))) },
  { id: "skills", title: "Skills", icon: "skills", shortcut: "mod+5", rail: "top", needsProject: false, usesScene: false, component: lazy(loadFresh(() => import("../areas/Skills"))) },
  { id: "connections", title: "Connections", icon: "connections", shortcut: "mod+6", rail: "top", needsProject: false, usesScene: false, component: lazy(loadFresh(() => import("../areas/Connections"))) },
  { id: "renders", title: "Renders", icon: "renders", shortcut: "mod+7", rail: "top", needsProject: true, usesScene: false, component: lazy(loadFresh(() => import("../areas/Renders"))) },
  { id: "settings", title: "Settings", icon: "settings", shortcut: "mod+,", rail: "bottom", needsProject: false, usesScene: false, component: lazy(loadFresh(() => import("../areas/Settings"))) },
  { id: "kitchen", title: "Kitchen", icon: "grid", rail: null, needsProject: false, usesScene: false, component: lazy(loadFresh(() => import("../areas/Kitchen"))) },
];

/** Look up an area. */
export function areaDef(id: Area): AreaDef {
  return AREA_DEFS.find((a) => a.id === id) ?? AREA_DEFS[0];
}
