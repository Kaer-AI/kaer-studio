/** Pieces tab: saved characters / props. Drag onto the stage, or click to place in the open scene's centre. */
import { assetUrl } from "../../lib/api";
import { Icon } from "../../icons";
import { Empty, GridLoader } from "../../ui";
import { dragPiece, placePiece, type Piece } from "./model";

export function Pieces({
  project,
  rows,
  loaded,
  error,
  filtered,
  canPlace,
  onPlaced,
}: {
  project: string;
  rows: Piece[];
  loaded: boolean;
  error: string | null;
  filtered: boolean;
  canPlace: boolean;
  /** Called with the placed root ids after a click places a piece. */
  onPlaced?: (roots: string[]) => void;
}) {
  if (!loaded) return <Loading />;
  if (error) return <Empty size="sm" icon="warning" title="Couldn't load pieces" description={error} />;
  if (rows.length === 0) {
    return filtered ? (
      <Empty size="sm" icon="search" title="No pieces match" />
    ) : (
      <Empty
        size="sm"
        icon="layers"
        title="Characters and props, saved for reuse"
        description="In Studio, select layers and choose Save to library from the layer menu. Agents use library save."
      />
    );
  }
  return (
    <ul className="lb-grid" aria-label="Pieces">
      {rows.map((p) => (
        <li key={p.id}>
          <button
            type="button"
            className="lb-card"
            draggable
            onDragStart={(e) => dragPiece(e.dataTransfer, p)}
            onClick={() =>
              void placePiece(p).then((roots) => {
                if (roots?.length) onPlaced?.(roots);
              })
            }
            disabled={!canPlace}
            title={canPlace ? `Place ${p.name} in the open scene (or drag onto the stage)` : "Open a scene to place pieces"}
          >
            <span className="lb-card__thumb lb-checker">
              {p.thumb ? <img src={assetUrl(project, p.thumb)} alt="" loading="lazy" decoding="async" draggable={false} /> : <Icon name="group" size={22} />}
            </span>
            <span className="lb-card__meta">
              <span className="lb-card__name truncate">{p.name}</span>
              <span className="lb-card__sub">
                <span className="truncate">{p.tags.length ? p.tags.join(", ") : p.nodes != null ? `${p.nodes} layer${p.nodes === 1 ? "" : "s"}` : "piece"}</span>
                {p.bounds && (
                  <span className="mono lb-card__size">
                    {Math.round(p.bounds[2])}×{Math.round(p.bounds[3])}
                  </span>
                )}
              </span>
            </span>
          </button>
        </li>
      ))}
    </ul>
  );
}

export function Loading() {
  return (
    <div className="lb-center">
      <GridLoader label="Loading library" />
    </div>
  );
}
