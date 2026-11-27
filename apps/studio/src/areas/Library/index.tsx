/**
 * Library: Pieces / Assets / Palettes of the current project. Pieces and
 * images drag onto the Studio stage (see model.ts for the payloads) or place
 * into the open scene's centre on click. Import by dropping files anywhere on
 * the area, with the file picker, or from a URL.
 */
import { useMemo, useRef, useState, type DragEvent } from "react";
import { fuzzyFilter } from "../../lib/fuzzy";
import { useHotkeys } from "../../lib/hotkeys";
import { useServer } from "../../lib/store";
import { Icon } from "../../icons";
import { Button, Empty, Field, IconButton, Popover, ScrollArea, Segmented, Tabs, TextInput, tabPanelProps } from "../../ui";
import { Assets } from "./Assets";
import { Palettes } from "./Palettes";
import { Pieces } from "./Pieces";
import { importFiles, importUrl, useLibrary, type Asset, type AssetKind, type Palette, type Piece } from "./model";
import "./library.css";

type Tab = "items" | "assets" | "palettes";
type AssetFilter = "all" | AssetKind;

const TAB_KEY = "kaer.library.tab";

function initialTab(): Tab {
  try {
    const v = sessionStorage.getItem(TAB_KEY);
    return v === "assets" || v === "palettes" ? v : "items";
  } catch {
    return "items";
  }
}

/** Library area. */
export default function Library() {
  const project = useServer((s) => s.focus.project);
  const online = useServer((s) => s.status === "online");
  if (!project) {
    return <Empty icon="library" title="Open a project to see its library" description="Pieces, assets and palettes belong to a project." />;
  }
  return <LibraryView key={project} project={project} online={online} />;
}

function LibraryView({ project, online }: { project: string; online: boolean }) {
  const [tab, setTabState] = useState<Tab>(initialTab);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<AssetFilter>("all");
  const [dropping, setDropping] = useState(false);
  const [busy, setBusy] = useState(false);
  const picker = useRef<HTMLInputElement | null>(null);
  const search = useRef<HTMLInputElement | null>(null);
  const dragDepth = useRef(0);
  const canPlace = useServer((s) => !!s.focus.scene && s.status === "online");

  const items = useLibrary<Piece>(project, "items");
  const assets = useLibrary<Asset>(project, "assets");
  const palettes = useLibrary<Palette>(project, "palettes");

  const setTab = (t: Tab) => {
    setTabState(t);
    try {
      sessionStorage.setItem(TAB_KEY, t);
    } catch {
      /* private mode */
    }
  };

  useHotkeys({ "mod+f": () => search.current?.focus(), "/": () => search.current?.focus() });

  const q = query.trim();
  const pieces = useMemo(() => (q ? fuzzyFilter(items.rows, q, (p) => [p.name, ...p.tags, p.notes]).map((m) => m.item) : items.rows), [items.rows, q]);
  const assetRows = useMemo(() => {
    const byKind = filter === "all" ? assets.rows : assets.rows.filter((a) => (filter === "file" ? a.kind === "file" || a.kind === "video" : a.kind === filter));
    return q ? fuzzyFilter(byKind, q, (a) => [a.name, a.mime, a.source ?? ""]).map((m) => m.item) : byKind;
  }, [assets.rows, filter, q]);
  const paletteRows = useMemo(
    () => (q ? fuzzyFilter(palettes.rows, q, (p) => [p.name, ...p.colors.map((c) => c.name ?? ""), ...p.colors.map((c) => c.color)]).map((m) => m.item) : palettes.rows),
    [palettes.rows, q],
  );

  const runImport = async (files: File[]) => {
    if (!files.length || !online) return;
    setBusy(true);
    await importFiles(project, files);
    setBusy(false);
    setTab("assets");
  };

  const hasFiles = (e: DragEvent) => Array.from(e.dataTransfer.types).includes("Files");
  const onDragEnter = (e: DragEvent) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    dragDepth.current += 1;
    setDropping(true);
  };
  const onDragLeave = (e: DragEvent) => {
    if (!hasFiles(e)) return;
    dragDepth.current = Math.max(0, dragDepth.current - 1);
    if (dragDepth.current === 0) setDropping(false);
  };
  const onDragOver = (e: DragEvent) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = online ? "copy" : "none";
  };
  const onDrop = (e: DragEvent) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    dragDepth.current = 0;
    setDropping(false);
    void runImport(Array.from(e.dataTransfer.files));
  };

  const tabs = [
    { value: "items" as const, label: "Pieces", count: items.loaded ? items.rows.length : undefined },
    { value: "assets" as const, label: "Assets", count: assets.loaded ? assets.rows.length : undefined },
    { value: "palettes" as const, label: "Palettes", count: palettes.loaded ? palettes.rows.length : undefined },
  ];

  return (
    <div className="lb" onDragEnter={onDragEnter} onDragLeave={onDragLeave} onDragOver={onDragOver} onDrop={onDrop}>
      <header className="lb-bar">
        <Tabs id="library" label="Library" value={tab} onChange={setTab} items={tabs} />
        <span className="lb-spacer" />
        <TextInput
          ref={search}
          size="sm"
          icon="search"
          className="lb-search"
          placeholder={tab === "items" ? "Search pieces" : tab === "assets" ? "Search assets" : "Search palettes"}
          aria-label="Search the library"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape" && query) {
              e.stopPropagation();
              setQuery("");
            }
          }}
          trailing={query ? <IconButton icon="close" label="Clear search" size="sm" noTooltip onClick={() => setQuery("")} /> : undefined}
        />
        <UrlImport project={project} disabled={!online} onDone={() => setTab("assets")} />
        <Button size="sm" icon="upload" loading={busy} disabled={!online} onClick={() => picker.current?.click()}>
          Import
        </Button>
        <input
          ref={picker}
          type="file"
          multiple
          accept="image/*,audio/*,video/*"
          hidden
          onChange={(e) => {
            const files = Array.from(e.target.files ?? []);
            e.target.value = "";
            void runImport(files);
          }}
        />
      </header>
      {tab === "assets" && (
        <div className="lb-subbar">
          <Segmented
            size="sm"
            label="Asset type"
            value={filter}
            onChange={setFilter}
            options={[
              { value: "all", label: "All" },
              { value: "image", label: "Images" },
              { value: "audio", label: "Audio" },
              { value: "file", label: "Other" },
            ]}
          />
          {!canPlace && <span className="lb-dim">Open a scene in Studio to place images.</span>}
        </div>
      )}
      <ScrollArea className="lb-body" {...tabPanelProps("library", tab)}>
        {tab === "items" && <Pieces project={project} rows={pieces} loaded={items.loaded} error={items.error} filtered={!!q} canPlace={canPlace} />}
        {tab === "assets" && (
          <Assets
            project={project}
            rows={assetRows}
            loaded={assets.loaded}
            error={assets.error}
            filtered={!!q || filter !== "all"}
            canPlace={canPlace}
            onImport={() => picker.current?.click()}
          />
        )}
        {tab === "palettes" && <Palettes project={project} rows={paletteRows} all={palettes.rows} loaded={palettes.loaded} error={palettes.error} filtered={!!q} />}
      </ScrollArea>
      {dropping && (
        <div className="lb-drop" aria-hidden>
          <div className="lb-drop__inner">
            <Icon name="upload" size={20} />
            <span>{online ? "Drop to import into this project" : "Server offline, can't import"}</span>
          </div>
        </div>
      )}
    </div>
  );
}

/** Popover: import an image or audio file from an http(s) URL (`library import {url}`). */
function UrlImport({ project, disabled, onDone }: { project: string; disabled: boolean; onDone: () => void }) {
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const valid = /^https?:\/\/\S+$/i.test(url.trim());
  return (
    <Popover
      label="Import from URL"
      placement="bottom-end"
      trigger={
        <Button size="sm" variant="ghost" icon="link" disabled={disabled}>
          URL
        </Button>
      }
    >
      {(close) => (
        <form
          className="lb-url"
          onSubmit={async (e) => {
            e.preventDefault();
            if (!valid || busy) return;
            setBusy(true);
            const ok = await importUrl(project, url.trim());
            setBusy(false);
            if (ok) {
              setUrl("");
              close();
              onDone();
            }
          }}
        >
          <Field label="Image or audio URL" hint="Downloaded once into this project's assets.">
            <TextInput data-autofocus size="sm" mono placeholder="https://…" value={url} onChange={(e) => setUrl(e.target.value)} />
          </Field>
          <div className="lb-url__foot">
            <Button type="submit" size="sm" variant="primary" loading={busy} disabled={!valid}>
              Import
            </Button>
          </div>
        </form>
      )}
    </Popover>
  );
}
