/** Stills shelf: non-shot scenes (paintings, character sheets, backgrounds). Click opens in Studio. */
import type { SceneSummary } from "../../lib/api";
import { size } from "../../lib/format";
import { Thumb } from "./ShotGrid";

export function StillsShelf({ project, stills, onOpen }: { project: string; stills: SceneSummary[]; onOpen: (id: string) => void }) {
  if (stills.length === 0) return null;
  return (
    <section className="bd-stills" aria-label="Stills">
      <h2 className="bd-section-title">
        Stills <span className="mono bd-dim">{stills.length}</span>
      </h2>
      <ul className="bd-stills__row">
        {stills.map((s) => (
          <li key={s.id}>
            <button type="button" className="bd-still" onClick={() => onOpen(s.id)} title={`Open ${s.name} in Studio`}>
              {/* One frame size for every still, so names line up; the image keeps its shape inside. */}
              <span className="bd-still__thumb">
                <Thumb project={project} scene={s} size={256} />
              </span>
              <span className="bd-still__name truncate">{s.name}</span>
              <span className="bd-still__sub mono">{size(s.width, s.height)}</span>
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}
