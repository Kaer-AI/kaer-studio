/**
 * Film strip: shots as segments proportional to their durations, total
 * runtime, audio lanes (add from Library assets or upload, drag to move the
 * start, gain, remove), the subtitle toggle, Preview (the whole film with
 * sound, ./FilmPreview.tsx) and Export film with inline job progress.
 */
import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { thumbUrl, upload, type SceneSummary } from "../../lib/api";
import { plural, duration as secs, percent, timecode } from "../../lib/format";
import { navigate } from "../../lib/router";
import { toast, useServer } from "../../lib/store";
import { Icon } from "../../icons";
import { Button, GridLoader, IconButton, Menu, MenuItem, MenuSection, MenuSeparator, NumberField, Toggle, Tooltip } from "../../ui";
import { useLibrary, type Asset } from "../Library/model";
import { cancelJob, isLive, startExport, useJob } from "../Renders/jobs";
import { decode } from "../Studio/timeline/audio";
import { peaks, wavePath } from "../Studio/timeline/soundMath";
import { FilmPreview } from "./FilmPreview";
import { errText, filmCall, packLanes, posterFrame, useCommitBurst, type Clip, type FilmInfo } from "./model";

export interface FilmStripProps {
  project: string;
  film: FilmInfo;
  shots: SceneSummary[];
  selected: ReadonlySet<string>;
  onSelect: (id: string) => void;
  /** Refetch the film after a change. */
  onChanged: () => void;
  /** Apply a local film change at once (optimistic). */
  onLocal: (f: FilmInfo) => void;
  online: boolean;
  /** The film has loaded once (until then audio and subtitles are unknown, not empty). */
  loaded: boolean;
}

export function FilmStrip({ project, film, shots, selected, onSelect, onChanged, onLocal, online, loaded }: FilmStripProps) {
  const ffmpeg = useServer((s) => s.ffmpeg.available);
  const assets = useLibrary<Asset>(project, "assets");
  const durations = new Map(assets.rows.map((a) => [a.hash, a.durationMs]));
  const [clipSel, setClipSel] = useState<string | null>(null);
  const [jobId, setJobId] = useState<string | null>(null);
  const job = useJob(jobId);
  // An export being queued (until then there is no job to show or disable on).
  const [starting, setStarting] = useState(false);
  const startingRef = useRef(false);
  const lanesRef = useRef<HTMLDivElement | null>(null);
  const file = useRef<HTMLInputElement | null>(null);
  const [preview, setPreview] = useState(false);
  const total = Math.max(1, film.total);
  const byId = new Map(shots.map((s) => [s.id, s]));

  const clipFrames = (c: Clip): number | null => {
    const ms = c.durationMs ?? (durations.get(c.asset) != null ? Math.max(0, (durations.get(c.asset) ?? 0) - c.offsetMs) : undefined);
    return ms != null ? Math.max(1, Math.round((ms * film.fps) / 1000)) : null;
  };
  const lanes = packLanes(film.audio, (c) => clipFrames(c) ?? total - c.start);
  const firstSelected = film.shots.find((s) => selected.has(s.id));
  const addAt = firstSelected?.start ?? 0;

  const addAsset = async (a: Asset) => {
    const r = await filmCall(project, { action: "audio_add", asset: a.hash, start: addAt, name: a.name });
    if (r) onChanged();
  };
  const onUpload = async (picked: File[]) => {
    // The picker's `accept` is only a hint ("All files" sends anything): keep sound files.
    const files = picked.filter(isAudioFile);
    for (const f of picked) if (!isAudioFile(f)) toast(`${f.name} is not an audio file`, { tone: "danger" });
    for (const f of files) {
      try {
        const meta = await upload(f, project);
        const r = await filmCall(project, { action: "audio_add", asset: meta.hash, start: addAt, name: f.name.replace(/\.[^.]+$/, "") });
        if (r) onChanged();
      } catch (err) {
        toast(errText(err, `${f.name}: upload failed`), { tone: "danger" });
      }
    }
  };
  const updateClip = async (c: Clip, patch: Partial<Pick<Clip, "start" | "gainDb">>) => {
    onLocal({ ...film, audio: film.audio.map((x) => (x.id === c.id ? { ...x, ...patch } : x)) });
    const args: Record<string, unknown> = { action: "audio_update", id: c.id };
    if (patch.start != null) args.start = patch.start;
    if (patch.gainDb != null) args.gain_db = patch.gainDb;
    await filmCall(project, args);
    onChanged();
  };
  const removeClip = async (c: Clip) => {
    // Keep keyboard focus in the lanes: the next clip, else the lanes themselves.
    const blocks = Array.from(lanesRef.current?.querySelectorAll<HTMLElement>(".bd-clip") ?? []);
    const at = blocks.findIndex((b) => b.dataset.clip === c.id);
    const next = blocks[at + 1] ?? blocks[at - 1] ?? null;
    (next ?? lanesRef.current)?.focus();
    setClipSel(null);
    onLocal({ ...film, audio: film.audio.filter((x) => x.id !== c.id) });
    await filmCall(project, { action: "audio_remove", id: c.id });
    onChanged();
  };
  const setSubtitles = async (on: boolean) => {
    onLocal({ ...film, subtitles: on });
    await filmCall(project, { action: "subtitles", enabled: on });
    onChanged();
  };
  const exportFilm = async () => {
    // One export per click burst; the last job's state goes as this one starts.
    if (startingRef.current) return;
    startingRef.current = true;
    setStarting(true);
    setJobId(null);
    try {
      const id = await startExport({ kind: "film", project, format: ffmpeg ? "mp4" : "gif" }, "Film", { toast: false });
      if (id) setJobId(id);
    } finally {
      startingRef.current = false;
      setStarting(false);
    }
  };

  const selClip = film.audio.find((c) => c.id === clipSel) ?? null;
  const audioAssets = assets.rows.filter((a) => a.kind === "audio");

  return (
    <section className="bd-film" aria-label="Film">
      <header className="bd-film__bar">
        <span className="bd-film__label">
          <Icon name="film" size={14} /> Film
        </span>
        <span className="mono bd-film__runtime" title={`${plural(film.total, "frame")} at ${film.fps} fps`}>
          {timecode(film.total, film.fps)}
        </span>
        <span className="bd-dim">
          {film.shots.length} shot{film.shots.length === 1 ? "" : "s"} · {secs(film.total, film.fps)}
        </span>
        <span className="bd-spacer" />
        <Toggle checked={film.subtitles} onChange={(v) => void setSubtitles(v)} label="Subtitles" disabled={!online || !loaded} />
        <Menu
          label="Add audio"
          placement="top-end"
          trigger={
            <Button size="sm" variant="ghost" icon="music" disabled={!online}>
              Add audio
            </Button>
          }
        >
          <MenuSection label={firstSelected ? `At ${timecode(addAt, film.fps)} (selected shot)` : "At the start"}>
            {audioAssets.length === 0 && <MenuItem disabled>No audio in the library yet</MenuItem>}
            {audioAssets.length > 0 && (
              <div className="bd-menu-scroll">
                {audioAssets.map((a) => (
                  <MenuItem key={a.hash} icon="music" hint={a.durationMs ? `${(a.durationMs / 1000).toFixed(1)}s` : undefined} onSelect={() => void addAsset(a)}>
                    {a.name}
                  </MenuItem>
                ))}
              </div>
            )}
          </MenuSection>
          <MenuSeparator />
          <MenuItem icon="upload" onSelect={() => file.current?.click()}>
            Upload audio file…
          </MenuItem>
        </Menu>
        <input
          ref={file}
          type="file"
          accept="audio/*"
          multiple
          hidden
          onChange={(e) => {
            const files = Array.from(e.target.files ?? []);
            e.target.value = "";
            void onUpload(files);
          }}
        />
        <Tooltip label="Watch every shot in order with sound and subtitles">
          <Button size="sm" variant="secondary" icon="play" onClick={() => setPreview(true)} disabled={!online || film.shots.length === 0}>
            Preview
          </Button>
        </Tooltip>
        <FilmPreview project={project} open={preview} onClose={() => setPreview(false)} from={firstSelected?.start ?? 0} />
        <ExportState job={job} onCancel={() => job && void cancelJob(job.id)} />
        <Tooltip label={ffmpeg ? "All shots + audio + subtitles as MP4" : "No ffmpeg found: exports a GIF without audio. Set the path in Settings → Rendering."}>
          <Button size="sm" variant="primary" icon="export" onClick={() => void exportFilm()} disabled={!online || film.shots.length === 0 || starting || (!!job && isLive(job))}>
            Export film
          </Button>
        </Tooltip>
      </header>

      <div className="bd-film__tracks">
        <div className="bd-film__shots" role="list" aria-label="Shots in the film">
          {loaded && film.shots.length === 0 && <div className="bd-film__empty">Shots appear here in film order.</div>}
          {film.shots.map((fs, i) => {
            const s = byId.get(fs.id);
            return (
              <button
                key={fs.id}
                type="button"
                role="listitem"
                className="bd-seg"
                data-selected={selected.has(fs.id) || undefined}
                style={{ flexGrow: Math.max(1, fs.frames), flexBasis: 0 }}
                title={`${String(i + 1).padStart(2, "0")} ${s?.name ?? fs.id} · ${timecode(fs.start, film.fps)} · ${secs(fs.frames, film.fps)}`}
                onClick={() => onSelect(fs.id)}
              >
                {s && (
                  <img
                    className="bd-seg__thumb"
                    src={thumbUrl({ project, scene: fs.id, size: 128, frame: posterFrame(s), rev: s.rev })}
                    alt=""
                    loading="lazy"
                    draggable={false}
                  />
                )}
                <span className="mono">{String(i + 1).padStart(2, "0")}</span>
                <span className="truncate">{s?.name ?? fs.id}</span>
              </button>
            );
          })}
        </div>
        <div className="bd-lanes" ref={lanesRef} tabIndex={-1} aria-label="Audio" aria-busy={!loaded || undefined}>
          {lanes.length === 0 ? (
            <div className="bd-lane bd-lane--empty">
              {loaded && <span className="bd-dim">No audio. Add music or voice from the library, or upload a file.</span>}
            </div>
          ) : (
            lanes.map((lane, li) => (
              <div key={li} className="bd-lane">
                {lane.map((c) => (
                  <ClipBlock
                    key={c.id}
                    project={project}
                    clip={c}
                    total={total}
                    fps={film.fps}
                    frames={clipFrames(c)}
                    selected={c.id === clipSel}
                    disabled={!online}
                    onSelect={() => setClipSel(c.id === clipSel ? null : c.id)}
                    onMove={(start) => void updateClip(c, { start })}
                  />
                ))}
              </div>
            ))
          )}
        </div>
      </div>

      {selClip && (
        <div className="bd-clipbar" aria-label={`Clip ${selClip.name}`}>
          <Icon name="music" size={14} />
          <span className="bd-clipbar__name truncate">{selClip.name}</span>
          <span className="bd-dim">Start</span>
          <LocalNumber
            key={`s${selClip.id}`}
            value={selClip.start}
            min={0}
            max={total - 1}
            step={1}
            precision={0}
            unit="f"
            label="Clip start frame"
            onCommit={(v) => void updateClip(selClip, { start: Math.min(total - 1, Math.max(0, Math.round(v))) })}
          />
          <span className="mono bd-dim">{timecode(selClip.start, film.fps)}</span>
          <span className="bd-dim">Gain</span>
          <LocalNumber
            key={`g${selClip.id}`}
            value={selClip.gainDb}
            min={-60}
            max={24}
            step={0.5}
            precision={1}
            unit="dB"
            label="Clip gain in dB"
            onCommit={(v) => void updateClip(selClip, { gainDb: Math.round(v * 10) / 10 })}
          />
          <span className="bd-spacer" />
          <IconButton icon="trash" label="Remove clip" size="sm" onClick={() => void removeClip(selClip)} disabled={!online} />
          <IconButton icon="close" label="Deselect clip" size="sm" onClick={() => setClipSel(null)} />
        </div>
      )}
    </section>
  );
}

const AUDIO_EXT = /\.(wav|wave|mp3|ogg|oga|opus|m4a|aac|flac|aif|aiff|webm)$/i;

/** Whether a picked file is sound, by MIME type or extension (some platforms send none, or `application/ogg`). */
function isAudioFile(f: File): boolean {
  return f.type.startsWith("audio/") || AUDIO_EXT.test(f.name);
}

/**
 * NumberField with a local draft. A burst of arrow steps commits once (after a
 * short pause, or on blur / Enter); the draft follows `value` while unfocused.
 */
function LocalNumber(props: { value: number; min?: number; max?: number; step: number; precision: number; unit: string; label: string; onCommit: (v: number) => void }) {
  const [v, setV] = useState(props.value);
  const focused = useRef(false);
  useEffect(() => {
    if (!focused.current) setV(props.value);
  }, [props.value]);
  const burst = useCommitBurst((n: number) => {
    if (n !== props.value) props.onCommit(n);
  });
  return (
    <span
      className="bd-commit"
      onFocus={() => {
        focused.current = true;
      }}
      onBlur={() => {
        focused.current = false;
        burst.flush();
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") burst.flush();
      }}
    >
      <NumberField
        size="sm"
        value={v}
        min={props.min}
        max={props.max}
        step={props.step}
        precision={props.precision}
        unit={props.unit}
        aria-label={props.label}
        onChange={setV}
        onCommit={(n) => {
          setV(n);
          burst.push(n);
        }}
      />
    </span>
  );
}

/** Inline progress / result of the film export started here. */
function ExportState({ job, onCancel }: { job: ReturnType<typeof useJob>; onCancel: () => void }) {
  if (!job) return null;
  if (isLive(job)) {
    return (
      <span className="bd-export" role="status">
        <GridLoader size={12} label="Exporting film" />
        <span className="mono">{job.status === "queued" ? "queued" : percent(job.progress)}</span>
        <Button size="sm" variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
      </span>
    );
  }
  if (job.status === "done") {
    return (
      <span className="bd-export" role="status">
        <Icon name="check" size={14} />
        <Button size="sm" variant="ghost" onClick={() => navigate("renders", [job.id])}>
          View export
        </Button>
      </span>
    );
  }
  return (
    <span className="bd-export bd-export--err truncate" role="status" title={job.error ? `${job.error.message}${job.error.hint ? ` — ${job.error.hint}` : ""}` : job.status}>
      <Icon name="warning" size={14} />
      {job.status === "cancelled" ? "Cancelled" : job.error?.message ?? "Export failed"}
    </span>
  );
}

/** Waveform columns drawn per clip (the SVG stretches to the block). */
const CLIP_WAVE_COLS = 240;

/** A clip's waveform over the part of the audio its block covers (decoded once per asset, shared with the Studio timeline). */
function ClipWave({ project, clip, seconds }: { project: string; clip: Clip; seconds: number }) {
  const [buf, setBuf] = useState<AudioBuffer | null>(null);
  useEffect(() => {
    let on = true;
    decode(project, clip.asset).then(
      (b) => on && setBuf(b),
      () => on && setBuf(null),
    );
    return () => {
      on = false;
    };
  }, [project, clip.asset]);
  const path = useMemo(() => {
    if (!buf || seconds <= 0) return "";
    const from = clip.offsetMs / 1000;
    const ch = Array.from({ length: buf.numberOfChannels }, (_, i) => buf.getChannelData(i));
    return wavePath(peaks(ch, buf.sampleRate, from, from + seconds, CLIP_WAVE_COLS));
  }, [buf, clip.offsetMs, seconds]);
  if (!path) return null;
  return (
    <svg className="bd-clip__wave" viewBox={`0 0 ${CLIP_WAVE_COLS} 1`} preserveAspectRatio="none" aria-hidden="true">
      <path d={path} />
    </svg>
  );
}

/** An audio clip on a lane: drag (or ←/→, Shift = 1 s) to move its start. */
function ClipBlock({
  project,
  clip,
  total,
  fps,
  frames,
  selected,
  disabled,
  onSelect,
  onMove,
}: {
  project: string;
  clip: Clip;
  total: number;
  fps: number;
  frames: number | null;
  selected: boolean;
  disabled: boolean;
  onSelect: () => void;
  onMove: (start: number) => void;
}) {
  const [live, setLive] = useState<number | null>(null);
  const drag = useRef<{ x: number; start: number; width: number; moved: boolean } | null>(null);
  const nudge = useRef<{ value: number; timer: number } | null>(null);
  // A nudge still waiting when the block goes (a repack moved it to another lane) is committed, not lost.
  const latest = useRef({ start: clip.start, onMove });
  latest.current = { start: clip.start, onMove };
  useEffect(
    () => () => {
      const n = nudge.current;
      if (!n) return;
      window.clearTimeout(n.timer);
      nudge.current = null;
      if (n.value !== latest.current.start) latest.current.onMove(n.value);
    },
    [],
  );
  const start = live ?? clip.start;
  const len = frames ?? Math.max(1, total - start);
  // The latest start that leaves enough of the clip on the film to grab (its whole length when short).
  const maxStart = Math.max(0, total - Math.min(frames ?? Infinity, Math.max(1, Math.ceil(total / 10))));
  const left = (start / total) * 100;
  const width = Math.max(0.5, Math.min(100 - left, (len / total) * 100));

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (disabled || e.button !== 0) return;
    const lane = (e.currentTarget.parentElement as HTMLElement).getBoundingClientRect();
    drag.current = { x: e.clientX, start: clip.start, width: lane.width, moved: false };
    e.currentTarget.setPointerCapture(e.pointerId);
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d) return;
    const dx = e.clientX - d.x;
    if (!d.moved && Math.abs(dx) < 3) return;
    d.moved = true;
    const next = Math.max(0, Math.min(maxStart, Math.round(d.start + (dx / Math.max(1, d.width)) * total)));
    setLive(next);
  };
  const onPointerUp = () => {
    const d = drag.current;
    drag.current = null;
    if (!d) return;
    if (!d.moved) {
      onSelect();
      return;
    }
    const next = live;
    setLive(null);
    if (next != null && next !== clip.start) onMove(next);
  };
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      onSelect();
      return;
    }
    if (disabled || (e.key !== "ArrowLeft" && e.key !== "ArrowRight")) return;
    e.preventDefault();
    const step = (e.shiftKey ? Math.round(fps) : 1) * (e.key === "ArrowLeft" ? -1 : 1);
    const base = nudge.current?.value ?? clip.start;
    const value = Math.max(0, Math.min(Math.max(maxStart, Math.min(base, total - 1)), base + step));
    if (nudge.current) window.clearTimeout(nudge.current.timer);
    setLive(value);
    // Debounced: a burst of nudges is one update.
    nudge.current = {
      value,
      timer: window.setTimeout(() => {
        nudge.current = null;
        setLive(null);
        if (value !== clip.start) onMove(value);
      }, 350),
    };
  };

  return (
    <div
      className="bd-clip"
      data-clip={clip.id}
      role="button"
      tabIndex={0}
      aria-pressed={selected}
      aria-label={`${clip.name}, starts ${timecode(start, fps)}, gain ${clip.gainDb} dB. Arrow keys move it.`}
      data-selected={selected || undefined}
      data-open={frames == null || undefined}
      data-dragging={live != null || undefined}
      style={{ left: `${left}%`, width: `${width}%` }}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={() => {
        drag.current = null;
        setLive(null);
      }}
      onKeyDown={onKeyDown}
    >
      <ClipWave project={project} clip={clip} seconds={len / Math.max(1, fps)} />
      <span className="bd-clip__name truncate">{clip.name}</span>
      {clip.gainDb !== 0 && <span className="mono bd-clip__gain">{clip.gainDb > 0 ? "+" : ""}{clip.gainDb} dB</span>}
      {live != null && <span className="mono bd-clip__tc">{timecode(live, fps)}</span>}
    </div>
  );
}
