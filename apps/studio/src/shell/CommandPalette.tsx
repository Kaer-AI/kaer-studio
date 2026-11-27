import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { Icon, type IconName } from "../icons";
import { useCommands, type Command } from "../lib/commands";
import { fuzzyFilter, type FuzzyMatch } from "../lib/fuzzy";
import { useHotkeyScope } from "../lib/hotkeys";
import { navigate } from "../lib/router";
import { closePalette, patchUi, useServer, useUi } from "../lib/store";
import { openProject, openScene } from "../lib/sync";
import { Kbd, Portal, useDismiss } from "../ui";
import { usePaletteSkills } from "./paletteSkills";
import { sharedNames } from "./ProjectMenu";

/** A palette row (commands, projects, scenes share this shape). */
interface Entry {
  id: string;
  title: string;
  group: string;
  icon?: IconName;
  shortcut?: string;
  hint?: string;
  keywords: string[];
  run: () => void | Promise<void>;
}

const GROUP_ORDER = ["Go to", "Scenes", "Projects", "Skills"];
const PER_GROUP = 6;

function highlight(text: string, m: FuzzyMatch | null): ReactNode {
  if (!m || m.indexes.length === 0) return text;
  const set = new Set(m.indexes);
  const out: ReactNode[] = [];
  let run = "";
  let marked = false;
  for (let i = 0; i < text.length; i += 1) {
    const on = set.has(i);
    if (on !== marked && run) {
      out.push(marked ? <mark key={i}>{run}</mark> : run);
      run = "";
    }
    marked = on;
    run += text[i];
  }
  if (run) out.push(marked ? <mark key="end">{run}</mark> : run);
  return out;
}

function useEntries(commands: readonly Command[]): Entry[] {
  const projects = useServer((s) => s.projects);
  const scenes = useServer((s) => s.scenes);
  const current = useServer((s) => s.focus);
  const skills = usePaletteSkills();
  return useMemo(() => {
    const list: Entry[] = [];
    for (const c of commands) {
      if (c.when && !c.when()) continue;
      list.push({ id: `cmd:${c.id}`, title: c.title, group: c.group ?? "Commands", icon: c.icon, shortcut: c.shortcut, hint: c.hint, keywords: c.keywords ?? [], run: c.run });
    }
    for (const s of scenes) {
      list.push({
        id: `scene:${s.id}`,
        title: s.name,
        group: "Scenes",
        icon: s.kind === "shot" ? "film" : "image",
        hint: s.id === current.scene ? "current" : s.kind,
        keywords: [s.id, s.kind],
        run: () => openScene(s.id),
      });
    }
    const shared = sharedNames(projects);
    for (const p of projects) {
      list.push({
        id: `project:${p.id}`,
        title: p.name,
        group: "Projects",
        icon: "folder",
        hint: [p.id === current.project ? "current" : null, shared.has(p.name) ? p.id : null].filter(Boolean).join(" · ") || undefined,
        keywords: [p.id, "project", "open"],
        run: () => openProject(p.id),
      });
    }
    for (const k of skills) {
      list.push({
        id: `skill:${k.name}`,
        title: k.name,
        group: "Skills",
        icon: "skills",
        hint: k.source === "builtin" ? "built-in" : k.source,
        keywords: ["skill", ...k.description.split(/\s+/).slice(0, 12)],
        run: () => navigate("skills", [], { skill: k.name }),
      });
    }
    return list;
  }, [commands, projects, scenes, skills, current.scene, current.project]);
}

function groupRank(g: string): number {
  const i = GROUP_ORDER.indexOf(g);
  return i < 0 ? GROUP_ORDER.length : i;
}

/** ⌘K: fuzzy search over areas, registered commands, scenes and projects. */
export function CommandPalette() {
  const open = useUi((u) => u.palette.open);
  if (!open) return null;
  return <PaletteDialog />;
}

function PaletteDialog() {
  const initial = useUi((u) => u.palette.query);
  const [query, setQuery] = useState(initial);
  const [active, setActive] = useState(0);
  const panel = useRef<HTMLDivElement | null>(null);
  const input = useRef<HTMLInputElement | null>(null);
  const list = useRef<HTMLDivElement | null>(null);
  const commands = useCommands();
  const entries = useEntries(commands);
  useHotkeyScope("palette", true, { exclusive: true });
  useDismiss(true, [() => panel.current], () => closePalette());

  useEffect(() => {
    const prev = document.activeElement as HTMLElement | null;
    input.current?.focus();
    return () => {
      if (prev && document.contains(prev)) prev.focus({ preventScroll: true });
    };
  }, []);

  const groups = useMemo(() => {
    const ranked = fuzzyFilter(entries, query, (e) => [e.title, ...e.keywords]);
    const byGroup = new Map<string, Array<{ e: Entry; m: FuzzyMatch }>>();
    for (const { item, match } of ranked) {
      const g = byGroup.get(item.group) ?? [];
      g.push({ e: item, m: match });
      byGroup.set(item.group, g);
    }
    const q = query.trim();
    const out = [...byGroup.entries()].map(([name, rows]) => ({ name, rows: rows.slice(0, q ? PER_GROUP : name === "Projects" ? 5 : name === "Scenes" ? 8 : name === "Skills" ? 0 : 12), best: rows[0]?.m.score ?? 0 })).filter((g) => g.rows.length > 0);
    out.sort((a, b) => (q ? b.best - a.best : 0) || groupRank(a.name) - groupRank(b.name) || a.name.localeCompare(b.name));
    return out;
  }, [entries, query]);

  const flat = useMemo(() => groups.flatMap((g) => g.rows), [groups]);
  const clamped = Math.min(active, Math.max(0, flat.length - 1));

  useEffect(() => setActive(0), [query]);
  useEffect(() => {
    list.current?.querySelector<HTMLElement>(`[data-index="${clamped}"]`)?.scrollIntoView({ block: "nearest" });
  }, [clamped]);

  const runAt = (i: number) => {
    const row = flat[i];
    if (!row) return;
    closePalette();
    void Promise.resolve(row.e.run()).catch(() => undefined);
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === "ArrowDown" || (e.ctrlKey && e.key === "n")) {
      e.preventDefault();
      setActive((clamped + 1) % Math.max(1, flat.length));
    } else if (e.key === "ArrowUp" || (e.ctrlKey && e.key === "p")) {
      e.preventDefault();
      setActive((clamped - 1 + flat.length) % Math.max(1, flat.length));
    } else if (e.key === "Enter") {
      e.preventDefault();
      runAt(clamped);
    } else if (e.key === "Tab") {
      e.preventDefault();
    }
  };

  let index = -1;
  const activeId = flat[clamped] ? `palette-${flat[clamped].e.id}` : undefined;
  return (
    <Portal>
      <div className="palette-scrim">
        <div ref={panel} className="palette" role="dialog" aria-modal="true" aria-label="Command palette" onKeyDown={onKeyDown}>
          <div className="palette__input">
            <Icon name="search" size={16} />
            <input
              ref={input}
              value={query}
              onChange={(e) => {
                setQuery(e.target.value);
                patchUi((u) => ({ palette: { ...u.palette, query: e.target.value } }));
              }}
              placeholder="Search areas, scenes, projects and commands"
              role="combobox"
              aria-expanded="true"
              aria-controls="palette-list"
              aria-activedescendant={activeId}
              aria-autocomplete="list"
              spellCheck={false}
              autoComplete="off"
            />
            <Kbd combo="escape" />
          </div>
          <div ref={list} id="palette-list" className="palette__list" role="listbox" aria-label="Results">
            {flat.length === 0 && <div className="palette__empty">Nothing matches “{query.trim()}”.</div>}
            {groups.map((g) => (
              <div key={g.name} role="group" aria-label={g.name}>
                <div className="palette__group" aria-hidden="true">
                  {g.name}
                </div>
                {g.rows.map(({ e, m }) => {
                  index += 1;
                  const i = index;
                  return (
                    <div
                      key={e.id}
                      id={`palette-${e.id}`}
                      role="option"
                      aria-selected={i === clamped}
                      data-index={i}
                      className="palette__item"
                      onPointerMove={() => {
                        if (i !== clamped) setActive(i);
                      }}
                      onClick={() => runAt(i)}
                    >
                      {e.icon ? <Icon name={e.icon} size={16} /> : <Icon name="chevron-right" size={16} />}
                      <span className="palette__label">{highlight(e.title, m)}</span>
                      {e.hint && <span className="palette__hint">{e.hint}</span>}
                      {e.shortcut && <Kbd combo={e.shortcut} />}
                    </div>
                  );
                })}
              </div>
            ))}
          </div>
          <div className="palette__foot" aria-hidden="true">
            <span>
              <Kbd combo="arrowup" />
              <Kbd combo="arrowdown" /> move
            </span>
            <span>
              <Kbd combo="enter" /> run
            </span>
            <span>
              <Kbd combo="escape" /> close
            </span>
          </div>
        </div>
      </div>
    </Portal>
  );
}
