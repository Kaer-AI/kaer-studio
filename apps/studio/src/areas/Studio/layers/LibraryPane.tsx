/**
 * Library tab of the Studio's left pane: the project's pieces and images, as
 * in the Library area, to drag onto the stage (they land where they drop) or
 * click to place in the scene's centre. Images import here too; the Library
 * area manages everything else (assets of every kind, palettes).
 */
import { useMemo, useRef, useState, type DragEvent, type ReactNode } from "react";
import { fuzzyFilter } from "../../../lib/fuzzy";
import { navigate } from "../../../lib/router";
import { useServer } from "../../../lib/store";
import { Button, Empty, IconButton, ScrollArea, TextInput } from "../../../ui";
import { Assets } from "../../Library/Assets";
import { Pieces } from "../../Library/Pieces";
import { importFiles, useLibrary, type Asset, type Piece } from "../../Library/model";
import { select } from "../tools/actions";
import "../../Library/library.css";
import type { PanelProps } from "./LayersPane";

export function LibraryPane({ tabs, panel }: { tabs: ReactNode; panel?: PanelProps }) {
  const project = useServer((s) => s.focus.project);
  const online = useServer((s) => s.status === "online");
  const canPlace = useServer((s) => !!s.focus.scene && s.status === "online");
  const items = useLibrary<Piece>(project, "items");
  const assets = useLibrary<Asset>(project, "assets");
  const [query, setQuery] = useState("");
  const picker = useRef<HTMLInputElement | null>(null);
  const q = query.trim();
  const pieces = useMemo(() => (q ? fuzzyFilter(items.rows, q, (p) => [p.name, ...p.tags, p.notes]).map((m) => m.item) : items.rows), [items.rows, q]);
  const images = useMemo(() => {
    const all = assets.rows.filter((a) => a.kind === "image");
    return q ? fuzzyFilter(all, q, (a) => [a.name, a.source ?? ""]).map((m) => m.item) : all;
  }, [assets.rows, q]);
  const pick = () => picker.current?.click();
  const [dropping, setDropping] = useState(false);
  const hasFiles = (e: DragEvent) => Array.from(e.dataTransfer.types).includes("Files");
  const importImages = (files: File[]) => {
    const imgs = files.filter((f) => f.type.startsWith("image/"));
    if (project && imgs.length) void importFiles(project, imgs);
  };

  return (
    <div
      className="pane slib"
      data-dropping={dropping ? "" : undefined}
      onDragOver={(e) => {
        if (!hasFiles(e) || !project || !online) return;
        e.preventDefault();
        e.dataTransfer.dropEffect = "copy";
        if (!dropping) setDropping(true);
      }}
      onDragLeave={(e) => {
        const next = e.relatedTarget as Node | null;
        if (!next || !e.currentTarget.contains(next)) setDropping(false);
      }}
      onDrop={(e) => {
        if (!hasFiles(e)) return;
        e.preventDefault();
        setDropping(false);
        importImages(Array.from(e.dataTransfer.files));
      }}
    >
      <div className="pane__head">
        {tabs}
        <IconButton icon="upload" label="Import images" size="sm" disabled={!project || !online} onClick={pick} />
        <IconButton icon="library" label="Open the Library" shortcut="mod+3" size="sm" onClick={() => navigate("library")} />
      </div>
      {project ? (
        <>
          <div className="slib__search">
            <TextInput
              size="sm"
              variant="sunken"
              icon="search"
              placeholder="Search pieces and images"
              aria-label="Search pieces and images"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape" && query) {
                  e.stopPropagation();
                  setQuery("");
                }
              }}
            />
          </div>
          <ScrollArea className="pane__body slib__body" {...panel}>
            <section className="slib__group" aria-labelledby="slib-pieces">
              <h3 id="slib-pieces" className="slib__title">
                Pieces
                {items.loaded && <span className="slib__count mono">{pieces.length}</span>}
              </h3>
              {items.loaded && !items.error && pieces.length === 0 ? (
                <p className="slib__hint">{q ? "No pieces match." : "Characters and props saved for reuse land here: select layers, then Save to library in the layer menu."}</p>
              ) : (
                <Pieces project={project} rows={pieces} loaded={items.loaded} error={items.error} filtered={!!q} canPlace={canPlace} onPlaced={select} />
              )}
            </section>
            <section className="slib__group" aria-labelledby="slib-images">
              <h3 id="slib-images" className="slib__title">
                Images
                {assets.loaded && <span className="slib__count mono">{images.length}</span>}
              </h3>
              {assets.loaded && !assets.error && images.length === 0 ? (
                q ? (
                  <p className="slib__hint">No images match.</p>
                ) : (
                  <div className="slib__hint">
                    <p>Drop image files here or on the stage, or import them.</p>
                    <Button size="sm" variant="secondary" icon="upload" disabled={!online} onClick={pick}>
                      Import images
                    </Button>
                  </div>
                )
              ) : (
                <Assets project={project} rows={images} loaded={assets.loaded} error={assets.error} filtered={!!q} canPlace={canPlace} onImport={pick} />
              )}
            </section>
          </ScrollArea>
          <input
            ref={picker}
            type="file"
            accept="image/*"
            multiple
            hidden
            onChange={(e) => {
              const files = Array.from(e.target.files ?? []);
              e.target.value = "";
              importImages(files);
            }}
          />
        </>
      ) : (
        <div className="pane__body" {...panel}>
          <Empty size="sm" icon="library" title="No project open" description="Pieces and images belong to a project." />
        </div>
      )}
    </div>
  );
}
