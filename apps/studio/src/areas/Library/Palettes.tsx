/**
 * Palettes tab: project palettes edited inline. Swatch grid per palette; click
 * a swatch to change its colour or name or remove it; + adds a colour; the
 * palette name renames on Enter / blur; the menu deletes it. Every edit is one
 * `library palette` call (rename = palette, then palette_delete of the old id
 * unless the engine renamed it in place).
 */
import { useRef, useState, type KeyboardEvent } from "react";
import { normalizeHex } from "../../lib/color";
import { Button, ColorPicker, Empty, IconButton, Menu, MenuItem, PopoverSurface, TextInput } from "../../ui";
import { Loading } from "./Pieces";
import { deletePalette, paletteTaken, renamePalette, savePalette, setPaletteLocal, type Palette, type Swatch } from "./model";

export function Palettes({
  project,
  rows,
  all,
  loaded,
  error,
  filtered,
}: {
  project: string;
  /** Palettes to show (search-filtered). */
  rows: Palette[];
  /** Every palette in the project; all writes and name checks use this. */
  all: Palette[];
  loaded: boolean;
  error: string | null;
  filtered: boolean;
}) {
  const [fresh, setFresh] = useState<string | null>(null);
  if (!loaded) return <Loading />;
  if (error) return <Empty size="sm" icon="warning" title="Couldn't load palettes" description={error} />;

  const create = async () => {
    let n = all.length + 1;
    while (paletteTaken(all, `Palette ${n}`)) n += 1;
    const name = `Palette ${n}`;
    const colors: Swatch[] = [{ color: "#141414" }, { color: "#f2efe9" }, { color: "#0b9d89" }];
    setPaletteLocal(project, [...all, { id: name, name, colors }]);
    if ((await savePalette(project, name, colors)) !== null) setFresh(name);
  };

  if (rows.length === 0) {
    return filtered ? (
      <Empty size="sm" icon="search" title="No palettes match" />
    ) : (
      <Empty
        size="sm"
        icon="palette"
        title="Colour scripts, kept with the project"
        description="Palettes show up in every colour picker in Studio, for you and your agents."
        action={{ label: "New palette", icon: "plus", variant: "secondary", onClick: () => void create() }}
      />
    );
  }

  const update = (p: Palette, colors: Swatch[], persist: boolean) => {
    setPaletteLocal(
      project,
      all.map((x) => (x.name === p.name ? { ...x, colors } : x)),
    );
    if (persist) void savePalette(project, p.name, colors);
  };

  return (
    <div className="lb-palettes">
      {rows.map((p) => (
        <PaletteCard
          key={p.id + p.name}
          palette={p}
          autoFocusName={fresh === p.name}
          isTaken={(name) => paletteTaken(all, name, p.id)}
          onColors={(c, persist) => update(p, c, persist)}
          onRename={async (to) => {
            // Keep the id: a rename the engine does in place keeps it too.
            setPaletteLocal(
              project,
              all.map((x) => (x.id === p.id ? { ...x, name: to } : x)),
            );
            await renamePalette(project, p, to, all);
          }}
          onDelete={async () => {
            setPaletteLocal(
              project,
              all.filter((x) => x.name !== p.name),
            );
            await deletePalette(project, p.name);
          }}
        />
      ))}
      {!filtered && (
        <div>
          <Button size="sm" variant="ghost" icon="plus" onClick={() => void create()}>
            New palette
          </Button>
        </div>
      )}
    </div>
  );
}

function PaletteCard({
  palette,
  isTaken,
  autoFocusName,
  onColors,
  onRename,
  onDelete,
}: {
  palette: Palette;
  /** True when another palette answers to this name (id, or name in any case). */
  isTaken: (name: string) => boolean;
  autoFocusName: boolean;
  onColors: (colors: Swatch[], persist: boolean) => void;
  onRename: (to: string) => Promise<void>;
  onDelete: () => Promise<void>;
}) {
  const [name, setName] = useState(palette.name);
  // Set by Escape so the blur that follows reverts instead of renaming.
  const cancelName = useRef(false);
  const [editing, setEditing] = useState<number | null>(null);
  const swatchEls = useRef<Array<HTMLButtonElement | null>>([]);
  const anchor = useRef<HTMLElement | null>(null);
  const clash = name.trim() !== palette.name && isTaken(name.trim());

  const commitName = () => {
    if (cancelName.current) {
      cancelName.current = false;
      setName(palette.name);
      return;
    }
    const to = name.trim();
    if (!to || clash) {
      setName(palette.name);
      return;
    }
    if (to !== palette.name) void onRename(to);
  };

  const open = (i: number) => {
    anchor.current = swatchEls.current[i] ?? null;
    setEditing(i);
  };

  const add = () => {
    const last = palette.colors[palette.colors.length - 1]?.color ?? "#808080";
    const next = [...palette.colors, { color: last }];
    onColors(next, true);
    // Open the new swatch once it has rendered.
    requestAnimationFrame(() => open(next.length - 1));
  };

  const setSwatch = (i: number, patch: Partial<Swatch>, persist: boolean) => {
    onColors(
      palette.colors.map((c, j) => (j === i ? { ...c, ...patch } : c)),
      persist,
    );
  };

  const remove = (i: number) => {
    setEditing(null);
    onColors(
      palette.colors.filter((_, j) => j !== i),
      true,
    );
  };

  const onSwatchKey = (e: KeyboardEvent<HTMLButtonElement>, i: number) => {
    if (e.key === "Delete" || e.key === "Backspace") {
      e.preventDefault();
      remove(i);
      swatchEls.current[Math.max(0, i - 1)]?.focus();
    } else if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
      e.preventDefault();
      const j = Math.min(palette.colors.length - 1, Math.max(0, i + (e.key === "ArrowRight" ? 1 : -1)));
      swatchEls.current[j]?.focus();
    }
  };

  const cur = editing != null ? palette.colors[editing] : null;

  return (
    <section className="lb-palette" aria-label={`Palette ${palette.name}`}>
      <header className="lb-palette__head">
        <TextInput
          size="sm"
          variant="sunken"
          className="lb-palette__name"
          value={name}
          invalid={clash}
          aria-label="Palette name"
          title={clash ? "Another palette has this name" : undefined}
          autoFocus={autoFocusName}
          onChange={(e) => setName(e.target.value)}
          onBlur={commitName}
          onKeyDown={(e) => {
            if (e.key === "Enter") (e.target as HTMLInputElement).blur();
            if (e.key === "Escape") {
              cancelName.current = true;
              setName(palette.name);
              (e.target as HTMLInputElement).blur();
            }
          }}
        />
        <span className="lb-dim mono">{palette.colors.length}</span>
        <Menu label={`${palette.name} options`} placement="bottom-end" trigger={<IconButton icon="more" label="Palette options" size="sm" noTooltip />}>
          <MenuItem icon="plus" onSelect={add}>
            Add colour
          </MenuItem>
          <MenuItem icon="trash" danger onSelect={() => void onDelete()}>
            Delete palette
          </MenuItem>
        </Menu>
      </header>
      <div className="lb-swatches" role="list" aria-label="Colours">
        {palette.colors.map((c, i) => (
          <button
            key={i}
            type="button"
            role="listitem"
            ref={(el) => {
              swatchEls.current[i] = el;
            }}
            className="lb-swatch"
            data-active={editing === i || undefined}
            style={{ ["--sw" as string]: c.color }}
            aria-label={`${c.name ? `${c.name}, ` : ""}${c.color}. Enter to edit, Delete to remove`}
            title={c.name ? `${c.name} · ${c.color}` : c.color}
            onClick={() => (editing === i ? setEditing(null) : open(i))}
            onKeyDown={(e) => onSwatchKey(e, i)}
          >
            <span className="lb-swatch__chip" />
            <span className="lb-swatch__label mono truncate">{c.name || c.color.replace(/^#/, "")}</span>
          </button>
        ))}
        <button type="button" className="lb-swatch lb-swatch--add" onClick={add} aria-label="Add colour" title="Add colour">
          +
        </button>
      </div>
      <PopoverSurface
        open={editing != null && cur != null}
        anchor={anchor}
        onClose={() => setEditing(null)}
        label="Edit colour"
        placement="bottom-start"
        joined={false}
        returnFocus={anchor.current}
      >
        {cur && editing != null && (
          <div className="lb-swatch-edit">
            <ColorPicker
              value={cur.color}
              alpha
              swatches={palette.colors.map((c) => c.color)}
              onChange={(hex) => setSwatch(editing, { color: hex }, false)}
              onCommit={(hex) => setSwatch(editing, { color: normalizeHex(hex) ?? hex }, true)}
            />
            <TextInput
              size="sm"
              placeholder="Name (optional)"
              aria-label="Colour name"
              defaultValue={cur.name ?? ""}
              key={`n${editing}`}
              onBlur={(e) => {
                const v = e.target.value.trim();
                if (v !== (cur.name ?? "")) setSwatch(editing, { name: v || undefined }, true);
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter") (e.target as HTMLInputElement).blur();
              }}
            />
            <div className="lb-swatch-edit__foot">
              <Button size="sm" variant="ghost" icon="trash" onClick={() => remove(editing)}>
                Remove
              </Button>
              <Button size="sm" onClick={() => setEditing(null)}>
                Done
              </Button>
            </div>
          </div>
        )}
      </PopoverSurface>
    </section>
  );
}
