/**
 * Film preview (Board ▸ Film ▸ Preview): every shot in film order with the
 * film's sound and subtitles, without exporting, to judge timing as a whole.
 * Space plays, ←/→ step a frame, [ / ] jump between shots, Home / End, M mutes,
 * Esc closes. Edits to a shot (by anyone) show on the next pass; a change to
 * the film reloads it where the playhead is. Playback lives in ./player.ts.
 */
import { useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type PointerEvent } from "react";
import { call } from "../../lib/api";
import { useEvent } from "../../lib/events";
import { timecode } from "../../lib/format";
import { useHotkeys, useHotkeyScope } from "../../lib/hotkeys";
import { Icon } from "../../icons";
import { GridLoader, IconButton, Portal, useDismiss, useFocusTrap, usePresence } from "../../ui";
import { parseSvg } from "../Studio/stage/svgDom";
import { cueAt, locate, planOf, shotJump, type FilmPlan } from "./filmPlay";
import { errText } from "./model";
import { FilmPlayer, type PlayerView } from "./player";

export interface FilmPreviewProps {
  project: string;
  open: boolean;
  onClose: () => void;
  /** Film frame to start at (the selected shot's start). */
  from?: number;
}

/** Full-window film preview. */
export function FilmPreview({ project, open, onClose, from = 0 }: FilmPreviewProps) {
  const { mounted, state } = usePresence(open, 140);
  if (!mounted) return null;
  return (
    <Portal>
      <div className="k-scrim fp-scrim" data-state={state}>
        <PreviewPanel project={project} open={open} onClose={onClose} from={from} />
      </div>
    </Portal>
  );
}

const IDLE: PlayerView = { frame: 0, playing: false, waiting: false, svg: null, error: null, decoding: 0 };
const noop = () => () => undefined;

function PreviewPanel({ project, open, onClose, from }: Required<FilmPreviewProps>) {
  const panel = useRef<HTMLDivElement | null>(null);
  useFocusTrap(panel, open);
  useHotkeyScope("film-preview", open, { exclusive: true });
  useDismiss(open, [() => panel.current], onClose, { outside: false });

  const [plan, setPlan] = useState<FilmPlan | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [muted, setMuted] = useState(false);
  const mutedRef = useRef(muted);
  mutedRef.current = muted;
  // Where to pick up when the film reloads (a new player): the frame, and whether it was playing.
  const resume = useRef({ frame: from, playing: false });
  const seq = useRef(0);
  const load = () => {
    const n = ++seq.current;
    call<unknown>("film", { action: "get", project }).then(
      (r) => {
        if (n !== seq.current) return;
        const p = planOf(r.data);
        if (!p || p.shots.length === 0) setLoadError("The film has no shots with frames yet.");
        else {
          setLoadError(null);
          // Same layout, clips and cues: keep the player (and its frames).
          setPlan((prev) => (prev && JSON.stringify(prev) === JSON.stringify(p) ? prev : p));
        }
      },
      (err: unknown) => {
        if (n === seq.current) setLoadError(errText(err, "Could not load the film"));
      },
    );
  };
  useEffect(load, [project]);

  // One player per plan, made and disposed by the effect (StrictMode-safe).
  const [player, setPlayer] = useState<FilmPlayer | null>(null);
  useEffect(() => {
    if (!plan) return;
    const p = new FilmPlayer(project, plan);
    p.setMuted(mutedRef.current);
    const r = resume.current;
    p.seek(r.frame);
    if (r.playing) p.play();
    setPlayer(p);
    return () => {
      const v = p.get();
      resume.current = { frame: v.frame, playing: v.playing };
      p.dispose();
    };
  }, [plan, project]);
  useEffect(() => player?.setMuted(muted), [muted, player]);

  const subscribe = useMemo(() => (player ? (fn: () => void) => player.subscribe(fn) : noop), [player]);
  const view = useSyncExternalStore(subscribe, () => player?.get() ?? IDLE);

  // A shot's drawing changed: refetch its frames. The film itself changed: reload where we are.
  useEvent("scene.changed", (e) => {
    if (e.project === project) player?.invalidate(e.scene);
  });
  useEvent("project.changed", (e) => {
    if (e.project === project) load();
  });
  useEvent("scene.list", (e) => {
    if (e.project === project) load();
  });

  const jump = (dir: -1 | 1) => {
    if (!player || !plan) return;
    // The player's frame, not the render's: presses can come faster than renders.
    const f = shotJump(plan.shots, player.get().frame, dir, plan.fps);
    if (f !== null) player.seek(f);
  };
  useHotkeys(
    {
      space: (e) => {
        // A focused button takes Space itself.
        if (e.target instanceof HTMLElement && e.target.closest("button")) return;
        e.preventDefault();
        player?.toggle();
      },
      arrowleft: () => player?.step(-1),
      arrowright: () => player?.step(1),
      "[": () => jump(-1),
      "]": () => jump(1),
      "shift+arrowleft": () => jump(-1),
      "shift+arrowright": () => jump(1),
      home: () => player?.seek(0),
      end: () => {
        if (plan) player?.seek(plan.total - 1);
      },
      m: () => setMuted((m) => !m),
    },
    { scope: "film-preview", preventDefault: false },
  );

  const at = plan ? locate(plan.shots, view.frame, plan.fps) : null;
  const shot = plan && at ? plan.shots[at.index] : null;
  const cue = plan && plan.subtitles ? cueAt(plan.cues, view.frame / plan.fps) : null;

  return (
    <div ref={panel} role="dialog" aria-modal="true" aria-label="Film preview" className="fp" tabIndex={-1}>
      <header className="fp__head">
        <Icon name="film" size={14} />
        <span className="fp__title">Film preview</span>
        {shot && at && (
          <span className="fp__shot truncate">
            <span className="mono">{at.index + 1}</span> {shot.name}
          </span>
        )}
        <span className="fp__spacer" />
        <span className="fp__keys">Space play · ← → frame · [ ] shot · M mute</span>
        <IconButton icon="close" label="Close" shortcut="escape" size="sm" onClick={onClose} tooltipPlacement="left" />
      </header>
      <Screen plan={plan} view={view} cue={cue?.text ?? null} error={loadError ?? view.error} />
      {plan && player && <Transport plan={plan} player={player} view={view} muted={muted} onMute={() => setMuted((m) => !m)} onJump={jump} />}
    </div>
  );
}

/** The frame, fitted to the window at the film's aspect, with the subtitle. */
function Screen({ plan, view, cue, error }: { plan: FilmPlan | null; view: PlayerView; cue: string | null; error: string | null }) {
  const stage = useRef<HTMLDivElement | null>(null);
  const host = useRef<HTMLDivElement | null>(null);
  const shown = useRef<string | null>(null);
  const [box, setBox] = useState({ w: 0, h: 0 });

  const measure = () => {
    const el = stage.current;
    if (el) setBox((b) => (b.w === el.clientWidth && b.h === el.clientHeight ? b : { w: el.clientWidth, h: el.clientHeight }));
  };
  useLayoutEffect(() => {
    const el = stage.current;
    if (!el) return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  // Again once the film loads: the transport bar below takes its room then.
  useLayoutEffect(measure, [plan]);

  // Swap the SVG in place (parsed and cleaned like the stage's).
  useLayoutEffect(() => {
    const el = host.current;
    if (!el || view.svg === null || view.svg === shown.current) return;
    try {
      const root = parseSvg(view.svg, "fp-", false);
      root.removeAttribute("width");
      root.removeAttribute("height");
      root.setAttribute("preserveAspectRatio", "xMidYMid meet");
      root.style.width = "100%";
      root.style.height = "100%";
      root.style.display = "block";
      el.replaceChildren(root);
      shown.current = view.svg;
    } catch {
      /* a bad frame keeps the last good one */
    }
  }, [view.svg]);

  const aspect = plan ? plan.width / Math.max(1, plan.height) : 16 / 9;
  const w = Math.max(0, Math.min(box.w, box.h * aspect));
  const h = w / aspect;
  return (
    // Focus starts here (not on a button), so Space plays rather than presses Close.
    <div ref={stage} className="fp__stage" tabIndex={-1} data-autofocus>
      <div className="fp__screen" style={{ width: w, height: h }}>
        <div ref={host} className="fp__frame" />
        {(view.svg === null || view.waiting) && !error && (
          <div className="fp__wait" aria-live="polite">
            <GridLoader size={14} color="currentColor" />
            <span>{plan ? "Loading frames…" : "Loading the film…"}</span>
          </div>
        )}
        {error && (
          <div className="fp__wait fp__wait--error" role="alert">
            <Icon name="warning" size={16} />
            <span>{error}</span>
          </div>
        )}
        {cue && <div className="fp__sub">{cue}</div>}
      </div>
    </div>
  );
}

function Transport({ plan, player, view, muted, onMute, onJump }: { plan: FilmPlan; player: FilmPlayer; view: PlayerView; muted: boolean; onMute: () => void; onJump: (dir: -1 | 1) => void }) {
  const track = useRef<HTMLDivElement | null>(null);
  const frameAt = (clientX: number) => {
    const r = track.current?.getBoundingClientRect();
    if (!r || r.width <= 0) return 0;
    return Math.floor(((clientX - r.left) / r.width) * plan.total);
  };
  const onDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    player.seek(frameAt(e.clientX));
  };
  const onMove = (e: PointerEvent<HTMLDivElement>) => {
    if (e.currentTarget.hasPointerCapture(e.pointerId)) player.seek(frameAt(e.clientX));
  };
  const onUp = (e: PointerEvent<HTMLDivElement>) => {
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
  };
  const pct = (f: number) => `${(f / Math.max(1, plan.total)) * 100}%`;
  const hasSound = plan.clips.length > 0;
  return (
    <footer className="fp__bar">
      <div className="fp__controls">
        <IconButton size="sm" icon="key-prev" iconSize={14} label="Previous shot" shortcut="[" onClick={() => onJump(-1)} />
        <IconButton size="sm" icon="step-back" iconSize={14} label="Previous frame" shortcut="arrowleft" onClick={() => player.step(-1)} />
        <IconButton size="sm" icon={view.playing ? "pause" : "play"} iconSize={14} label={view.playing ? "Pause" : "Play"} shortcut="space" active={view.playing} onClick={() => player.toggle()} />
        <IconButton size="sm" icon="step-forward" iconSize={14} label="Next frame" shortcut="arrowright" onClick={() => player.step(1)} />
        <IconButton size="sm" icon="key-next" iconSize={14} label="Next shot" shortcut="]" onClick={() => onJump(1)} />
        <span className="fp__tc mono" aria-label={`Frame ${view.frame} of ${plan.total}`}>
          {timecode(view.frame, plan.fps)} <span className="fp__dim">/ {timecode(plan.total, plan.fps)}</span>
        </span>
        <span className="fp__spacer" />
        {view.decoding > 0 && <span className="fp__dim">Decoding sound…</span>}
        {hasSound && <IconButton size="sm" icon={muted ? "volume-off" : "volume"} iconSize={14} label={muted ? "Sound muted" : "Mute sound"} shortcut="m" active={muted} onClick={onMute} />}
        <span className="fp__dim mono">{plan.fps} fps</span>
      </div>
      <div ref={track} className="fp__track" role="slider" aria-label="Film position" aria-valuemin={0} aria-valuemax={plan.total - 1} aria-valuenow={view.frame} tabIndex={-1} onPointerDown={onDown} onPointerMove={onMove} onPointerUp={onUp} onPointerCancel={onUp}>
        <div className="fp__shots">
          {plan.shots.map((s, i) => (
            <span key={s.id} className="fp__seg" data-alt={i % 2 === 1 ? "" : undefined} style={{ left: pct(s.start), width: pct(s.frames) }} title={`${i + 1} · ${s.name} · ${timecode(s.frames, plan.fps)}`}>
              <span className="fp__seg-n mono">{i + 1}</span>
              <span className="fp__seg-name truncate">{s.name}</span>
            </span>
          ))}
        </div>
        {hasSound && (
          <div className="fp__audio" aria-hidden="true">
            {plan.clips.map((c) => {
              const startF = Math.max(0, c.at * plan.fps);
              const len = c.length === null ? plan.total - startF : c.length * plan.fps;
              return <span key={c.id} className="fp__clip" style={{ left: pct(startF), width: pct(Math.min(plan.total - startF, len)) }} title={c.name} />;
            })}
          </div>
        )}
        <div className="fp__head-line" style={{ left: pct(view.frame + 0.5) }} aria-hidden="true" />
      </div>
    </footer>
  );
}
