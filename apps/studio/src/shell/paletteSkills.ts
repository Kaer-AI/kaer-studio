/**
 * Skills listed in the ⌘K palette: `skills list` (the Skills area's
 * `listSkills`) fetched once when the palette first opens, refreshed on
 * `skills.changed` and reconnects. One entry per name: the active copy.
 */
import { useEffect } from "react";
import { listSkills, type SkillSource } from "../areas/Skills/model";
import { events } from "../lib/events";
import { createStore, useStore } from "../lib/store";

/** A skill as the palette shows it. */
export interface PaletteSkill {
  name: string;
  description: string;
  source: SkillSource;
}

const store = createStore<readonly PaletteSkill[]>([]);
let loaded = false;
let inflight: Promise<void> | null = null;
let subscribed = false;

async function load(): Promise<void> {
  if (inflight) return inflight;
  inflight = (async () => {
    try {
      const seen = new Set<string>();
      const list: PaletteSkill[] = [];
      for (const s of (await listSkills()).skills) {
        if (s.shadowed || seen.has(s.name)) continue;
        seen.add(s.name);
        list.push({ name: s.name, description: s.description, source: s.source });
      }
      store.update(() => list);
      loaded = true;
    } catch {
      /* offline: the palette simply shows no skills */
    } finally {
      inflight = null;
    }
  })();
  return inflight;
}

/** React: skills for the palette (loads on first use). */
export function usePaletteSkills(): readonly PaletteSkill[] {
  useEffect(() => {
    if (!subscribed) {
      subscribed = true;
      events.subscribe("skills.changed", () => void load());
      events.onState(() => {
        if (events.state === "open" && loaded) void load();
      });
    }
    if (!loaded) void load();
  }, []);
  return useStore(store, (s) => s);
}
