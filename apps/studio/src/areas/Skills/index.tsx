/**
 * Skills area: grouped list (Built-in, Yours, Project) with search; reader
 * (SKILL.md + files); SKILL.md editor; enable/disable; Customise (copy a
 * built-in into Yours); New skill; Import a folder. Live on `skills.changed`.
 * `#/skills/new` opens the New skill sheet.
 */
import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { reveal } from "../../lib/api";
import { useEvent } from "../../lib/events";
import { fuzzyFilter } from "../../lib/fuzzy";
import { navigate, useRoute } from "../../lib/router";
import { toast, useServer } from "../../lib/store";
import { Icon } from "../../icons";
import { Button, Empty, GridLoader, Menu, MenuItem, ScrollArea, SplitView, TextInput } from "../../ui";
import { errorLine, firstLine, toastError } from "../../shell/feedback";
import { listSkills, skillAction, skillKey, type SkillProblem, type SkillSource, type SkillSummary } from "./model";
import { SkillPane } from "./SkillPane";
import { ConfirmSheet, ImportSkillSheet, NewSkillSheet } from "./SkillSheets";
import "./skills.css";

const GROUPS: ReadonlyArray<{ source: SkillSource; title: string; empty: string }> = [
  { source: "builtin", title: "Built-in", empty: "" },
  { source: "user", title: "Yours", empty: "Customise a built-in or create a skill." },
  { source: "project", title: "Project", empty: "Skills saved in this project’s skills folder." },
];

type SheetKind = "new" | "import" | null;

function SkillRow({ s, selected, onSelect }: { s: SkillSummary; selected: boolean; onSelect: () => void }) {
  const ref = useRef<HTMLButtonElement | null>(null);
  // A skill selected elsewhere (just created, imported, opened from ⌘K) scrolls into view.
  useEffect(() => {
    if (selected) ref.current?.scrollIntoView({ block: "nearest" });
  }, [selected]);
  return (
    <button
      ref={ref}
      type="button"
      role="option"
      aria-selected={selected}
      className="sk-row"
      data-disabled={!s.enabled ? "" : undefined}
      data-shadowed={s.shadowed ? "" : undefined}
      onClick={onSelect}
      title={s.description}
    >
      <span className="sk-row__name">{s.name}</span>
      {s.shadowed && <span className="sk-row__tag">shadowed</span>}
      {!s.enabled && <span className="sk-row__tag">off</span>}
      <span className="sk-row__desc">{s.description}</span>
    </button>
  );
}

/** Skills: craft knowledge agents read before working. */
export default function Skills() {
  const { path, query: routeQuery } = useRoute();
  const wanted = routeQuery.get("skill");
  const online = useServer((s) => s.status === "online");
  const hasProject = useServer((s) => !!s.focus.project);
  const [skills, setSkills] = useState<SkillSummary[] | null>(null);
  const [problems, setProblems] = useState<SkillProblem[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<string | null>(null);
  const [sheet, setSheet] = useState<SheetKind>(null);
  const [dirty, setDirty] = useState(false);
  const [pending, setPending] = useState<string | null>(null);
  const [reloadTick, setReloadTick] = useState(0);
  const search = useRef<HTMLInputElement | null>(null);

  const load = useCallback(async (): Promise<SkillSummary[] | null> => {
    setLoading(true);
    try {
      const { skills: list, problems: broken } = await listSkills();
      setSkills(list);
      setProblems(broken);
      setError(null);
      return list;
    } catch (err) {
      setError(errorLine(err, "Could not load skills"));
      return null;
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (online) void load();
  }, [online, load]);

  useEvent("skills.changed", () => {
    void load();
    setReloadTick((n) => n + 1);
  });

  // #/skills/new opens the sheet (palette command).
  useEffect(() => {
    if (path[0] === "new") {
      setSheet("new");
      navigate("skills");
    }
  }, [path]);

  // #/skills?skill=<name> (palette) selects that skill once the list is in.
  useEffect(() => {
    if (!wanted || !skills) return;
    const hit = skills.find((s) => s.name === wanted && !s.shadowed) ?? skills.find((s) => s.name === wanted);
    if (hit) {
      setQuery("");
      if (dirty) setPending(skillKey(hit));
      else setSelected(skillKey(hit));
    }
    navigate("skills");
  }, [wanted, skills, dirty]);

  const filtered = useMemo(() => {
    if (!skills) return [];
    if (!query.trim()) return skills;
    return fuzzyFilter(skills, query, (s) => [s.name, s.description, ...s.tags]).map((r) => r.item);
  }, [skills, query]);

  const current = useMemo(() => skills?.find((s) => skillKey(s) === selected) ?? null, [skills, selected]);
  // The server reveals the workspace and the user skills folder: project and user skills (built-ins ship inside the app).
  const revealable = current && current.source !== "builtin" ? current.path : undefined;

  // Default selection: the first skill once the list loads.
  useEffect(() => {
    if (!skills || skills.length === 0 || wanted) return;
    if (!selected || !skills.some((s) => skillKey(s) === selected)) setSelected(skillKey(skills.find((s) => !s.shadowed) ?? skills[0]));
  }, [skills, selected, wanted]);

  const select = (key: string) => {
    if (key === selected) return;
    if (dirty) setPending(key);
    else setSelected(key);
  };

  /** Select the active copy of `name` in a fresh list (preferring `source`). */
  const selectByName = (list: SkillSummary[] | null, name: string, source?: SkillSource) => {
    const hit = list?.find((s) => s.name === name && s.source === source) ?? list?.find((s) => s.name === name && !s.shadowed);
    if (!hit) return;
    setDirty(false);
    setSelected(skillKey(hit));
  };

  const toggle = async (s: SkillSummary, enabled: boolean) => {
    setSkills((prev) => prev?.map((x) => (x.name === s.name ? { ...x, enabled } : x)) ?? prev);
    try {
      await skillAction(enabled ? "enable" : "disable", s.name);
      toast(enabled ? `Enabled “${s.name}”` : `Disabled “${s.name}”`, { duration: 1800 });
    } catch (err) {
      setSkills((prev) => prev?.map((x) => (x.name === s.name ? { ...x, enabled: !enabled } : x)) ?? prev);
      toastError(err, "Could not change the skill");
    }
  };

  const onKeyDownList = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const keys = filtered.map(skillKey);
    const i = selected ? keys.indexOf(selected) : -1;
    const next = keys[e.key === "ArrowDown" ? Math.min(keys.length - 1, i + 1) : Math.max(0, i - 1)];
    if (next) {
      select(next);
      e.currentTarget.querySelector<HTMLElement>(`[data-key="${CSS.escape(next)}"] .sk-row`)?.focus();
    }
  };

  const list = (
    <div className="pane sk-list">
      <div className="sk-list__head">
        <TextInput
          ref={search}
          size="sm"
          icon="search"
          variant="sunken"
          placeholder="Search skills"
          aria-label="Search skills"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape" && query) {
              e.stopPropagation();
              setQuery("");
            }
          }}
        />
        <Menu
          label="Add skill"
          placement="bottom-end"
          trigger={
            <Button size="sm" variant="secondary" icon="plus" disabled={!online} aria-label="Add skill">
              New
            </Button>
          }
        >
          <MenuItem icon="plus" onSelect={() => setSheet("new")}>
            New skill…
          </MenuItem>
          <MenuItem icon="folder" onSelect={() => setSheet("import")}>
            Import a folder…
          </MenuItem>
        </Menu>
      </div>
      <ScrollArea className="sk-list__body" fade>
        {online && problems.length > 0 && <SkillProblems problems={problems} />}
        {!online ? (
          <Empty size="sm" icon="skills" title="Offline" description="Skills load from the studio server." />
        ) : error && !skills ? (
          <Empty size="sm" icon="warning" title="Couldn’t load skills" description={error} action={{ label: "Try again", icon: "refresh", variant: "secondary", onClick: () => void load() }} />
        ) : !skills ? (
          <div className="sk-center">
            <GridLoader label="Loading skills" />
          </div>
        ) : filtered.length === 0 ? (
          <div className="sk-none">Nothing matches “{query.trim()}”.</div>
        ) : (
          <div role="listbox" aria-label="Skills" onKeyDown={onKeyDownList}>
            {GROUPS.map((g) => {
              const rows = filtered.filter((s) => s.source === g.source);
              if (rows.length === 0 && (query.trim() || !g.empty)) return null;
              return (
                <div key={g.source} role="group" aria-label={g.title} className="sk-group">
                  <div className="sk-group__title" aria-hidden="true">
                    <span>{g.title}</span>
                    <span className="mono">{rows.length}</span>
                  </div>
                  {rows.length === 0 ? (
                    <div className="sk-group__empty">{g.empty}</div>
                  ) : (
                    rows.map((s) => (
                      <div key={skillKey(s)} data-key={skillKey(s)}>
                        <SkillRow s={s} selected={skillKey(s) === selected} onSelect={() => select(skillKey(s))} />
                      </div>
                    ))
                  )}
                </div>
              );
            })}
          </div>
        )}
        {loading && skills && (
          <div className="sk-list__loading">
            <GridLoader size={10} label="Refreshing" />
          </div>
        )}
      </ScrollArea>
    </div>
  );

  return (
    <div className="sk">
      <SplitView id="skills.list" side="start" defaultSize={280} min={220} max={420} label="Resize skill list" pane={list}>
        <div className="sk-main">
          {current ? (
            <SkillPane
              key={skillKey(current)}
              summary={current}
              overridesBuiltin={current.source !== "builtin" && !!skills?.some((s) => s.source === "builtin" && s.name === current.name)}
              reloadTick={reloadTick}
              onDirty={setDirty}
              onToggle={(on) => void toggle(current, on)}
              onCopied={(name) => {
                void load().then((list) => selectByName(list, name, "user"));
              }}
              onDeleted={() => {
                // A built-in (or other copy) with the same name takes over: keep it open.
                const name = current.name;
                setDirty(false);
                setSelected(null);
                void load().then((list) => selectByName(list, name));
              }}
              onReveal={revealable ? () => void reveal(revealable).catch((err) => toastError(err, "Could not reveal the folder")) : undefined}
            />
          ) : skills && skills.length === 0 ? (
            <Empty icon="skills" title="No skills yet" description="Skills teach agents how this studio likes things done." action={{ label: "New skill", icon: "plus", onClick: () => setSheet("new") }} />
          ) : (
            <Empty icon="skills" title="Pick a skill" description="Read how agents approach painting, line art, timing and more." />
          )}
        </div>
      </SplitView>

      <NewSkillSheet
        open={sheet === "new"}
        onClose={() => setSheet(null)}
        onDone={(name) => {
          setSheet(null);
          toast(`Created skill “${name}”`, { tone: "ok" });
          void load().then((list) => selectByName(list, name, "user"));
        }}
      />
      <ImportSkillSheet
        open={sheet === "import"}
        hasProject={hasProject}
        onClose={() => setSheet(null)}
        onDone={(name, text) => {
          setSheet(null);
          toast(firstLine(text, "Imported"), { tone: "ok" });
          void load().then((list) => {
            if (name) selectByName(list, name);
          });
        }}
      />
      <ConfirmSheet
        open={pending !== null}
        title="Discard your edits?"
        description="The SKILL.md you are editing has unsaved changes."
        confirm="Discard"
        danger
        onClose={() => setPending(null)}
        onConfirm={() => {
          setDirty(false);
          setSelected(pending);
          setPending(null);
        }}
      />
    </div>
  );
}

/** Skill folders that could not be loaded: what is wrong with each and how to fix it. */
function SkillProblems({ problems }: { problems: SkillProblem[] }) {
  const n = problems.length;
  return (
    <details className="sk-problems" open={n <= 2}>
      <summary>
        <Icon name="warning" size={12} />
        {n === 1 ? "1 skill folder could not be loaded" : `${n} skill folders could not be loaded`}
      </summary>
      <ul>
        {problems.map((p) => (
          <li key={`${p.source}:${p.folder}`}>
            <span className="sk-problems__folder">
              {p.folder} <span className="sk-problems__src">{p.source === "project" ? "project" : p.source === "user" ? "yours" : "built-in"}</span>
            </span>
            <span>
              {p.message}
              {p.at ? <span className="mono"> (at {p.at})</span> : null}
            </span>
            {p.hint && <span className="sk-problems__hint">{p.hint}</span>}
            {p.path && (
              <span className="sk-problems__path mono truncate" title={p.path}>
                {p.path}
              </span>
            )}
          </li>
        ))}
      </ul>
    </details>
  );
}
