/**
 * Detail pane for the selected shot: action, dialogue, camera, notes, status
 * and duration. Each field commits once (`scene update`, one undo step) on
 * blur / Enter; while a field is being edited, live updates don't clobber it.
 * With several shots selected it sets status for all of them.
 */
import { useEffect, useRef, useState } from "react";
import type { SceneSummary } from "../../lib/api";
import { duration as secs, timecode } from "../../lib/format";
import { Button, Empty, Field, GridLoader, IconButton, NumberField, Segmented, TextArea, TextInput } from "../../ui";
import { Thumb } from "./ShotGrid";
import { asStatus, STATUS_LABEL, STATUSES, updateScene, useCommitBurst, useShotNotes, type ShotStatus } from "./model";

type TextKey = "action" | "dialogue" | "camera" | "notes";

const FIELDS: { key: TextKey; label: string; placeholder: string; multiline: boolean; hint?: string }[] = [
  { key: "action", label: "Action", placeholder: "What happens on screen", multiline: true },
  { key: "dialogue", label: "Dialogue", placeholder: "NAME: line", multiline: true, hint: "One line per speaker. Used for subtitles." },
  { key: "camera", label: "Camera", placeholder: "e.g. slow push in", multiline: false },
  { key: "notes", label: "Notes", placeholder: "Notes for you and your agents", multiline: true },
];

export function ShotDetail({
  project,
  shots,
  index,
  fps,
  onOpen,
  onClose,
}: {
  project: string;
  /** Selected shots (lead first). */
  shots: SceneSummary[];
  /** Film position of the lead shot (0-based). */
  index: number;
  fps: number;
  onOpen: (id: string) => void;
  onClose: () => void;
}) {
  if (shots.length > 1) return <MultiDetail project={project} shots={shots} fps={fps} onClose={onClose} />;
  const shot = shots[0];
  return <SingleDetail key={shot.id} project={project} shot={shot} index={index} fps={fps} onOpen={onOpen} onClose={onClose} />;
}

function SingleDetail({ project, shot, index, fps, onOpen, onClose }: { project: string; shot: SceneSummary; index: number; fps: number; onOpen: (id: string) => void; onClose: () => void }) {
  const { notes, duration, error } = useShotNotes(project, shot.id, shot.rev);
  const sceneFps = shot.fps ?? fps;
  const dur = duration ?? shot.duration ?? 0;
  const [frames, setFrames] = useState(dur);
  const durFocused = useRef(false);
  useEffect(() => {
    if (!durFocused.current) setFrames(dur);
  }, [dur]);
  // Arrow-key bursts become one `scene update`; a failed update reverts the field.
  const durBurst = useCommitBurst((n: number) => {
    if (n === dur) return;
    void updateScene(project, shot.id, { duration: n }).then((ok) => {
      if (!ok) setFrames(dur);
    });
  });

  const status = asStatus(notes?.status ?? shot.status);

  return (
    <section className="bd-detail" aria-label={`Shot ${index + 1} details`}>
      <header className="pane__head">
        <span className="pane__title truncate">
          <span className="mono bd-dim">{String(index + 1).padStart(2, "0")}</span> {shot.name}
        </span>
        <IconButton icon="close" label="Close details" size="sm" onClick={onClose} />
      </header>
      <div className="bd-detail__body">
        <button type="button" className="bd-detail__thumb" onClick={() => onOpen(shot.id)} aria-label={`Open ${shot.name} in Studio`} title="Open in Studio">
          <Thumb project={project} scene={shot} size={640} />
        </button>
        <div className="bd-detail__row">
          <Button size="sm" icon="studio" onClick={() => onOpen(shot.id)}>
            Open in Studio
          </Button>
          <span className="mono bd-dim">
            {shot.width && shot.height ? `${shot.width}×${shot.height} · ` : ""}
            {sceneFps} fps
          </span>
        </div>

        <Field label="Status">
          <Segmented
            size="sm"
            full
            label="Status"
            value={status}
            onChange={(v: ShotStatus) => void updateScene(project, shot.id, { "shot.status": v })}
            options={STATUSES.map((s) => ({ value: s, label: STATUS_LABEL[s] }))}
          />
        </Field>

        <Field label="Duration" hint={`${secs(frames, sceneFps)} · ${timecode(frames, sceneFps)}`}>
          <span
            className="bd-commit"
            onFocus={() => {
              durFocused.current = true;
            }}
            onBlur={() => {
              durFocused.current = false;
              durBurst.flush();
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") durBurst.flush();
            }}
          >
            <NumberField
              value={frames}
              min={1}
              step={1}
              precision={0}
              unit="f"
              aria-label="Duration in frames"
              onChange={(v) => setFrames(Math.max(1, Math.round(v)))}
              onCommit={(v) => durBurst.push(Math.max(1, Math.round(v)))}
            />
          </span>
        </Field>

        {error && <p className="bd-error">{error}</p>}
        {!notes && !error ? (
          <div className="bd-detail__loading">
            <GridLoader label="Loading shot notes" />
          </div>
        ) : (
          notes &&
          FIELDS.map((f) => (
            <NoteField key={f.key} field={f} value={notes[f.key]} onCommit={(v) => updateScene(project, shot.id, { [`shot.${f.key}`]: v })} />
          ))
        )}
      </div>
    </section>
  );
}

/** One text field with its own draft; commits once on blur (Enter for single-line, ⌘Enter for multi-line). */
function NoteField({ field, value, onCommit }: { field: (typeof FIELDS)[number]; value: string; onCommit: (v: string) => Promise<boolean> }) {
  const [draft, setDraft] = useState(value);
  const editing = useRef(false);
  // Set by Escape so the blur that follows reverts instead of committing.
  const cancelled = useRef(false);
  useEffect(() => {
    if (!editing.current) setDraft(value);
  }, [value]);
  const commit = () => {
    editing.current = false;
    if (cancelled.current) {
      cancelled.current = false;
      setDraft(value);
      return;
    }
    if (draft !== value) {
      void onCommit(draft).then((ok) => {
        if (!ok) setDraft(value);
      });
    }
  };
  const common = {
    value: draft,
    placeholder: field.placeholder,
    onFocus: () => {
      editing.current = true;
    },
    onBlur: commit,
  };
  return (
    <Field label={field.label} hint={field.hint}>
      {field.multiline ? (
        <TextArea
          {...common}
          autoResize
          maxRows={10}
          rows={2}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) (e.target as HTMLTextAreaElement).blur();
            if (e.key === "Escape") {
              cancelled.current = true;
              setDraft(value);
              (e.target as HTMLTextAreaElement).blur();
            }
          }}
        />
      ) : (
        <TextInput
          {...common}
          size="sm"
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") (e.target as HTMLInputElement).blur();
            if (e.key === "Escape") {
              cancelled.current = true;
              setDraft(value);
              (e.target as HTMLInputElement).blur();
            }
          }}
        />
      )}
    </Field>
  );
}

/** Several shots: totals and a status setter for all of them. */
function MultiDetail({ project, shots, fps, onClose }: { project: string; shots: SceneSummary[]; fps: number; onClose: () => void }) {
  const total = shots.reduce((n, s) => n + Math.round(((s.duration ?? 0) * fps) / Math.max(1, s.fps ?? fps)), 0);
  const statuses = new Set(shots.map((s) => asStatus(s.status)));
  const common = statuses.size === 1 ? [...statuses][0] : null;
  const [busy, setBusy] = useState(false);
  const setAll = async (v: ShotStatus) => {
    setBusy(true);
    for (const s of shots) if (asStatus(s.status) !== v) await updateScene(project, s.id, { "shot.status": v });
    setBusy(false);
  };
  return (
    <section className="bd-detail" aria-label={`${shots.length} shots selected`}>
      <header className="pane__head">
        <span className="pane__title">{shots.length} shots</span>
        <IconButton icon="close" label="Clear selection" size="sm" onClick={onClose} />
      </header>
      <div className="bd-detail__body">
        <dl className="bd-kv">
          <dt>Runtime</dt>
          <dd className="mono">
            {timecode(total, fps)} <span className="bd-dim">· {secs(total, fps)}</span>
          </dd>
        </dl>
        <Field label="Status" hint={common ? undefined : "Mixed. Pick one to set it on every selected shot."}>
          <Segmented
            size="sm"
            full
            label="Status for selected shots"
            value={(common ?? "") as ShotStatus}
            onChange={(v: ShotStatus) => void setAll(v)}
            options={STATUSES.map((s) => ({ value: s, label: STATUS_LABEL[s], disabled: busy }))}
          />
        </Field>
        <Empty size="sm" fill={false} title="Drag to reorder" description="Drag the selection, or press Alt with the arrow keys, to move these shots together." />
      </div>
    </section>
  );
}

