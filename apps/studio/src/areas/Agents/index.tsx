/**
 * Agents area: Connect, Sessions, Activity, Reviews, Threads.
 * The tab is the route path: `#/agents/<tab>`.
 */
import { useEffect } from "react";
import { hrefFor, navigate, useRoute } from "../../lib/router";
import { useServer, useSessions } from "../../lib/store";
import { ScrollArea, Tabs, tabPanelProps } from "../../ui";
import { usePendingReviewCount, useReviews } from "../../shell/reviews";
import { ActivityTab } from "./Activity";
import { ConnectTab } from "./Connect";
import { ReviewsTab } from "./Reviews";
import { SessionsTab } from "./Sessions";
import { ThreadsTab } from "./Threads";
import "./agents.css";

type Tab = "connect" | "sessions" | "activity" | "reviews" | "threads";

const TABS: readonly Tab[] = ["connect", "sessions", "activity", "reviews", "threads"];

function isTab(v: string | undefined): v is Tab {
  return !!v && (TABS as readonly string[]).includes(v);
}

/** Agents: who is connected, what they did, what they ask of you. */
export default function Agents() {
  const { path } = useRoute();
  const sessions = useSessions();
  const pending = usePendingReviewCount();
  const routed = isTab(path[0]) ? path[0] : null;
  const fallback: Tab = pending > 0 ? "reviews" : sessions.length > 0 ? "sessions" : "connect";
  const tab: Tab = routed ?? fallback;
  // The data the landing tab is chosen from has arrived: the server state and
  // the focused project's reviews (nothing to wait for without a project).
  const focusProject = useServer((s) => (s.loaded ? (s.focus.project ?? "") : null));
  const reviewsFor = useReviews((r) => r.loadedFor);
  const settled = focusProject !== null && (focusProject === "" || reviewsFor === focusProject);

  // Opened without a tab: once the data is in, put the chosen tab in the route
  // (replacing this history entry), so deciding the last review or a session
  // leaving doesn't switch the view under the person.
  useEffect(() => {
    if (!routed && settled) location.replace(hrefFor("agents", [fallback]));
  }, [routed, settled, fallback]);

  return (
    <div className="ag">
      <div className="ag__head">
        <Tabs<Tab>
          id="agents"
          label="Agents"
          value={tab}
          onChange={(t) => navigate("agents", [t])}
          items={[
            { value: "connect", label: "Connect" },
            { value: "sessions", label: "Sessions", count: sessions.length || undefined },
            { value: "activity", label: "Activity" },
            { value: "reviews", label: "Reviews", count: pending || undefined },
            { value: "threads", label: "Threads" },
          ]}
        />
      </div>
      <ScrollArea className="ag__body" {...tabPanelProps("agents", tab)}>
        <div className="ag__inner">
          {tab === "connect" && <ConnectTab />}
          {tab === "sessions" && <SessionsTab />}
          {tab === "activity" && <ActivityTab />}
          {tab === "reviews" && <ReviewsTab />}
          {tab === "threads" && <ThreadsTab />}
        </div>
      </ScrollArea>
    </div>
  );
}
