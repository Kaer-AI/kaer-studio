/**
 * Board: the film as a storyboard. Grid of shot cards (drag / Alt+arrows to
 * reorder → `scene reorder`), a detail pane for the selection (`scene update`,
 * one commit per field), New shot (`scene create kind shot` after the
 * selection), the stills shelf, and the film strip at the bottom (runtime,
 * audio lanes, subtitles, Export film). Live on scene.list / scene.changed /
 * project.changed.
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { call } from "../../lib/api";
import { useEvent } from "../../lib/events";
import { duration as secs, timecode } from "../../lib/format";
import { useHotkeys } from "../../lib/hotkeys";
import { navigate } from "../../lib/router";
import { shallowEqual, toast, useServer } from "../../lib/store";
import { loadScenes, openScene } from "../../lib/sync";
import { Button, Empty, ScrollArea, SplitView, hasOpenLayer } from "../../ui";
import { FilmStrip } from "./FilmStrip";
import { ShotDetail } from "./ShotDetail";
import { ShotGrid, type SelectMode } from "./ShotGrid";
import { StillsShelf } from "./StillsShelf";
import { applyOrder, errText, localFilm, mergeOrder, useFilm } from "./model";
import "./board.css";

/** Board area. */
export default function Board() {
  const project = useServer((s) => s.focus.project);
  if (!project) {
    return <Empty icon="board" title="Open a project to see its storyboard" description="Shots appear here as cards, in the order the film plays them." />;
  }
  return <BoardView key={project} project={project} />;
}

function BoardView({ project }: { project: string }) {
  const scenes = useServer((s) => (s.scenesFor === project ? s.scenes : []), shallowEqual);
  const loadedScenes = useServer((s) => s.scenesFor === project);
  const fps = useServer((s) => s.projects.find((p) => p.id === project)?.fps ?? 24);
  const online = useServer((s) => s.status === "online");

  const [pending, setPending] = useState<string[] | null>(null);
  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set());
  const [lead, setLead] = useState<string | null>(null);
  const anchor = useRef<string | null>(null);
  const [creating, setCreating] = useState(false);

  const shots = useMemo(() => applyOrder(scenes.filter((s) => s.kind === "shot"), pending), [scenes, pending]);
  const stills = useMemo(() => scenes.filter((s) => s.kind !== "shot"), [scenes]);
  const ids = shots.map((s) => s.id);

  const film = useFilm(project, fps);
  // The film's own layout when it matches the board order, else computed locally (optimistic reorder, stale film).
  const filmInfo = useMemo(() => {
    const f = film.info;
    // Until the shot list loads, the film's own layout is the best there is.
    if (f && !loadedScenes) return f;
    if (f && f.shots.length === shots.length && f.shots.every((x, i) => x.id === shots[i].id)) return f;
    return localFilm(shots, f?.fps ?? fps, f);
  }, [film.info, shots, fps, loadedScenes]);

  // Drop selections of shots that disappeared.
  useEffect(() => {
    const live = new Set(ids);
    if ([...selected].some((id) => !live.has(id))) setSelected(new Set([...selected].filter((id) => live.has(id))));
    if (lead && !live.has(lead)) setLead(null);
  }, [ids.join("|")]);

  /* live updates: coalesce bursts of agent edits into one refetch */
  const timer = useRef<number | null>(null);
  // Sticky across the debounce: any call in the burst that wanted scenes reloads them.
  const wantScenes = useRef(false);
  const refresh = (scenesToo: boolean) => {
    if (scenesToo) wantScenes.current = true;
    if (timer.current) window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => {
      timer.current = null;
      const scenesNow = wantScenes.current;
      wantScenes.current = false;
      if (scenesNow) void loadScenes(project);
      film.reload();
    }, 250);
  };
  useEffect(() => () => {
    if (timer.current) window.clearTimeout(timer.current);
  }, []);
  useEvent("scene.changed", (e) => {
    if (e.project === project) refresh(true);
  });
  useEvent("scene.list", (e) => {
    if (e.project === project) refresh(false);
  });
  useEvent("project.changed", (e) => {
    if (e.project === project) refresh(false);
  });

  /* selection */
  const select = (id: string, mode: SelectMode) => {
    if (mode === "range" && anchor.current && ids.includes(anchor.current)) {
      const a = ids.indexOf(anchor.current);
      const b = ids.indexOf(id);
      setSelected(new Set(ids.slice(Math.min(a, b), Math.max(a, b) + 1)));
    } else if (mode === "toggle") {
      const next = new Set(selected);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      setSelected(next);
      anchor.current = id;
    } else {
      setSelected(new Set([id]));
      anchor.current = id;
    }
    setLead(id);
  };
  const clear = () => {
    setSelected(new Set());
    setLead(null);
  };

  const open = (id: string) => {
    void openScene(id);
    navigate("studio");
  };

  /* reorder (optimistic) */
  const reorder = async (shotOrder: string[]) => {
    setPending(shotOrder);
    try {
      await call("scene", { action: "reorder", project, order: mergeOrder(scenes, shotOrder) });
      await loadScenes(project);
      film.reload();
    } catch (err) {
      toast(errText(err, "Could not reorder the shots"), { tone: "danger" });
    } finally {
      setPending(null);
    }
  };

  /* new shot after the selection */
  const newShot = async () => {
    if (creating || !online) return;
    const after = [...ids].reverse().find((id) => selected.has(id)) ?? ids[ids.length - 1];
    const taken = new Set(scenes.map((s) => s.name));
    let n = shots.length + 1;
    while (taken.has(`Shot ${String(n).padStart(2, "0")}`)) n += 1;
    setCreating(true);
    try {
      const r = await call<Record<string, unknown> | null>("scene", {
        action: "create",
        project,
        kind: "shot",
        name: `Shot ${String(n).padStart(2, "0")}`,
        ...(after ? { after } : {}),
      });
      const d = r.data ?? {};
      const nested = d.scene && typeof d.scene === "object" ? (d.scene as Record<string, unknown>) : null;
      const id = typeof d.id === "string" ? d.id : typeof nested?.id === "string" ? nested.id : null;
      await loadScenes(project);
      film.reload();
      if (id) {
        setSelected(new Set([id]));
        setLead(id);
        anchor.current = id;
      }
    } catch (err) {
      toast(errText(err, "Could not create the shot"), { tone: "danger" });
    } finally {
      setCreating(false);
    }
  };

  useHotkeys({
    n: () => void newShot(),
    escape: () => (hasOpenLayer() || selected.size === 0 ? false : clear()),
  });

  const selShots = shots.filter((s) => selected.has(s.id));
  const leadShot = lead ? shots.find((s) => s.id === lead) ?? null : null;
  const detailShots = leadShot ? [leadShot, ...selShots.filter((s) => s.id !== leadShot.id)] : selShots;

  const header = (
    <header className="bd-head">
      <h1 className="bd-title">Board</h1>
      <span className="mono bd-dim">
        {shots.length} shot{shots.length === 1 ? "" : "s"} · {timecode(filmInfo.total, filmInfo.fps)}
      </span>
      {selected.size > 1 && <span className="bd-dim">{selected.size} selected</span>}
      <span className="bd-spacer" />
      <Button size="sm" variant="secondary" icon="plus" kbd="n" loading={creating} disabled={!online} onClick={() => void newShot()}>
        New shot
      </Button>
    </header>
  );

  const main = (
    <ScrollArea className="bd-scroll" aria-label="Storyboard">
      <div className="bd-page">
        {header}
        {!loadedScenes ? (
          <div className="bd-skeleton" aria-busy aria-label="Loading shots">
            {Array.from({ length: 6 }, (_, i) => (
              <div key={i} className="bd-skeleton__card" />
            ))}
          </div>
        ) : shots.length === 0 ? (
          <Empty
            size="sm"
            fill={false}
            icon="board"
            title="No shots yet"
            description="A shot is a timed scene. The film plays them in this order."
            action={online ? { label: "New shot", icon: "plus", variant: "secondary", kbd: "n", onClick: () => void newShot() } : undefined}
          />
        ) : (
          <ShotGrid
            project={project}
            shots={shots}
            fps={fps}
            selected={selected}
            lead={lead}
            onSelect={select}
            onSelectAll={() => setSelected(new Set(ids))}
            onOpen={open}
            onReorder={(o) => void reorder(o)}
            disabled={!online || pending !== null}
          />
        )}
        <StillsShelf project={project} stills={stills} onOpen={open} />
      </div>
    </ScrollArea>
  );

  const leadIndex = leadShot ? ids.indexOf(leadShot.id) : 0;

  return (
    <div className="bd">
      <SplitView
        id="board.film"
        side="end"
        direction="vertical"
        defaultSize={188}
        min={132}
        max={420}
        label="Resize film strip"
        paneClassName="bd-film-pane"
        pane={
          <FilmStrip
            project={project}
            film={filmInfo}
            shots={shots}
            selected={selected}
            onSelect={(id) => select(id, "replace")}
            onChanged={() => refresh(false)}
            onLocal={(f) => film.setInfo(f)}
            online={online}
            loaded={film.loaded}
          />
        }
      >
        <SplitView
          id="board.detail"
          side="end"
          defaultSize={300}
          min={260}
          max={480}
          collapsed={detailShots.length === 0}
          label="Resize shot details"
          paneClassName="bd-detail-pane"
          pane={
            detailShots.length > 0 ? (
              <ShotDetail project={project} shots={detailShots} index={leadIndex} fps={fps} onOpen={open} onClose={clear} />
            ) : null
          }
        >
          {main}
        </SplitView>
      </SplitView>
      {film.error && !film.info && online && (
        <p className="bd-film-error" role="status">
          Film: {film.error} · showing the layout from the shot list ({secs(filmInfo.total, filmInfo.fps)})
        </p>
      )}
    </div>
  );
}

