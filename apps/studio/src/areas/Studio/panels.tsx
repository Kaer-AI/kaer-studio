/**
 * Studio side panels, mounted by the Studio layout (index.tsx):
 * - `LeftPane`: Layers | Library tabs — layers/ (the layer tree; the
 *   project's pieces and images to drag onto the stage).
 * - `RightPane`: right pane with Inspect | Assistant tabs — inspect/, assistant/.
 * - `Timeline`: under the stage, shots only — timeline/.
 *
 * The layout only imports these three names.
 */
import { Tabs, tabPanelProps } from "../../ui";
import { Assistant } from "./assistant/Assistant";
import { Inspect } from "./inspect/Inspect";
import { LayersPane } from "./layers/LayersPane";
import { LibraryPane } from "./layers/LibraryPane";
import { patchStudio, useStudio } from "./state";

export { Timeline } from "./timeline/Timeline";

/** Left pane: Layers | Library; the tabs sit in the pane's head beside its actions. */
export function LeftPane() {
  const tab = useStudio((s) => s.leftTab);
  const tabs = (
    <Tabs
      id="studio-left"
      label="Left panel"
      size="sm"
      value={tab}
      onChange={(v) => patchStudio({ leftTab: v })}
      items={[
        { value: "layers", label: "Layers" },
        { value: "library", label: "Library" },
      ]}
    />
  );
  const panel = { ...tabPanelProps("studio-left", tab), tabIndex: undefined };
  return tab === "library" ? <LibraryPane tabs={tabs} panel={panel} /> : <LayersPane tabs={tabs} panel={panel} />;
}

/** Right pane: Inspect | Assistant. */
export function RightPane() {
  const tab = useStudio((s) => s.rightTab);
  return (
    <div className="pane">
      <Tabs
        id="studio-right"
        label="Panels"
        size="sm"
        value={tab}
        onChange={(v) => patchStudio({ rightTab: v })}
        items={[
          { value: "inspect", label: "Inspect" },
          { value: "assistant", label: "Assistant" },
        ]}
      />
      <div className={tab === "assistant" ? "pane__body asst-host" : "pane__body"} {...tabPanelProps("studio-right", tab)}>
        {tab === "inspect" ? <Inspect /> : <Assistant />}
      </div>
    </div>
  );
}
