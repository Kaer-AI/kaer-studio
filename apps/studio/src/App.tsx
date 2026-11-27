import { Suspense, useEffect } from "react";
import { bindHotkey } from "./lib/hotkeys";
import { hasOverlayTitlebar } from "./lib/platform";
import { useRoute } from "./lib/router";
import { closePalette, openPalette, patchUi, useServer, useUi, app } from "./lib/store";
import { applyTheme } from "./lib/theme";
import { AreaBoundary } from "./shell/AreaBoundary";
import { areaDef } from "./shell/areas";
import { markFailedJobsSeen, useServerTheme } from "./shell/attention";
import { CommandPalette } from "./shell/CommandPalette";
import { ConnectionBanner } from "./shell/ConnectionBanner";
import { registerCoreCommands } from "./shell/coreCommands";
import { CreateProjectSheet } from "./shell/CreateProject";
import { DeleteProjectSheet } from "./shell/DeleteProject";
import { bindHistoryHotkeys } from "./shell/history";
import { Onboarding } from "./shell/Onboarding";
import { Rail } from "./shell/Rail";
import { startReviewSync } from "./shell/reviews";
import { TopBar } from "./shell/TopBar";
import "./shell/shell.css";
import { GridLoader, Toaster } from "./ui";

registerCoreCommands();
bindHistoryHotkeys();
startReviewSync();

// ⌘K toggles the palette from anywhere (also inside inputs and modals).
bindHotkey(
  "mod+k",
  () => {
    if (app.get().ui.palette.open) closePalette();
    else openPalette();
  },
  { scope: "*", inputs: true },
);

function AreaView() {
  const { area } = useRoute();
  const def = areaDef(area);
  const noProjects = useServer((s) => s.loaded && s.status === "online" && s.projects.length === 0);
  if (def.needsProject && noProjects) return <Onboarding />;
  const Area = def.component;
  return <Area />;
}

/** While Renders is open, failed jobs count as seen (clears the rail badge). */
function useSeenWhileRenders(area: string): void {
  const jobs = useServer((s) => s.jobs);
  useEffect(() => {
    if (area === "renders") markFailedJobsSeen();
  }, [area, jobs]);
}

/** The app shell: rail, top bar, connection banner, the routed area, palette, sheets, toasts. */
export default function App() {
  const theme = useUi((u) => u.theme);
  const { area } = useRoute();

  useServerTheme();
  useSeenWhileRenders(area);
  useEffect(() => applyTheme(theme), [theme]);
  useEffect(() => {
    if (theme !== "system") return undefined;
    // Follow OS changes live while on "system".
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = () => applyTheme("system");
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [theme]);
  useEffect(() => patchUi((u) => (u.area === area ? {} : { area })), [area]);
  useEffect(() => {
    document.title = `${areaDef(area).title} · Kaer Studio`;
  }, [area]);

  return (
    <div className="app" data-titlebar={hasOverlayTitlebar ? "overlay" : undefined}>
      <Rail />
      <div className="app__main">
        <TopBar />
        <ConnectionBanner />
        <main className="app__area" aria-label={areaDef(area).title}>
          <AreaBoundary key={area} title={areaDef(area).title}>
            <Suspense
              fallback={
                <div className="app__loading">
                  <GridLoader size={16} label="Loading area" />
                </div>
              }
            >
              <AreaView />
            </Suspense>
          </AreaBoundary>
        </main>
      </div>
      <CommandPalette />
      <CreateProjectSheet />
      <DeleteProjectSheet />
      <Toaster />
    </div>
  );
}
