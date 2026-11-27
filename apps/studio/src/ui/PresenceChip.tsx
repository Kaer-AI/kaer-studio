import type { CSSProperties } from "react";
import { initials } from "../lib/agents";
import { cx } from "../lib/cx";
import { GridLoader } from "./GridLoader";
import { Tooltip } from "./Tooltip";

/** Props for {@link PresenceChip}. */
export interface PresenceChipProps {
  name: string;
  /** Agent colour (lib/agents). */
  color: string;
  /** Working right now: shows the grid loader in the agent colour. */
  active?: boolean;
  /** Session state; idle/joined render a hollow avatar. */
  state?: "joined" | "active" | "idle" | "left";
  /** What it is doing ("painting sky on shot-02"); shown in the tooltip. */
  activity?: string;
  /** Avatar only (name in the tooltip). */
  compact?: boolean;
  onClick?: () => void;
  className?: string;
}

/** Agent presence: colour avatar + name + grid loader while active. */
export function PresenceChip({ name, color, active, state, activity, compact, onClick, className }: PresenceChipProps) {
  const isActive = active ?? state === "active";
  const tip = activity ? `${name} · ${activity}` : name;
  const Tag = onClick ? "button" : "span";
  const chip = (
    <Tag
      type={onClick ? "button" : undefined}
      className={cx("k-presence", className)}
      data-state={state ?? (isActive ? "active" : "idle")}
      data-compact={compact ? "" : undefined}
      style={{ "--agent": color } as CSSProperties}
      aria-label={compact || activity ? tip : undefined}
      onClick={onClick}
    >
      <span className="k-presence__avatar" aria-hidden="true">
        {initials(name)}
      </span>
      {!compact && <span className="k-presence__name">{name}</span>}
      {isActive && <GridLoader size={10} color={color} label={`${name} is working`} />}
    </Tag>
  );
  return <Tooltip label={tip}>{chip}</Tooltip>;
}
