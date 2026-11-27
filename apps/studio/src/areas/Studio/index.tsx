/**
 * Studio area: layers pane · options bar + stage (tool strip, artboard,
 * overlay) + timeline · Inspect / Assistant pane. docs/UI.md (Studio).
 */
import { useEffect } from "react";
import { SplitView } from "../../ui";
import { LeftPane, RightPane, Timeline } from "./panels";
import { Stage } from "./stage/Stage";
import { startStudioSync } from "./state";
import { OptionsBar } from "./tools/OptionsBar";
import "./studio.css";

export { STUDIO_TOOLS } from "./tools/catalog";

/** Studio: paint, draw and animate one scene. */
export default function Studio() {
  useEffect(() => startStudioSync(), []);
  return (
    <SplitView id="studio.left" side="start" defaultSize={240} min={180} max={420} label="Resize layers" pane={<LeftPane />}>
      <SplitView id="studio.right" side="end" defaultSize={280} min={240} max={480} label="Resize inspector" pane={<RightPane />}>
        <div className="studio-center">
          <OptionsBar />
          <Stage />
          <Timeline />
        </div>
      </SplitView>
    </SplitView>
  );
}
