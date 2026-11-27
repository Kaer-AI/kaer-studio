/** Assets tab: imported images, audio and files with type badges, sizes and previews. */
import { assetUrl } from "../../lib/api";
import { bytes, size } from "../../lib/format";
import { Icon } from "../../icons";
import { Badge, Empty } from "../../ui";
import { Loading } from "./Pieces";
import { dragAsset, placeAsset, type Asset } from "./model";

function seconds(ms?: number): string {
  if (ms == null) return "";
  const s = ms / 1000;
  return s < 60 ? `${s.toFixed(1)}s` : `${Math.floor(s / 60)}:${String(Math.round(s % 60)).padStart(2, "0")}`;
}

const BADGE: Record<Asset["kind"], string> = { image: "image", audio: "audio", video: "video", file: "file" };

export function Assets({
  project,
  rows,
  loaded,
  error,
  filtered,
  canPlace,
  onImport,
}: {
  project: string;
  rows: Asset[];
  loaded: boolean;
  error: string | null;
  filtered: boolean;
  canPlace: boolean;
  onImport: () => void;
}) {
  if (!loaded) return <Loading />;
  if (error) return <Empty size="sm" icon="warning" title="Couldn't load assets" description={error} />;
  if (rows.length === 0) {
    return filtered ? (
      <Empty size="sm" icon="search" title="No assets match" />
    ) : (
      <Empty
        size="sm"
        icon="image"
        title="Drop images and audio here"
        description="References, textures, music and voice. Import once, use in every shot."
        action={{ label: "Import files", icon: "upload", variant: "secondary", onClick: onImport }}
      />
    );
  }
  return (
    <ul className="lb-grid" aria-label="Assets">
      {rows.map((a) => (
        <li key={a.hash}>
          <AssetCard project={project} asset={a} canPlace={canPlace} />
        </li>
      ))}
    </ul>
  );
}

function AssetCard({ project, asset: a, canPlace }: { project: string; asset: Asset; canPlace: boolean }) {
  const url = assetUrl(project, a.hash);
  const detail =
    a.kind === "image" && a.width && a.height ? size(a.width, a.height) : a.kind === "audio" || a.kind === "video" ? seconds(a.durationMs) : "";
  const meta = (
    <span className="lb-card__meta">
      <span className="lb-card__name truncate" title={a.name}>
        {a.name}
      </span>
      <span className="lb-card__sub">
        <Badge tone={a.kind === "image" ? "neutral" : a.kind === "audio" ? "accent" : "neutral"} outline={a.kind === "file"}>
          {BADGE[a.kind]}
        </Badge>
        <span className="mono truncate">
          {bytes(a.size)}
          {detail && ` · ${detail}`}
        </span>
      </span>
    </span>
  );

  if (a.kind === "image") {
    return (
      <button
        type="button"
        className="lb-card"
        draggable
        onDragStart={(e) => dragAsset(e.dataTransfer, a)}
        onClick={() => void placeAsset(a)}
        disabled={!canPlace}
        title={canPlace ? `Place ${a.name} in the open scene (or drag onto the stage)` : "Open a scene to place images"}
      >
        <span className="lb-card__thumb lb-checker">
          <img src={url} alt="" loading="lazy" decoding="async" draggable={false} />
        </span>
        {meta}
      </button>
    );
  }
  // Audio / video / files: a static card (drag still works, e.g. onto the Board's audio lane).
  return (
    <div className="lb-card lb-card--static" draggable onDragStart={(e) => dragAsset(e.dataTransfer, a)} aria-label={`${a.name}, ${a.kind}`}>
      <span className="lb-card__thumb lb-card__thumb--media">
        {a.kind === "audio" ? (
          <>
            <Icon name="music" size={20} />
            <audio src={url} controls preload="none" aria-label={`Play ${a.name}`} />
          </>
        ) : a.kind === "video" ? (
          <video src={url} controls preload="metadata" aria-label={a.name} />
        ) : (
          <Icon name="download" size={20} />
        )}
      </span>
      {meta}
    </div>
  );
}
