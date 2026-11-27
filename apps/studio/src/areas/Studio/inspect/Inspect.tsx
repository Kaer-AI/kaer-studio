/**
 * Inspect tab: the selection's props, or the scene settings when nothing is
 * selected (docs/UI.md, Right pane). Every change is one undoable `edit` as the
 * person; animated props key at the current frame.
 */
import type { ReactNode } from "react";
import { duration as fmtDuration, plural } from "../../../lib/format";
import { useUi } from "../../../lib/store";
import { Empty, GridLoader, IconButton } from "../../../ui";
import { useStudio } from "../state";
import { asNumber, useCameraBinding, useDoc, useSceneBinding, useSelectedNodes, type Binding } from "./bindings";
import { BindingKey, ColorProp, NumProp, Row, Section, SegProp, TextAreaProp, TextProp } from "./fields";
import { NodeInspector } from "./sections";
import "./inspect.css";

function CameraCell({ b, label, children }: { b: Binding; label: string; children: ReactNode }) {
  return (
    <div className="insp-cell">
      {children}
      <BindingKey b={b} label={label} />
    </div>
  );
}

function SceneSettings() {
  const doc = useDoc();
  const name = useSceneBinding("name");
  const width = useSceneBinding("width");
  const height = useSceneBinding("height");
  const fps = useSceneBinding("fps");
  const dur = useSceneBinding("duration");
  const bg = useSceneBinding("background");
  const camX = useCameraBinding("x");
  const camY = useCameraBinding("y");
  const camZ = useCameraBinding("zoom");
  const camR = useCameraBinding("rotate");
  const action = useSceneBinding("shot.action");
  const dialogue = useSceneBinding("shot.dialogue");
  const camera = useSceneBinding("shot.camera");
  const notes = useSceneBinding("shot.notes");
  const status = useSceneBinding("shot.status");
  if (!doc) return null;
  const shot = doc.kind === "shot";
  const transparent = bg.value === "none" || bg.value == null || bg.value === "transparent";
  const bgColor: Binding = { ...bg, value: transparent ? "" : bg.value };
  return (
    <div className="insp">
      <div className="insp-head">
        <span className="insp-head__name truncate">{doc.name || doc.id}</span>
        <span className="insp-head__type">{shot ? "shot" : "still"}</span>
      </div>
      <Section title="Scene">
        <Row label="Name">
          <TextProp b={name} name="Scene name" placeholder="Untitled" />
        </Row>
        <Row label="Size">
          <div className="insp-cell">
            <NumProp b={width} label="W" name="Width" min={1} max={8192} />
            <span className="insp-key-gap" />
          </div>
          <div className="insp-cell">
            <NumProp b={height} label="H" name="Height" min={1} max={8192} />
            <span className="insp-key-gap" />
          </div>
        </Row>
        {shot && (
          <Row label="Timing">
            <div className="insp-cell">
              <NumProp b={fps} label="fps" name="Frames per second" min={1} max={120} />
              <span className="insp-key-gap" />
            </div>
            <div className="insp-cell">
              <NumProp b={dur} label="f" name="Duration in frames" min={1} max={100000} />
              <span className="insp-key-gap" />
            </div>
          </Row>
        )}
        {shot && (
          <p className="insp-note insp-note--row mono">
            {fmtDuration(asNumber(dur.value, 1), asNumber(fps.value, 24))} · {plural(asNumber(dur.value, 1), "frame")}
          </p>
        )}
        <Row label="Background">
          <div className="insp-cell insp-cell--grow">
            <ColorProp b={bgColor} name="Background colour" />
            {transparent ? (
              <span className="insp-note">Transparent</span>
            ) : (
              <IconButton size="sm" icon="close" iconSize={12} label="Make transparent" onClick={() => void bg.commit("none")} />
            )}
          </div>
        </Row>
      </Section>
      <Section title="Camera">
        <Row label="Centre">
          <CameraCell b={camX} label="camera x">
            <NumProp b={camX} label="X" name="Camera X" />
          </CameraCell>
          <CameraCell b={camY} label="camera y">
            <NumProp b={camY} label="Y" name="Camera Y" />
          </CameraCell>
        </Row>
        <Row label="Zoom">
          <CameraCell b={camZ} label="camera zoom">
            <NumProp b={camZ} label="×" name="Camera zoom" unit="%" scale={100} min={1} fallback={100} />
          </CameraCell>
          <CameraCell b={camR} label="camera rotate">
            <NumProp b={camR} label="°" name="Camera rotation" precision={1} />
          </CameraCell>
        </Row>
      </Section>
      {shot && (
        <Section title="Shot">
          <Row label="Status">
            <SegProp
              b={status}
              name="Shot status"
              options={[
                { value: "todo", label: "To do" },
                { value: "wip", label: "WIP" },
                { value: "review", label: "Review" },
                { value: "done", label: "Done" },
              ]}
            />
          </Row>
          <Row label="Action" wide>
            <TextAreaProp b={action} name="Action" placeholder="What happens on screen" />
          </Row>
          <Row label="Dialogue" wide>
            <TextAreaProp b={dialogue} name="Dialogue" placeholder="NAME: line" />
          </Row>
          <Row label="Camera" wide>
            <TextAreaProp b={camera} name="Camera direction" placeholder="Slow push in" rows={1} />
          </Row>
          <Row label="Notes" wide>
            <TextAreaProp b={notes} name="Notes" placeholder="Anything else" />
          </Row>
        </Section>
      )}
    </div>
  );
}

/** The Inspect tab body. */
export function Inspect() {
  const selection = useUi((u) => u.selection);
  const nodes = useSelectedNodes(selection);
  const hasView = useStudio((s) => s.view !== null);
  const loading = useStudio((s) => s.loading);
  const error = useStudio((s) => s.error);
  if (!hasView) {
    if (loading)
      return (
        <div className="insp-center">
          <GridLoader label="Loading scene" />
        </div>
      );
    if (error) return <Empty size="sm" icon="warning" title="Couldn't load the scene" description={error} />;
    return <Empty size="sm" title="No scene open" description="Open a scene from the breadcrumb to inspect it." />;
  }
  return nodes.length > 0 ? <NodeInspector key={nodes.map((n) => n.id).join(",")} nodes={nodes} /> : <SceneSettings />;
}
