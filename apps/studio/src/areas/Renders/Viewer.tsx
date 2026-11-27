/** Inline viewer for one export output: image / GIF / APNG / SVG, video, audio, frame folders. */
import { useEffect, useState } from "react";
import { fileUrl, reveal, ToolError } from "../../lib/api";
import { bytes, num, relativeTime, size } from "../../lib/format";
import { copyText } from "../../lib/platform";
import { toast } from "../../lib/store";
import { Badge, Button, IconButton, Slider } from "../../ui";
import { Icon } from "../../icons";
import { baseName, extOf, framePaths, mediaKind, type JobRow } from "./jobs";

/** Reveal a path in Finder / Explorer with a toast on failure. */
export async function revealPath(path: string): Promise<void> {
  try {
    await reveal(path);
  } catch (err) {
    toast(err instanceof ToolError ? err.message : "Could not reveal the file", { tone: "danger" });
  }
}

/** Copy a path with a confirmation toast. */
export async function copyPath(path: string): Promise<void> {
  const ok = await copyText(path);
  toast(ok ? "Path copied" : "Copy failed", { tone: ok ? "ok" : "danger", duration: 1800 });
}

/** The media element for an output (shared with gallery previews). */
export function Media({ job, big = false, frame = 0 }: { job: JobRow; big?: boolean; frame?: number }) {
  const o = job.output;
  const [broken, setBroken] = useState(false);
  useEffect(() => setBroken(false), [o?.path, frame]);
  if (!o || !o.path) return <div className="rd-media rd-media--none"><Icon name="renders" size={20} /></div>;
  const kind = mediaKind(o);
  const url = fileUrl(o.path);
  if (broken) {
    return (
      <div className="rd-media rd-media--none" role="img" aria-label="Preview unavailable">
        <Icon name="warning" size={18} />
        {big && <span>Preview unavailable. The file may have moved.</span>}
      </div>
    );
  }
  switch (kind) {
    case "image":
    case "svg":
      return (
        <div className="rd-media rd-media--checker">
          <img src={url} alt={baseName(o.path)} loading="lazy" decoding="async" onError={() => setBroken(true)} draggable={false} />
        </div>
      );
    case "video":
      return (
        <div className="rd-media rd-media--dark">
          {big ? (
            <video key={url} src={url} controls loop playsInline preload="metadata" onError={() => setBroken(true)} aria-label={baseName(o.path)} />
          ) : (
            <video src={`${url}#t=0.1`} muted playsInline preload="metadata" onError={() => setBroken(true)} aria-hidden tabIndex={-1} />
          )}
          {!big && (
            <span className="rd-media__play">
              <Icon name="play" size={14} />
            </span>
          )}
        </div>
      );
    case "audio":
      return (
        <div className="rd-media rd-media--audio">
          <Icon name="music" size={big ? 28 : 20} />
          {big && <audio key={url} src={url} controls preload="metadata" onError={() => setBroken(true)} aria-label={baseName(o.path)} />}
        </div>
      );
    case "folder": {
      const frames = framePaths(o);
      const pick = frames[Math.min(frames.length - 1, Math.max(0, frame))];
      if (!pick) return <div className="rd-media rd-media--none"><Icon name="folder" size={20} /></div>;
      return (
        <div className="rd-media rd-media--checker">
          <img src={fileUrl(pick)} alt={baseName(pick)} loading="lazy" decoding="async" onError={() => setBroken(true)} draggable={false} />
        </div>
      );
    }
    default:
      return (
        <div className="rd-media rd-media--none">
          <Icon name="download" size={20} />
          {big && <span className="mono">.{extOf(o.path) || "file"}</span>}
        </div>
      );
  }
}

/** Format label: "MP4", "Frames", "GIF". */
export function formatLabel(job: JobRow): string {
  const o = job.output;
  if (!o?.path) return job.kind.toUpperCase();
  if (mediaKind(o) === "folder") return "Frames";
  return (extOf(o.path) || job.kind).toUpperCase();
}

/** Viewer pane for the selected output. */
export function Viewer({ job, onClose, onStep }: { job: JobRow; onClose: () => void; onStep: (d: -1 | 1) => void }) {
  const o = job.output;
  const frames = o ? framePaths(o) : [];
  const [frame, setFrame] = useState(0);
  useEffect(() => setFrame(0), [job.id]);
  const path = o?.path ?? null;

  return (
    <section className="rd-viewer" aria-label={`Output ${path ? baseName(path) : job.title}`}>
      <header className="pane__head">
        <span className="pane__title truncate" title={path ?? job.title}>
          {path ? baseName(path) : job.title}
        </span>
        <IconButton icon="chevron-left" label="Previous output" shortcut="[" size="sm" onClick={() => onStep(-1)} />
        <IconButton icon="chevron-right" label="Next output" shortcut="]" size="sm" onClick={() => onStep(1)} />
        <IconButton icon="close" label="Close viewer" shortcut="escape" size="sm" onClick={onClose} />
      </header>
      <div className="rd-viewer__stage">
        <Media job={job} big frame={frame} />
      </div>
      {frames.length > 1 && (
        <div className="rd-viewer__scrub">
          <Slider
            value={frame}
            min={0}
            max={frames.length - 1}
            step={1}
            onChange={(v) => setFrame(Math.round(v))}
            aria-label="Frame"
            valueText={(v) => `Frame ${Math.round(v) + 1} of ${frames.length}`}
          />
          <span className="mono rd-dim">
            {frame + 1}/{frames.length}
          </span>
        </div>
      )}
      <div className="rd-viewer__meta">
        <dl className="rd-kv">
          <dt>Format</dt>
          <dd>
            <Badge mono>{formatLabel(job)}</Badge>
            <span className="rd-dim">{job.title}</span>
          </dd>
          {o?.width != null && o.height != null && (
            <>
              <dt>Size</dt>
              <dd className="mono">{size(o.width, o.height)}</dd>
            </>
          )}
          {o?.frames != null && o.frames > 1 && (
            <>
              <dt>Frames</dt>
              <dd className="mono">
                {o.frames}
                {o.durationS != null && <span className="rd-dim"> · {num(o.durationS, 2)} s</span>}
              </dd>
            </>
          )}
          {o?.bytes != null && (
            <>
              <dt>File</dt>
              <dd className="mono">{bytes(o.bytes)}</dd>
            </>
          )}
          {job.finished != null && (
            <>
              <dt>Finished</dt>
              <dd>{relativeTime(job.finished)}</dd>
            </>
          )}
          {path && (
            <>
              <dt>Path</dt>
              <dd className="mono selectable rd-path" title={path}>
                {path}
              </dd>
            </>
          )}
        </dl>
        {o && o.warnings.length > 0 && (
          <ul className="rd-warnings" aria-label="Warnings">
            {o.warnings.map((w, i) => (
              <li key={i}>
                <Icon name="warning" size={12} />
                {w}
              </li>
            ))}
          </ul>
        )}
        {path && (
          <div className="rd-viewer__actions">
            <Button size="sm" icon="folder" onClick={() => void revealPath(path)}>
              Reveal
            </Button>
            <Button size="sm" variant="ghost" icon="copy" onClick={() => void copyPath(path)}>
              Copy path
            </Button>
          </div>
        )}
      </div>
    </section>
  );
}
