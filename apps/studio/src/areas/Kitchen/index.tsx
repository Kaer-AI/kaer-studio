/**
 * Kitchen (#/kitchen, not in the rail): every UI primitive in light and dark,
 * side by side, for visual review. Not a product surface.
 */
import { useState, type ReactNode } from "react";
import { Icon, ICON_NAMES, KaerMark } from "../../icons";
import { toast } from "../../lib/store";
import {
  Badge,
  Button,
  ColorField,
  ContextMenu,
  Dot,
  Empty,
  Field,
  GridLoader,
  IconButton,
  Kbd,
  ListRow,
  Markdown,
  Menu,
  MenuItem,
  MenuSection,
  MenuSeparator,
  NumberField,
  Popover,
  PresenceChip,
  ScrollArea,
  Segmented,
  Select,
  Sheet,
  Slider,
  SplitView,
  Tabs,
  TextArea,
  TextInput,
  Toggle,
  Tooltip,
} from "../../ui";
import "./kitchen.css";

const SAMPLE_MD = `## Rooftop chase

Hana runs to the **edge** and *hesitates*. Use \`ease-out\` on the run, then a ~~short~~ hold.

1. Block in the skyline
2. Paint the sky gradient
   - warm at the horizon
   - cool at the top
3. Ink Hana on twos

> Keep the camera low; the city should feel tall.

| shot | frames | status |
|---|---:|:---:|
| 01 | 72 | wip |
| 02 | 48 | review |

\`\`\`json
{ "preset": "move", "target": "hana", "from": [200, 600], "to": [900, 600] }
\`\`\`

See <https://example.com/docs> or [the guide](https://example.com). <b>HTML stays text.</b>`;

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="ks">
      <h3 className="ks__title">{title}</h3>
      {children}
    </section>
  );
}

function Column({ theme }: { theme: "light" | "dark" }) {
  const [seg, setSeg] = useState<"vector" | "paint" | "both">("vector");
  const [tab, setTab] = useState("inspect");
  const [on, setOn] = useState(true);
  const [x, setX] = useState(960);
  const [rot, setRot] = useState(12.5);
  const [op, setOp] = useState(0.8);
  const [blend, setBlend] = useState<string>("normal");
  const [color, setColor] = useState("#0b9d89");
  const [fill, setFill] = useState("#ffb88c80");
  const [sheet, setSheet] = useState(false);
  const [sel, setSel] = useState("hana");
  const [text, setText] = useState("Rooftop");

  return (
    <div className="kitchen__col" data-theme={theme}>
      <div className="kitchen__theme">{theme}</div>

      <Section title="Icons">
        <div className="ks__icons">
          {ICON_NAMES.map((n) => (
            <div key={n} className="ks__icon" title={n}>
              <Icon name={n} />
              <span>{n}</span>
            </div>
          ))}
        </div>
        <div className="ks__row" style={{ marginTop: 12 }}>
          <KaerMark size={28} label="Kaer" />
          <Icon name="sparkle" size={18} />
          <Icon name="brush" size={20} />
          <Icon name="film" size={24} />
        </div>
      </Section>

      <Section title="Buttons">
        <div className="ks__row">
          <Button variant="primary">Primary</Button>
          <Button variant="accent" icon="sparkle">
            Generate
          </Button>
          <Button variant="secondary" icon="export">
            Export
          </Button>
          <Button variant="ghost">Ghost</Button>
          <Button variant="danger" icon="trash">
            Delete
          </Button>
        </div>
        <div className="ks__row">
          <Button variant="primary" size="sm">
            Small
          </Button>
          <Button variant="accent" size="sm" loading>
            Rendering
          </Button>
          <Button variant="secondary" size="sm" iconRight="chevron-down">
            Menu
          </Button>
          <Button variant="ghost" size="sm" kbd="mod+z" icon="undo">
            Undo
          </Button>
          <Button variant="secondary" size="sm" disabled>
            Disabled
          </Button>
        </div>
        <div className="ks__row">
          <IconButton icon="select" label="Select" shortcut="v" active />
          <IconButton icon="pen" label="Pen" shortcut="p" />
          <IconButton icon="brush" label="Brush" shortcut="b" />
          <IconButton icon="onion" label="Onion skin" tone="accent" active />
          <IconButton icon="play" label="Play" shortcut="space" />
          <IconButton icon="more" label="More" size="sm" />
          <IconButton icon="trash" label="Delete" disabled />
        </div>
      </Section>

      <Section title="Segmented · Tabs · Toggle · Kbd">
        <div className="ks__row">
          <Segmented
            label="Layer kind"
            value={seg}
            onChange={setSeg}
            options={[
              { value: "vector", label: "Vector" },
              { value: "paint", label: "Paint" },
              { value: "both", label: "Both" },
            ]}
          />
          <Segmented
            label="Align"
            size="sm"
            value={seg}
            onChange={setSeg}
            options={[
              { value: "vector", icon: "rect", title: "Rectangle" },
              { value: "paint", icon: "brush", title: "Brush" },
              { value: "both", icon: "layers", title: "Layers" },
            ]}
          />
          <Toggle checked={on} onChange={setOn} label="Snap" />
          <Kbd combo="mod+k" />
          <Kbd combo="mod+shift+z" />
          <Kbd>Esc</Kbd>
        </div>
        <div className="ks__box" style={{ marginTop: 12 }}>
          <Tabs
            id={`k-tabs-${theme}`}
            value={tab}
            onChange={setTab}
            items={[
              { value: "inspect", label: "Inspect" },
              { value: "assistant", label: "Assistant" },
              { value: "history", label: "History", count: 41 },
            ]}
          />
          <div style={{ padding: 12, fontSize: 12, color: "var(--text-3)" }}>Panel: {tab}</div>
        </div>
      </Section>

      <Section title="Fields">
        <div className="ks__grid2">
          <Field label="Name" hint="Ids are made from names.">
            <TextInput value={text} onChange={(e) => setText(e.target.value)} />
          </Field>
          <Field label="Search">
            <TextInput icon="search" placeholder="Find a layer" variant="sunken" />
          </Field>
          <Field label="Position">
            <div style={{ display: "flex", gap: 6 }}>
              <NumberField label="X" value={x} onChange={setX} unit="px" aria-label="X" />
              <NumberField label="R" value={rot} onChange={setRot} step={0.5} unit="°" aria-label="Rotation" />
            </div>
          </Field>
          <Field label="Opacity">
            <Slider value={op} onChange={setOp} aria-label="Opacity" showValue={(v) => `${Math.round(v * 100)}%`} />
          </Field>
          <Field label="Blend">
            <Select
              aria-label="Blend"
              value={blend}
              onChange={setBlend}
              options={[
                { value: "normal", label: "Normal" },
                { value: "multiply", label: "Multiply", group: "Darken" },
                { value: "darken", label: "Darken", group: "Darken" },
                { value: "screen", label: "Screen", group: "Lighten" },
                { value: "lighten", label: "Lighten", group: "Lighten" },
                { value: "overlay", label: "Overlay", group: "Contrast" },
              ]}
            />
          </Field>
          <Field label="Fill" error={color.length < 4 ? "Invalid colour" : undefined}>
            <ColorField value={color} onChange={setColor} aria-label="Fill colour" />
          </Field>
          <Field label="Shadow colour">
            <ColorField value={fill} onChange={setFill} size="sm" aria-label="Shadow colour" />
          </Field>
          <Field label="Small">
            <NumberField label="W" value={x} onChange={setX} size="sm" aria-label="Width" min={0} />
          </Field>
        </div>
        <div style={{ marginTop: 12 }}>
          <Field label="Notes">
            <TextArea autoResize placeholder="Shot notes, dialogue, camera…" />
          </Field>
        </div>
      </Section>

      <Section title="Menu · Popover · Context menu · Tooltip">
        <div className="ks__row">
          <Menu
            label="Layer"
            trigger={
              <Button variant="secondary" size="sm" iconRight="chevron-down">
                Layer
              </Button>
            }
          >
            <MenuSection label="Edit">
              <MenuItem icon="copy" shortcut="mod+d">
                Duplicate
              </MenuItem>
              <MenuItem icon="group" shortcut="mod+g">
                Group
              </MenuItem>
              <MenuItem icon="lock" shortcut="mod+l">
                Lock
              </MenuItem>
            </MenuSection>
            <MenuSection label="Arrange">
              <MenuItem hint="⇧]">Bring to front</MenuItem>
              <MenuItem hint="⇧[">Send to back</MenuItem>
            </MenuSection>
            <MenuSeparator />
            <MenuItem icon="trash" danger shortcut="backspace">
              Delete
            </MenuItem>
          </Menu>
          <Menu label="More" placement="bottom-end" trigger={<IconButton icon="more" label="More" noTooltip />}>
            <MenuItem checked={sel === "hana"} onSelect={() => setSel("hana")}>
              Hana
            </MenuItem>
            <MenuItem checked={sel === "sky"} onSelect={() => setSel("sky")}>
              Sky
            </MenuItem>
            <MenuItem disabled>Disabled</MenuItem>
          </Menu>
          <Popover
            label="Grid"
            trigger={
              <Button variant="ghost" size="sm" icon="grid">
                Grid
              </Button>
            }
          >
            <div style={{ display: "grid", gap: 10, width: 220 }}>
              <Toggle checked={on} onChange={setOn} label="Show grid" />
              <Field label="Step" inline>
                <NumberField value={16} onChange={() => undefined} unit="px" size="sm" aria-label="Grid step" />
              </Field>
            </div>
          </Popover>
          <Tooltip label="Onion skin" shortcut="alt+o">
            <Button variant="ghost" size="sm" icon="onion">
              Hover me
            </Button>
          </Tooltip>
        </div>
        <div style={{ marginTop: 12 }}>
          <ContextMenu
            label="Canvas"
            menu={
              <>
                <MenuItem icon="plus">New layer</MenuItem>
                <MenuItem icon="paint-layer">New paint layer</MenuItem>
                <MenuSeparator />
                <MenuItem icon="grid">Toggle grid</MenuItem>
              </>
            }
          >
            <div className="ks__ctx" tabIndex={0}>
              Right-click here (or Shift+F10)
            </div>
          </ContextMenu>
        </div>
      </Section>

      <Section title="Loaders · Badges · Dots · Presence · Toasts">
        <div className="ks__row">
          <GridLoader />
          <GridLoader size={16} />
          <GridLoader size={24} color="var(--text-3)" />
          <Badge>still</Badge>
          <Badge tone="accent">wip</Badge>
          <Badge tone="ok">done</Badge>
          <Badge tone="warn">review</Badge>
          <Badge tone="danger">failed</Badge>
          <Badge mono outline>
            rev 41
          </Badge>
        </div>
        <div className="ks__row">
          <Dot tone="ok" label="online" />
          <Dot tone="warn" />
          <Dot tone="danger" />
          <Dot tone="accent" />
          <Dot tone="idle" />
          <Dot color="#7c3aed" size={8} />
          <PresenceChip name="Claude Code" color="#0b9d89" state="active" activity="painting the sky on shot-02" />
          <PresenceChip name="Cursor" color="#d97706" state="idle" />
          <PresenceChip name="Assistant" color="#7c3aed" state="active" compact />
        </div>
        <div className="ks__row">
          <Button size="sm" variant="secondary" onClick={() => toast("Saved checkpoint “before lighting pass”")}>
            Toast
          </Button>
          <Button size="sm" variant="secondary" onClick={() => toast("Export queued: shot-01.mp4", { tone: "accent", action: { label: "View", run: () => undefined } })}>
            Toast with action
          </Button>
          <Button size="sm" variant="secondary" onClick={() => toast("conflict: scene moved to rev 42", { tone: "danger" })}>
            Error toast
          </Button>
        </div>
      </Section>

      <Section title="List rows · Scroll area · Splitter">
        <div className="ks__box" style={{ height: 220 }}>
          <SplitView id={`kitchen.split.${theme}`} side="start" defaultSize={200} min={140} max={320} pane={<LayerList sel={sel} onSel={setSel} />}>
            <Empty size="sm" title="Stage" description="Drag the hairline. Arrow keys work when it has focus." />
          </SplitView>
        </div>
      </Section>

      <Section title="Empty state · Sheet">
        <div className="ks__box" style={{ height: 240 }}>
          <Empty icon="board" title="Every shot, in story order" description="Shots appear here as cards." action={{ label: "New shot", icon: "plus", onClick: () => setSheet(true) }} />
        </div>
        <Sheet
          open={sheet}
          onClose={() => setSheet(false)}
          title="New shot"
          description="Shots are timed scenes; they play in storyboard order."
          footer={
            <>
              <Button variant="ghost" onClick={() => setSheet(false)}>
                Cancel
              </Button>
              <Button variant="accent" onClick={() => setSheet(false)}>
                Create shot
              </Button>
            </>
          }
        >
          <div style={{ display: "grid", gap: 12 }}>
            <Field label="Name">
              <TextInput data-autofocus="" placeholder="Shot 04" />
            </Field>
            <Field label="Duration">
              <NumberField value={72} onChange={() => undefined} unit="f" aria-label="Duration" />
            </Field>
            <Field label="Blend">
              <Select aria-label="Blend" value={blend} onChange={setBlend} options={[{ value: "normal", label: "Normal" }, { value: "multiply", label: "Multiply" }]} />
            </Field>
          </div>
        </Sheet>
      </Section>

      <Section title="Markdown">
        <Markdown source={SAMPLE_MD} />
      </Section>
    </div>
  );
}

function LayerList({ sel, onSel }: { sel: string; onSel: (id: string) => void }) {
  const rows = [
    { id: "sky", name: "sky", icon: "rect" as const, depth: 0 },
    { id: "city", name: "city", icon: "group" as const, depth: 0 },
    { id: "tower", name: "tower", icon: "path" as const, depth: 1 },
    { id: "hana", name: "hana", icon: "group" as const, depth: 0, agent: "#0b9d89" },
    { id: "mouth", name: "mouth", icon: "group" as const, depth: 1 },
    { id: "paint", name: "underpaint", icon: "paint-layer" as const, depth: 0, hidden: true },
    { id: "ref", name: "reference.png", icon: "image" as const, depth: 0 },
    { id: "title", name: "title", icon: "text" as const, depth: 0 },
  ];
  return (
    <ScrollArea fade style={{ height: "100%", padding: 4 }} role="tree" aria-label="Layers">
      {rows.map((r) => (
        <ListRow
          key={r.id}
          role="treeitem"
          size="sm"
          indent={r.depth}
          selected={sel === r.id}
          muted={r.hidden}
          onClick={() => onSel(r.id)}
          leading={<Icon name={r.icon} size={14} />}
          trailing={r.agent ? <Dot color={r.agent} /> : <Icon name={r.hidden ? "eye-off" : "eye"} size={14} />}
          trailingOnHover={!r.agent && !r.hidden}
        >
          {r.name}
        </ListRow>
      ))}
    </ScrollArea>
  );
}

/** Kitchen route. */
export default function Kitchen() {
  return (
    <div className="kitchen">
      <div className="kitchen__head">
        <h1 className="kitchen__title">Kitchen</h1>
        <span className="kitchen__sub">Every primitive, light and dark. Dev only (#/kitchen).</span>
      </div>
      <div className="kitchen__cols">
        <Column theme="light" />
        <Column theme="dark" />
      </div>
    </div>
  );
}
