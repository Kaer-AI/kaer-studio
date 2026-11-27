import { useEffect, useState } from "react";
import { Icon } from "../icons";
import { getServer } from "../lib/api";
import { events, useConnectionState } from "../lib/events";
import { useServer } from "../lib/store";
import { retryConnection } from "../lib/sync";
import { Button, GridLoader } from "../ui";

function useNow(active: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return undefined;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [active]);
  return now;
}

/**
 * Thin warning bar under the top bar: while the server is unreachable (with a
 * retry countdown), or once it no longer knows this window (signed out).
 */
export function ConnectionBanner() {
  const status = useServer((s) => s.status);
  const ws = useConnectionState();
  const offline = status === "offline";
  const now = useNow(offline);
  if (status === "signed-out") return <SignedOutBanner />;
  if (!offline) return null;
  const retryIn = events.nextRetryAt ? Math.max(0, Math.ceil((events.nextRetryAt - now) / 1000)) : null;
  const where = getServer().base || location.host;
  return (
    <div className="banner" role="status">
      <Icon name="warning" size={14} />
      <span>Can’t reach the studio server.</span>
      <span className="banner__detail">
        Start it with <code className="mono">kaer-studio serve</code> or open the desktop app · <span className="mono">{where.replace(/^https?:\/\//, "")}</span>
      </span>
      <span className="banner__spacer" />
      {ws === "connecting" ? (
        <GridLoader size={10} label="Reconnecting" />
      ) : (
        retryIn != null && <span className="banner__detail mono">retry in {retryIn}s</span>
      )}
      <Button size="sm" variant="ghost" icon="refresh" onClick={retryConnection}>
        Retry
      </Button>
    </div>
  );
}

/**
 * The server answered 401: this window's cookie is gone or stale (e.g. the
 * server restarted). Sign-in codes are one-time, so there is no countdown:
 * a fresh window signs in again.
 */
function SignedOutBanner() {
  return (
    <div className="banner" role="status">
      <Icon name="warning" size={14} />
      <span>This window is signed out of Kaer Studio.</span>
      <span className="banner__detail">
        Reopen the app, or run <code className="mono">kaer-studio open</code>
      </span>
      <span className="banner__spacer" />
      <Button size="sm" variant="ghost" icon="refresh" onClick={retryConnection}>
        Retry
      </Button>
    </div>
  );
}
