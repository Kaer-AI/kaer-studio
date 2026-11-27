/** Skills sheets: New skill, Import folder, Delete / discard confirmations. */
import { useEffect, useState, type FormEvent } from "react";
import { Button, Field, Segmented, Sheet, TextArea, TextInput } from "../../ui";
import { errorLine } from "../../shell/feedback";
import { createSkill, importSkill, NAME_RE, toSkillName, withTitle } from "./model";

const STARTER = `## When to use

## Steps
1.

## Tips
`;

/** New skill sheet → `skills create {name, description, body}`. Calls onDone(name) on success. */
export function NewSkillSheet({ open, onClose, onDone }: { open: boolean; onClose: () => void; onDone: (name: string, text: string) => void }) {
  const [name, setName] = useState("");
  const [nameTouched, setNameTouched] = useState(false);
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [body, setBody] = useState(STARTER);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setName("");
    setNameTouched(false);
    setTitle("");
    setDescription("");
    setBody(STARTER);
    setBusy(false);
    setError(null);
  }, [open]);

  const finalName = nameTouched ? name : toSkillName(title);
  const nameError = finalName && !NAME_RE.test(finalName) ? "Use a-z, 0-9 and single dashes" : undefined;
  const ready = !!finalName && !nameError && description.trim().length > 0;

  const submit = async (e?: FormEvent) => {
    e?.preventDefault();
    if (!ready || busy) return;
    setBusy(true);
    setError(null);
    try {
      const text = await createSkill(finalName, description.trim(), withTitle(title, body));
      onDone(finalName, text);
    } catch (err) {
      setError(errorLine(err, "Could not create the skill"));
      setBusy(false);
    }
  };

  return (
    <Sheet
      open={open}
      onClose={onClose}
      title="New skill"
      description="A reusable technique agents read before that kind of work. Saved to your skills."
      art="new-skill"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="accent" loading={busy} disabled={!ready} onClick={() => void submit()}>
            Create skill
          </Button>
        </>
      }
    >
      <form
        className="sk-form"
        onSubmit={(e) => void submit(e)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) void submit();
        }}
      >
        <Field label="Title">
          <TextInput data-autofocus="" value={title} placeholder="Neon signs at night" onChange={(e) => setTitle(e.target.value)} maxLength={80} />
        </Field>
        <Field label="Name" hint="Folder and id, kebab-case" error={nameError}>
          <TextInput
            mono
            value={finalName}
            placeholder="neon-signs"
            onChange={(e) => {
              setNameTouched(true);
              setName(e.target.value);
            }}
            maxLength={64}
            spellCheck={false}
          />
        </Field>
        <Field label="Description" hint="One line saying when to use it">
          <TextInput value={description} placeholder="How to paint glowing neon in this studio" onChange={(e) => setDescription(e.target.value)} maxLength={1024} />
        </Field>
        <Field label="Body" error={error ?? undefined}>
          <TextArea className="sk-mono" value={body} rows={8} onChange={(e) => setBody(e.target.value)} spellCheck={false} />
        </Field>
        <button type="submit" hidden aria-hidden="true" tabIndex={-1} />
      </form>
    </Sheet>
  );
}

/** Import sheet → `skills import {path, scope}`. */
export function ImportSkillSheet({ open, onClose, onDone, hasProject }: { open: boolean; onClose: () => void; onDone: (name: string | undefined, text: string) => void; hasProject: boolean }) {
  const [path, setPath] = useState("");
  const [scope, setScope] = useState<"user" | "project">("user");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setPath("");
    setScope("user");
    setBusy(false);
    setError(null);
  }, [open]);

  const submit = async (e?: FormEvent) => {
    e?.preventDefault();
    if (!path.trim() || busy) return;
    setBusy(true);
    setError(null);
    try {
      const r = await importSkill(path.trim(), scope);
      onDone(r.name, r.text);
    } catch (err) {
      setError(errorLine(err, "Could not import that folder"));
      setBusy(false);
    }
  };

  return (
    <Sheet
      open={open}
      onClose={onClose}
      size="sm"
      art={false}
      title="Import a skill"
      description="A folder with a SKILL.md (front matter name and description) and any reference files."
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" loading={busy} disabled={!path.trim()} onClick={() => void submit()}>
            Import
          </Button>
        </>
      }
    >
      <form className="sk-form" onSubmit={(e) => void submit(e)}>
        <Field label="Folder path" error={error ?? undefined}>
          <TextInput data-autofocus="" mono value={path} placeholder="/Users/you/skills/neon-signs" onChange={(e) => setPath(e.target.value)} spellCheck={false} />
        </Field>
        <Field label="Save to">
          <Segmented<"user" | "project">
            label="Save to"
            value={scope}
            onChange={setScope}
            options={[
              { value: "user", label: "Your skills" },
              { value: "project", label: "This project", disabled: !hasProject },
            ]}
          />
        </Field>
        <button type="submit" hidden aria-hidden="true" tabIndex={-1} />
      </form>
    </Sheet>
  );
}

/** A small yes/no confirmation sheet. */
export function ConfirmSheet({
  open,
  title,
  description,
  confirm,
  danger,
  busy,
  onConfirm,
  onClose,
}: {
  open: boolean;
  title: string;
  description: string;
  confirm: string;
  danger?: boolean;
  busy?: boolean;
  onConfirm: () => void;
  onClose: () => void;
}) {
  return (
    <Sheet
      open={open}
      onClose={onClose}
      size="sm"
      art={false}
      title={title}
      description={description}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant={danger ? "danger" : "primary"} loading={busy} onClick={onConfirm} data-autofocus="">
            {confirm}
          </Button>
        </>
      }
    />
  );
}
