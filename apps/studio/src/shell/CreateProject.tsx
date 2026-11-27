import { useEffect, useState, type FormEvent } from "react";
import { Icon, type IconName } from "../icons";
import { ToolError } from "../lib/api";
import { navigate } from "../lib/router";
import { closeSheet, useUi } from "../lib/store";
import { createProject, type ProjectTemplate } from "../lib/sync";
import { Button, Field, Kbd, Segmented, Sheet, TextInput } from "../ui";

/** Template choices (docs/TOOLS.md, project create). */
export const TEMPLATES: ReadonlyArray<{ id: ProjectTemplate; name: string; desc: string; icon: IconName; size: SizeKey }> = [
  { id: "blank", name: "Blank", desc: "One empty still", icon: "rect", size: "1920x1080" },
  { id: "painting", name: "Painting", desc: "Canvas with a paint layer", icon: "brush", size: "2048x1536" },
  { id: "anime", name: "Anime short", desc: "Character sheet + 3 shots", icon: "film", size: "1920x1080" },
  { id: "storyboard", name: "Storyboard", desc: "Six empty shots", icon: "board", size: "1920x1080" },
];

type SizeKey = "1920x1080" | "2048x1536" | "1080x1920";

const SIZES: ReadonlyArray<{ value: SizeKey; label: string }> = [
  { value: "1920x1080", label: "1920×1080" },
  { value: "2048x1536", label: "2048×1536" },
  { value: "1080x1920", label: "1080×1920" },
];

const FPS = [
  { value: "12", label: "12" },
  { value: "24", label: "24" },
  { value: "30", label: "30" },
] as const;

let presetTemplate: ProjectTemplate | null = null;

/** Open the create-project sheet with a template preselected. */
export function presetCreateTemplate(t: ProjectTemplate): void {
  presetTemplate = t;
}

/** The "New project" sheet (ui.sheet === "create-project"). Calls `project {action:"create"}`. */
export function CreateProjectSheet() {
  const open = useUi((u) => u.sheet === "create-project");
  const [name, setName] = useState("");
  const [template, setTemplate] = useState<ProjectTemplate>("anime");
  const [size, setSize] = useState<SizeKey>("1920x1080");
  const [sizeTouched, setSizeTouched] = useState(false);
  const [fps, setFps] = useState<"12" | "24" | "30">("24");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    const t = presetTemplate ?? "anime";
    presetTemplate = null;
    setName("");
    setTemplate(t);
    setSize(TEMPLATES.find((x) => x.id === t)?.size ?? "1920x1080");
    setSizeTouched(false);
    setFps("24");
    setError(null);
    setBusy(false);
  }, [open]);

  const pickTemplate = (t: ProjectTemplate) => {
    setTemplate(t);
    if (!sizeTouched) setSize(TEMPLATES.find((x) => x.id === t)?.size ?? "1920x1080");
  };

  const submit = async (e?: FormEvent) => {
    e?.preventDefault();
    if (busy) return;
    const finalName = name.trim() || "Untitled project";
    const [w, h] = size.split("x").map(Number);
    setBusy(true);
    setError(null);
    try {
      await createProject({ name: finalName, template, width: w, height: h, fps: Number(fps) });
      closeSheet();
      navigate(template === "storyboard" ? "board" : "studio");
    } catch (err) {
      setError(err instanceof ToolError ? `${err.message}${err.hint ? ` — ${err.hint}` : ""}` : "Could not create the project.");
      setBusy(false);
    }
  };

  return (
    <Sheet
      open={open}
      onClose={closeSheet}
      title="New project"
      description="A project holds scenes, a library and a film. Agents start where you are."
      art="new-project"
      footerNote={
        <>
          <Kbd combo="mod+enter" /> to create
        </>
      }
      footer={
        <>
          <Button variant="ghost" onClick={closeSheet}>
            Cancel
          </Button>
          <Button variant="accent" loading={busy} onClick={() => void submit()}>
            Create project
          </Button>
        </>
      }
    >
      <form
        className="create-form"
        onSubmit={(e) => void submit(e)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) void submit();
        }}
      >
        <Field label="Name" error={error ?? undefined}>
          <TextInput data-autofocus="" placeholder="Untitled project" value={name} onChange={(e) => setName(e.target.value)} maxLength={80} />
        </Field>
        <Field label="Template">
          <div className="create-form__templates" role="radiogroup" aria-label="Template">
            {TEMPLATES.map((t) => (
              <button key={t.id} type="button" role="radio" aria-checked={template === t.id} className="template-card" onClick={() => pickTemplate(t.id)}>
                <span className="template-card__thumb">
                  <Icon name={t.icon} size={18} />
                </span>
                <span className="template-card__name">{t.name}</span>
                <span className="template-card__desc">{t.desc}</span>
              </button>
            ))}
          </div>
        </Field>
        <div className="create-form__row">
          <Field label="Size">
            <Segmented
              label="Size"
              full
              value={size}
              onChange={(v) => {
                setSize(v);
                setSizeTouched(true);
              }}
              options={SIZES}
            />
          </Field>
          <Field label="FPS">
            <Segmented label="Frames per second" value={fps} onChange={setFps} options={FPS} />
          </Field>
        </div>
        <button type="submit" hidden aria-hidden="true" tabIndex={-1} />
      </form>
    </Sheet>
  );
}
