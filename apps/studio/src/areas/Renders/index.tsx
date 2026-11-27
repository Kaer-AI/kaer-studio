/**
 * Renders: export jobs with live progress, cancel and errors (hint + at), and
 * a gallery of outputs with an inline viewer (images, GIF/APNG, SVG,
 * MP4/WebM, audio, frame folders), reveal in Finder and copy path.
 *
 * Route: `#/renders/<job id>` selects an output (the Export menu's toast links here).
 */
import { useEffect, useMemo } from "react";
import { bytes, percent, relativeTime } from "../../lib/format";
import { useHotkeys } from "../../lib/hotkeys";
import { navigate, useRoute } from "../../lib/router";
import { useServer } from "../../lib/store";
import { Badge, Button, Empty, GridLoader, IconButton, ScrollArea, SplitView, hasOpenLayer } from "../../ui";
import { Icon } from "../../icons";
import { baseName, cancelJob, isLive, refreshJobs, useJobs, type JobRow } from "./jobs";
import { copyPath, formatLabel, Media, revealPath, Viewer } from "./Viewer";
import "./renders.css";

const TONE: Record<string, "accent" | "ok" | "danger" | "neutral" | "warn"> = {
  running: "accent",
  queued: "neutral",
  done: "ok",
  failed: "danger",
  cancelled: "neutral",
};

/** Renders area. */
export default function Renders() {
  const { rows, loaded, error } = useJobs();
  const online = useServer((s) => s.status === "online");
  const route = useRoute();
  const selectedId = route.path[0] ?? null;

  useEffect(() => {
    if (online) void refreshJobs();
  }, [online]);

  const live = rows.filter(isLive);
  const problems = rows.filter((r) => r.status === "failed" || r.status === "cancelled");
  const outputs = useMemo(() => rows.filter((r) => r.status === "done" && r.output?.path), [rows]);
  const selected = selectedId ? outputs.find((r) => r.id === selectedId) ?? null : null;

  const select = (id: string | null) => navigate("renders", id ? [id] : []);
  const step = (d: -1 | 1) => {
    if (!outputs.length) return;
    const i = selected ? outputs.findIndex((r) => r.id === selected.id) : -1;
    const next = outputs[(i + d + outputs.length) % outputs.length];
    select(next.id);
  };

  useHotkeys(
    {
      escape: () => (hasOpenLayer() ? false : select(null)),
      "[": () => step(-1),
      "]": () => step(1),
    },
    { enabled: !!selected },
  );

  if (rows.length === 0) {
    if (!loaded && online) {
      return (
        <div className="rd-center">
          <GridLoader label="Loading renders" />
        </div>
      );
    }
    return (
      <Empty
        icon="renders"
        title="Nothing rendered yet"
        description={
          error && online
            ? error
            : "Exports from you and your agents show up here with live progress, then wait for you to play, reveal or copy."
        }
        action={online ? { label: "Refresh", icon: "refresh", variant: "secondary", onClick: () => void refreshJobs() } : undefined}
      />
    );
  }

  const list = (
    <ScrollArea className="rd-scroll" aria-label="Renders">
      <div className="rd-page">
        <header className="rd-head">
          <h1 className="rd-title">Renders</h1>
          <span className="rd-dim mono">
            {outputs.length} output{outputs.length === 1 ? "" : "s"}
            {live.length > 0 && ` · ${live.length} running`}
          </span>
          <span className="rd-spacer" />
          <IconButton icon="refresh" label="Refresh" size="sm" onClick={() => void refreshJobs()} disabled={!online} />
        </header>

        {live.length > 0 && (
          <section className="rd-section" aria-label="In progress">
            <h2 className="rd-section__title">In progress</h2>
            <ul className="rd-jobs">
              {live.map((j) => (
                <JobLine key={j.id} job={j} />
              ))}
            </ul>
          </section>
        )}

        {problems.length > 0 && (
          <section className="rd-section" aria-label="Failed and cancelled">
            <h2 className="rd-section__title">Failed and cancelled</h2>
            <ul className="rd-jobs">
              {problems.slice(0, 20).map((j) => (
                <JobLine key={j.id} job={j} />
              ))}
            </ul>
          </section>
        )}

        <section className="rd-section" aria-label="Outputs">
          <h2 className="rd-section__title">Outputs</h2>
          {outputs.length === 0 ? (
            <p className="rd-dim rd-note">Finished exports appear here.</p>
          ) : (
            <ul className="rd-gallery">
              {outputs.map((j) => (
                <li key={j.id}>
                  <OutputCard job={j} selected={j.id === selected?.id} onSelect={() => select(j.id === selected?.id ? null : j.id)} />
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>
    </ScrollArea>
  );

  return (
    <SplitView
      id="renders.viewer"
      side="end"
      defaultSize={420}
      min={300}
      max={900}
      collapsed={!selected}
      label="Resize viewer"
      paneClassName="rd-viewer-pane"
      pane={selected ? <Viewer job={selected} onClose={() => select(null)} onStep={step} /> : null}
    >
      {list}
    </SplitView>
  );
}

/** One job row: status, progress, cancel, or the error with its hint. */
function JobLine({ job }: { job: JobRow }) {
  const running = job.status === "running";
  const live = isLive(job);
  return (
    <li className="rd-job" data-status={job.status}>
      <span className="rd-job__lead" aria-hidden>
        {running ? <GridLoader size={12} /> : <Icon name={job.status === "failed" ? "warning" : job.status === "queued" ? "history" : "close"} size={14} />}
      </span>
      <div className="rd-job__body">
        <div className="rd-job__line">
          <span className="rd-job__title truncate">{job.title}</span>
          <Badge tone={TONE[job.status] ?? "neutral"}>{job.status}</Badge>
          {running && <span className="mono rd-dim">{percent(job.progress)}</span>}
        </div>
        {live && (
          <div className="rd-bar" role="progressbar" aria-label={`${job.title} progress`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(job.progress * 100)}>
            <span style={{ width: `${Math.round(job.progress * 1000) / 10}%` }} />
          </div>
        )}
        {job.error ? (
          <p className="rd-error">
            {job.error.at && <span className="mono">at {job.error.at}: </span>}
            {job.error.message}
            {job.error.hint && <span className="rd-hint"> — {job.error.hint}</span>}
          </p>
        ) : (
          job.message && <p className="rd-dim rd-job__msg truncate">{job.message}</p>
        )}
      </div>
      {live && (
        <Button size="sm" variant="ghost" onClick={() => void cancelJob(job.id)} disabled={job.message === "cancelling"}>
          Cancel
        </Button>
      )}
    </li>
  );
}

/** Gallery card for a finished output. */
function OutputCard({ job, selected, onSelect }: { job: JobRow; selected: boolean; onSelect: () => void }) {
  const o = job.output;
  const path = o?.path ?? "";
  return (
    <div className="rd-card" data-selected={selected || undefined}>
      <button type="button" className="rd-card__hit" onClick={onSelect} aria-pressed={selected} aria-label={`Open ${baseName(path)}`}>
        <Media job={job} />
      </button>
      <div className="rd-card__meta">
        <div className="rd-card__name truncate" title={path}>
          {baseName(path)}
        </div>
        <div className="rd-card__sub">
          <Badge mono>{formatLabel(job)}</Badge>
          <span className="mono rd-dim">
            {o?.bytes != null ? bytes(o.bytes) : ""}
            {job.finished != null ? ` · ${relativeTime(job.finished)}` : ""}
          </span>
        </div>
      </div>
      <div className="rd-card__tools">
        <IconButton icon="folder" label="Reveal in Finder" size="sm" onClick={() => void revealPath(path)} />
        <IconButton icon="copy" label="Copy path" size="sm" onClick={() => void copyPath(path)} />
      </div>
    </div>
  );
}
