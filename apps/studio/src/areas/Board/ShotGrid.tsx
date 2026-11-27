/**
 * Storyboard grid: 16:9 shot cards in film order. Click selects (Shift range,
 * ⌘/Ctrl toggle), double-click / Enter opens in Studio, drag (or Alt+arrows)
 * reorders, arrows move the focus, ⌘A selects all.
 */
import { useRef, useState, type DragEvent, type KeyboardEvent, type MouseEvent } from "react";
import { thumbUrl, type SceneSummary } from "../../lib/api";
import { timecode } from "../../lib/format";
import { Icon } from "../../icons";
import { Dot } from "../../ui";
import { asStatus, moveIds, posterFrame, STATUS_LABEL, STATUS_TONE } from "./model";

const DRAG_MIME = "application/x-kaer-shots";

export type SelectMode = "replace" | "toggle" | "range";

export interface ShotGridProps {
  project: string;
  shots: SceneSummary[];
  fps: number;
  selected: ReadonlySet<string>;
  lead: string | null;
  onSelect: (id: string, mode: SelectMode) => void;
  onSelectAll: () => void;
  onOpen: (id: string) => void;
  onReorder: (order: string[]) => void;
  disabled?: boolean;
}

/** How many cards fit per row (from layout), for ↑/↓. */
function columnsOf(el: HTMLElement | null): number {
  if (!el) return 1;
  const cards = el.querySelectorAll<HTMLElement>("[data-shot]");
  if (cards.length < 2) return 1;
  const top = cards[0].offsetTop;
  let n = 0;
  for (const c of Array.from(cards)) {
    if (c.offsetTop !== top) break;
    n += 1;
  }
  return Math.max(1, n);
}

export function ShotGrid({ project, shots, fps, selected, lead, onSelect, onSelectAll, onOpen, onReorder, disabled }: ShotGridProps) {
  const root = useRef<HTMLDivElement | null>(null);
  const [drop, setDrop] = useState<number | null>(null);
  const [dragging, setDragging] = useState<string[] | null>(null);
  const ids = shots.map((s) => s.id);
  const focusIndex = Math.max(0, lead ? ids.indexOf(lead) : 0);

  const focusCard = (i: number) => {
    const el = root.current?.querySelectorAll<HTMLElement>("[data-shot]")[i];
    el?.focus();
  };

  const moveFocus = (to: number, e: KeyboardEvent) => {
    const i = Math.max(0, Math.min(ids.length - 1, to));
    onSelect(ids[i], e.shiftKey ? "range" : "replace");
    requestAnimationFrame(() => focusCard(i));
  };

  const nudge = (delta: number) => {
    const moving = ids.filter((id) => selected.has(id));
    if (!moving.length || disabled) return;
    const first = ids.indexOf(moving[0]);
    const last = ids.indexOf(moving[moving.length - 1]);
    const before = delta < 0 ? Math.max(0, first + delta) : Math.min(ids.length, last + 1 + delta);
    const next = moveIds(ids, moving, before);
    if (next.join() !== ids.join()) onReorder(next);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (!ids.length) return;
    const cols = columnsOf(root.current);
    const i = focusIndex;
    const step: Record<string, number> = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -cols, ArrowDown: cols };
    if (e.key in step) {
      e.preventDefault();
      if (e.altKey) nudge(step[e.key]);
      else moveFocus(i + step[e.key], e);
    } else if (e.key === "Home") {
      e.preventDefault();
      moveFocus(0, e);
    } else if (e.key === "End") {
      e.preventDefault();
      moveFocus(ids.length - 1, e);
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (lead) onOpen(lead);
    } else if (e.key === " ") {
      e.preventDefault();
      if (lead) onSelect(lead, "toggle");
    } else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "a") {
      e.preventDefault();
      onSelectAll();
    }
  };

  const onCardClick = (e: MouseEvent, id: string) => {
    onSelect(id, e.shiftKey ? "range" : e.metaKey || e.ctrlKey ? "toggle" : "replace");
  };

  /* drag to reorder */
  const onDragStart = (e: DragEvent, id: string) => {
    if (disabled) {
      e.preventDefault();
      return;
    }
    const moving = selected.has(id) ? ids.filter((x) => selected.has(x)) : [id];
    if (!selected.has(id)) onSelect(id, "replace");
    setDragging(moving);
    e.dataTransfer.effectAllowed = "move";
    e.dataTransfer.setData(DRAG_MIME, JSON.stringify(moving));
    e.dataTransfer.setData("text/plain", moving.join(","));
  };
  const dropIndexAt = (e: DragEvent, i: number) => {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    return e.clientX < r.left + r.width / 2 ? i : i + 1;
  };
  const onDragOver = (e: DragEvent, i: number) => {
    if (!dragging) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "move";
    const at = dropIndexAt(e, i);
    if (at !== drop) setDrop(at);
  };
  const onDrop = (e: DragEvent, i: number) => {
    if (!dragging) return;
    e.preventDefault();
    const at = dropIndexAt(e, i);
    const next = moveIds(ids, dragging, at);
    setDrop(null);
    setDragging(null);
    if (next.join() !== ids.join()) onReorder(next);
  };
  const onDragEnd = () => {
    setDrop(null);
    setDragging(null);
  };

  return (
    <div
      ref={root}
      className="bd-grid"
      role="listbox"
      aria-label="Shots"
      aria-multiselectable
      aria-orientation="horizontal"
      onKeyDown={onKeyDown}
    >
      {shots.map((s, i) => {
        const status = asStatus(s.status);
        const isSel = selected.has(s.id);
        return (
          <div
            key={s.id}
            data-shot={s.id}
            role="option"
            aria-selected={isSel}
            tabIndex={i === focusIndex ? 0 : -1}
            className="bd-card"
            data-selected={isSel || undefined}
            data-lead={s.id === lead || undefined}
            data-dragging={dragging?.includes(s.id) || undefined}
            data-drop={drop === i ? "before" : drop === i + 1 && i === shots.length - 1 ? "after" : undefined}
            draggable={!disabled}
            onClick={(e) => onCardClick(e, s.id)}
            onDoubleClick={() => onOpen(s.id)}
            onDragStart={(e) => onDragStart(e, s.id)}
            onDragOver={(e) => onDragOver(e, i)}
            onDrop={(e) => onDrop(e, i)}
            onDragEnd={onDragEnd}
            aria-label={`Shot ${i + 1}, ${s.name}, ${STATUS_LABEL[status]}`}
          >
            <div className="bd-card__thumb">
              <Thumb project={project} scene={s} />
              <span className="bd-card__num mono">{String(i + 1).padStart(2, "0")}</span>
            </div>
            <div className="bd-card__meta">
              <Dot tone={STATUS_TONE[status]} label={STATUS_LABEL[status]} />
              <span className="bd-card__title truncate">{s.name}</span>
              <span className="bd-card__dur mono">{timecode(s.duration ?? 0, s.fps ?? fps)}</span>
            </div>
          </div>
        );
      })}
    </div>
  );
}

/** Scene thumbnail (cache-busted by rev) with a quiet fallback. */
export function Thumb({ project, scene, size = 320 }: { project: string; scene: SceneSummary; size?: number }) {
  const [failed, setFailed] = useState<number | undefined | null>(null);
  const src = thumbUrl({ project, scene: scene.id, size, frame: posterFrame(scene), rev: scene.rev });
  if (failed === (scene.rev ?? -1)) {
    return (
      <span className="bd-thumb bd-thumb--none" aria-hidden>
        <Icon name={scene.kind === "shot" ? "film" : "image"} size={18} />
      </span>
    );
  }
  return <img className="bd-thumb" src={src} alt="" loading="lazy" decoding="async" draggable={false} onError={() => setFailed(scene.rev ?? -1)} />;
}
