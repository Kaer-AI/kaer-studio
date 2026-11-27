import { Icon, KaerMark } from "../icons";
import { navigate, useRoute } from "../lib/router";
import { useServer } from "../lib/store";
import { Menu, Tooltip } from "../ui";
import { AREA_DEFS, type AreaDef } from "./areas";
import { useUnseenFailedJobs } from "./attention";
import { ProjectMenuItems } from "./ProjectMenu";
import { usePendingReviewCount } from "./reviews";

/** What a rail item shows in its corner. */
type RailBadge =
  | { kind: "dot"; label: string }
  | { kind: "count"; n: number; tone: "accent" | "danger"; label: string };

function RailItem({ def, current, badge }: { def: AreaDef; current: boolean; badge?: RailBadge | null }) {
  const label = badge ? `${def.title}, ${badge.label}` : def.title;
  return (
    <Tooltip label={badge ? `${def.title} · ${badge.label}` : def.title} shortcut={def.shortcut} placement="right">
      <button type="button" className="rail__item" aria-current={current ? "page" : undefined} aria-label={label} onClick={() => navigate(def.id)}>
        <Icon name={def.icon} size={18} />
        {badge?.kind === "dot" && <span className="rail__badge" aria-hidden="true" />}
        {badge?.kind === "count" && (
          <span className="rail__count" data-tone={badge.tone} aria-hidden="true">
            {badge.n > 9 ? "9+" : badge.n}
          </span>
        )}
      </button>
    </Tooltip>
  );
}

function useBadges(): Partial<Record<AreaDef["id"], RailBadge | null>> {
  const running = useServer((s) => s.jobs.filter((j) => j.status === "running" || j.status === "queued").length);
  const agentsActive = useServer((s) => s.sessions.filter((x) => x.state === "active").length);
  const pending = usePendingReviewCount();
  const failed = useUnseenFailedJobs();
  return {
    agents: pending > 0
      ? { kind: "count", n: pending, tone: "accent", label: `${pending} review${pending === 1 ? "" : "s"} waiting` }
      : agentsActive > 0
        ? { kind: "dot", label: `${agentsActive} agent${agentsActive === 1 ? "" : "s"} working` }
        : null,
    renders: failed > 0
      ? { kind: "count", n: failed, tone: "danger", label: `${failed} failed job${failed === 1 ? "" : "s"}` }
      : running > 0
        ? { kind: "dot", label: `${running} job${running === 1 ? "" : "s"} running` }
        : null,
  };
}

/** The 48 px rail: Kaer mark (project switcher), areas, settings. */
export function Rail() {
  const { area } = useRoute();
  const badges = useBadges();
  return (
    <nav className="rail" aria-label="Areas">
      <Menu
        label="Projects"
        placement="right-start"
        trigger={
          <button type="button" className="rail__mark" aria-label="Switch project">
            <KaerMark size={24} />
          </button>
        }
      >
        <ProjectMenuItems />
      </Menu>
      <div className="rail__nav">
        {AREA_DEFS.filter((d) => d.rail === "top").map((d) => (
          <RailItem key={d.id} def={d} current={area === d.id} badge={badges[d.id]} />
        ))}
      </div>
      <div className="rail__spacer" />
      <div className="rail__nav">
        {AREA_DEFS.filter((d) => d.rail === "bottom").map((d) => (
          <RailItem key={d.id} def={d} current={area === d.id} badge={badges[d.id]} />
        ))}
      </div>
    </nav>
  );
}
