/**
 * Top-bar Export: a compact popover joined to its button. Pick what (current
 * frame, shot, whole film, frames, sprite sheet, SVG), format, size, frame
 * range, fps, loop; Export queues an `export` job as the person and
 * toasts a link to Renders. Video formats are disabled with a hint when the
 * server reports no ffmpeg. ⌘⇧E toggles it.
 */
import { useState } from "react";
import { plural } from "../lib/format";
import { useHotkeys } from "../lib/hotkeys";
import { useServer } from "../lib/store";
import { Button, Field, NumberField, Popover, Segmented, Select, Toggle } from "../ui";
import { startExport } from "../areas/Renders/jobs";
import "../areas/Renders/exportMenu.css";

type What = "frame" | "shot" | "film" | "frames" | "sprite" | "svg";
type Format = "png" | "jpeg" | "webp" | "gif" | "apng" | "mp4" | "webm";

const FORMATS: Record<What, Format[]> = {
  frame: ["png", "jpeg", "webp"],
  shot: ["mp4", "webm", "gif", "apng"],
  film: ["mp4", "webm", "gif"],
  frames: ["png", "jpeg", "webp"],
  sprite: ["png"],
  svg: [],
};

const WHAT_LABEL: Record<What, string> = {
  frame: "Current frame",
  shot: "Shot",
  film: "Whole film",
  frames: "Frames",
  sprite: "Sprite sheet",
  svg: "SVG",
};

const VIDEO = new Set<Format>(["mp4", "webm"]);
const SIZES = ["scene", "2x", "3840", "1920", "1280", "768", "512", "256", "custom"] as const;
type SizeKey = (typeof SIZES)[number];

/** The size field's hint: the pixel size when it is known, else what the choice means. */
function sizeHint(size: SizeKey, scene: { width?: number; height?: number } | null | undefined): string | undefined {
  const w = scene?.width;
  const h = scene?.height;
  if (size === "scene") return w && h ? `${w}×${h}` : undefined;
  if (size === "2x") return w && h ? `${w * 2}×${h * 2}` : "Twice the natural size";
  return "Longest edge";
}

interface Settings {
  what: What;
  format: Record<What, Format>;
  size: SizeKey;
  custom: number;
  allFrames: boolean;
  from: number;
  to: number;
  fps: number | null;
  loop: boolean;
  columns: number;
}

// Last-used settings for this session (the popover remounts its body each open).
let last: Settings = {
  what: "frame",
  format: { frame: "png", shot: "mp4", film: "mp4", frames: "png", sprite: "png", svg: "png" },
  size: "scene",
  custom: 1080,
  allFrames: true,
  from: 0,
  to: 0,
  fps: null,
  loop: true,
  columns: 8,
};

/** Top-bar Export button + popover. */
export function ExportMenu() {
  const project = useServer((s) => s.focus.project);
  const online = useServer((s) => s.status === "online");
  const [open, setOpen] = useState(false);
  useHotkeys({ "mod+shift+e": () => setOpen((v) => (project && online ? !v : false)) });
  return (
    <Popover
      label="Export"
      placement="bottom-end"
      open={open}
      onOpenChange={setOpen}
      padded={false}
      trigger={
        <Button variant="secondary" size="sm" icon="export" disabled={!project || !online} aria-keyshortcuts="Meta+Shift+E">
          Export
        </Button>
      }
    >
      {(close) => <ExportForm onDone={close} />}
    </Popover>
  );
}

function ExportForm({ onDone }: { onDone: () => void }) {
  const project = useServer((s) => s.focus.project);
  const sceneId = useServer((s) => s.focus.scene);
  const frameNow = useServer((s) => s.focus.frame);
  const scene = useServer((s) => (s.scenesFor === s.focus.project ? s.scenes.find((x) => x.id === s.focus.scene) ?? null : null));
  const shotCount = useServer((s) => s.scenes.filter((x) => x.kind === "shot").length);
  const projFps = useServer((s) => s.projects.find((p) => p.id === s.focus.project)?.fps ?? 24);
  const ffmpeg = useServer((s) => s.ffmpeg.available);
  const [st, setSt] = useState<Settings>(last);
  const [busy, setBusy] = useState(false);
  const [frame, setFrameNo] = useState(frameNow);

  const isShot = scene?.kind === "shot";
  const length = Math.max(1, scene?.duration ?? 1);
  const sceneFps = scene?.fps ?? projFps;

  const available = (w: What): string | null => {
    if (w === "film") return shotCount > 0 ? null : "No shots in this project yet";
    if (!sceneId) return "Open a scene first";
    if ((w === "shot" || w === "frames" || w === "sprite") && !isShot) return "Needs a shot (a timed scene)";
    return null;
  };
  // Fall back to something possible when the scene changed under us.
  const what: What = available(st.what) ? (["frame", "film", "svg"] as What[]).find((w) => !available(w)) ?? st.what : st.what;
  const formats = FORMATS[what];
  let format = st.format[what];
  if (!formats.includes(format) || (VIDEO.has(format) && !ffmpeg)) format = formats.find((f) => !VIDEO.has(f) || ffmpeg) ?? formats[0];

  const update = (patch: Partial<Settings>) =>
    setSt((s) => {
      const next = { ...s, ...patch };
      last = next;
      return next;
    });
  const setFormat = (f: Format) => update({ format: { ...st.format, [what]: f } });

  const usesRange = what === "shot" || what === "frames" || what === "sprite";
  const usesFps = what === "shot";
  const usesLoop = what === "shot" && (format === "gif" || format === "apng");
  const usesSize = what !== "svg";
  const from = Math.min(Math.max(0, st.from), length - 1);
  const to = Math.min(Math.max(from, st.allFrames ? length - 1 : st.to || length - 1), length - 1);
  const fps = st.fps ?? sceneFps;
  const sizePx = st.size === "scene" || st.size === "2x" ? null : st.size === "custom" ? Math.max(16, Math.min(8192, Math.round(st.custom))) : Number(st.size);

  const blocked = available(what) ?? (VIDEO.has(format) && !ffmpeg ? "Video needs ffmpeg" : null);

  const build = (): { args: Record<string, unknown>; label: string } => {
    const base: Record<string, unknown> = { project };
    const name = what === "film" ? "Film" : scene?.name ?? sceneId ?? "Scene";
    if (what !== "film") base.scene = sceneId;
    if (usesSize && sizePx) base.size = sizePx;
    else if (usesSize && st.size === "2x") base.scale = 2;
    if (usesRange && !st.allFrames) base.range = [from, to];
    switch (what) {
      case "frame":
        return { args: { ...base, kind: "image", format, frame: isShot ? frame : 0 }, label: isShot ? `${name} · frame ${frame} · ${format.toUpperCase()}` : `${name} · ${format.toUpperCase()}` };
      case "svg":
        return { args: { ...base, kind: "svg", frame: isShot ? frame : 0 }, label: `${name} · SVG` };
      case "shot": {
        const kind = format === "gif" ? "gif" : format === "apng" ? "apng" : "video";
        const extra: Record<string, unknown> = { fps };
        if (kind === "video") extra.format = format;
        else extra.loop = st.loop;
        return { args: { ...base, kind, ...extra }, label: `${name} · ${format.toUpperCase()}` };
      }
      case "film":
        return { args: { ...base, kind: "film", format }, label: `Film · ${format.toUpperCase()}` };
      case "frames":
        return { args: { ...base, kind: "frames", format }, label: `${name} · frames · ${format.toUpperCase()}` };
      case "sprite":
        return { args: { ...base, kind: "sprite_sheet", columns: Math.max(1, Math.round(st.columns)) }, label: `${name} · sprite sheet` };
    }
  };

  const run = async () => {
    if (blocked || busy || !project) return;
    const { args, label } = build();
    setBusy(true);
    const id = await startExport(args, label);
    setBusy(false);
    if (id) onDone();
  };

  // A still has one picture: "Image", and no frame to pick.
  const whatOptions = (Object.keys(WHAT_LABEL) as What[]).map((w) => ({
    value: w,
    label: w === "frame" && !isShot ? "Image" : WHAT_LABEL[w],
    hint: available(w) ?? (w === "frame" && isShot ? `f${frameNow}` : w === "film" ? plural(shotCount, "shot") : undefined),
    disabled: !!available(w),
  }));

  return (
    <form
      className="xm"
      aria-label="Export"
      onSubmit={(e) => {
        e.preventDefault();
        void run();
      }}
    >
      <div className="xm__body">
        <Field label="What" inline>
          <Select size="sm" aria-label="What to export" value={what} onChange={(w: What) => update({ what: w })} options={whatOptions} />
        </Field>

        {formats.length > 1 && (
          <Field label="Format" inline hint={formats.some((f) => VIDEO.has(f)) && !ffmpeg ? "MP4 and WebM need ffmpeg. Set its path in Settings → Rendering." : undefined}>
            <Segmented
              size="sm"
              full
              label="Format"
              value={format}
              onChange={setFormat}
              options={formats.map((f) => ({
                value: f,
                label: f.toUpperCase(),
                disabled: VIDEO.has(f) && !ffmpeg,
                title: VIDEO.has(f) && !ffmpeg ? "Needs ffmpeg" : undefined,
              }))}
            />
          </Field>
        )}

        {(what === "frame" || what === "svg") && isShot && (
          <Field label="Frame" inline>
            <NumberField size="sm" value={frame} min={0} max={length - 1} step={1} precision={0} onChange={(v) => setFrameNo(Math.round(v))} aria-label="Frame" />
          </Field>
        )}

        {usesSize && (
          <Field label="Size" inline hint={sizeHint(st.size, what === "film" ? null : scene)}>
            <div className="xm__row">
              <Select
                size="sm"
                aria-label="Size"
                value={st.size}
                onChange={(v: SizeKey) => update({ size: v })}
                options={SIZES.map((s) => ({ value: s, label: s === "scene" ? "Scene size" : s === "2x" ? "2× scene size" : s === "custom" ? "Custom" : `${s} px` }))}
              />
              {st.size === "custom" && (
                <NumberField size="sm" value={st.custom} min={16} max={8192} step={16} precision={0} unit="px" onChange={(v) => update({ custom: v })} aria-label="Longest edge in pixels" />
              )}
            </div>
          </Field>
        )}

        {usesRange && (
          <Field label="Frames" inline hint={st.allFrames ? `0–${length - 1}` : plural(to - from + 1, "frame")}>
            <div className="xm__row">
              <Toggle checked={st.allFrames} onChange={(v) => update({ allFrames: v, from: 0, to: length - 1 })} label="All" />
              {!st.allFrames && (
                <>
                  <NumberField size="sm" value={from} min={0} max={length - 1} step={1} precision={0} onChange={(v) => update({ from: Math.round(v) })} aria-label="First frame" />
                  <span className="xm__dash">–</span>
                  <NumberField size="sm" value={to} min={from} max={length - 1} step={1} precision={0} onChange={(v) => update({ to: Math.round(v) })} aria-label="Last frame" />
                </>
              )}
            </div>
          </Field>
        )}

        {usesFps && (
          <Field label="FPS" inline>
            <div className="xm__row">
              <NumberField size="sm" value={fps} min={1} max={60} step={1} precision={0} onChange={(v) => update({ fps: Math.round(v) })} aria-label="Frames per second" />
              {usesLoop && <Toggle checked={st.loop} onChange={(v) => update({ loop: v })} label="Loop" />}
            </div>
          </Field>
        )}

        {what === "sprite" && (
          <Field label="Columns" inline>
            <NumberField size="sm" value={st.columns} min={1} max={64} step={1} precision={0} onChange={(v) => update({ columns: v })} aria-label="Columns" />
          </Field>
        )}
      </div>
      <footer className="xm__foot">
        <span className="xm__note" role={blocked ? "status" : undefined}>
          {blocked ?? (what === "film" ? `${plural(shotCount, "shot")}${ffmpeg ? " + audio" : ""}` : "Saved to exports/")}
        </span>
        <Button type="submit" size="sm" variant="primary" icon="export" loading={busy} disabled={!!blocked}>
          Export
        </Button>
      </footer>
    </form>
  );
}
