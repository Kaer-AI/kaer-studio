/** Agents → Sessions: who is connected, what they are doing. */
import { navigate } from "../../lib/router";
import { useSessions } from "../../lib/store";
import { Badge, Dot, Empty, GridLoader } from "../../ui";
import { initials, sessionLine } from "../../lib/agents";
import { useNowTick } from "./Activity";

const KIND_LABEL: Record<string, string> = {
  agent: "MCP agent",
  assistant: "Built-in assistant",
  cli: "CLI",
  person: "You",
};

/** Sessions tab. */
export function SessionsTab() {
  const sessions = useSessions();
  const now = useNowTick(30_000);
  if (sessions.length === 0) {
    return (
      <Empty
        size="sm"
        icon="agents"
        title="No agents in the studio"
        description="Connect Claude Code, Cursor or any MCP client and it shows up here with its own colour."
        action={{ label: "Connect an agent", icon: "plug", variant: "primary", onClick: () => navigate("agents", ["connect"]) }}
      />
    );
  }
  return (
    <ul className="ag-sessions" aria-label="Connected agents">
      {sessions.map((s) => (
        <li key={s.id} className="ag-session">
          <span className="ag-session__avatar" style={{ background: s.color }} aria-hidden="true">
            {initials(s.name)}
          </span>
          <div className="ag-session__main">
            <div className="ag-session__name">
              <span className="truncate">{s.name}</span>
              <span className="ag-session__kind">{KIND_LABEL[s.kind] ?? s.kind}</span>
            </div>
            <div className="ag-session__activity truncate">{sessionLine(s, now)}</div>
          </div>
          <div className="ag-session__state">
            {s.state === "active" ? (
              <>
                <GridLoader size={10} color={s.color} label={`${s.name} is working`} />
                <span>working</span>
              </>
            ) : (
              <Badge tone={s.state === "joined" ? "accent" : "neutral"} outline={s.state === "idle"}>
                <Dot tone={s.state === "idle" ? "idle" : "ok"} size={6} /> {s.state}
              </Badge>
            )}
          </div>
        </li>
      ))}
    </ul>
  );
}
