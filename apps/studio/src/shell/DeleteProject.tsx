import { useEffect, useState, type FormEvent } from "react";
import { call } from "../lib/api";
import { closeSheet, toast, useCurrentProject, useUi } from "../lib/store";
import { refreshState } from "../lib/sync";
import { Button, Field, Sheet, TextInput } from "../ui";
import { errorLine, firstLine } from "./feedback";
import { forgetProjectReviews } from "./reviews";

/** Confirm sheet for `project {action:"delete", id}` (person only); opens on ui.sheet === "delete-project". */
export function DeleteProjectSheet() {
  const open = useUi((u) => u.sheet === "delete-project");
  const project = useCurrentProject();
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setTyped("");
    setBusy(false);
    setError(null);
  }, [open]);

  const matches = !!project && typed.trim() === project.name;

  const submit = async (e?: FormEvent) => {
    e?.preventDefault();
    if (!project || !matches || busy) return;
    setBusy(true);
    setError(null);
    try {
      const r = await call("project", { action: "delete", id: project.id });
      forgetProjectReviews(project.id);
      closeSheet();
      toast(firstLine(r.text, `Deleted ${project.name}`), { tone: "ok" });
      await refreshState();
    } catch (err) {
      setError(errorLine(err, "Could not delete the project"));
      setBusy(false);
    }
  };

  return (
    <Sheet
      open={open && !!project}
      onClose={closeSheet}
      size="sm"
      art={false}
      title="Delete project"
      description={project ? `“${project.name}” moves to the workspace trash with its scenes, library and exports.` : undefined}
      footer={
        <>
          <Button variant="ghost" onClick={closeSheet}>
            Cancel
          </Button>
          <Button variant="danger" loading={busy} disabled={!matches} onClick={() => void submit()}>
            Delete project
          </Button>
        </>
      }
    >
      <form onSubmit={(e) => void submit(e)}>
        <Field label="Type the project name to confirm" error={error ?? undefined}>
          <TextInput data-autofocus="" value={typed} placeholder={project?.name} onChange={(e) => setTyped(e.target.value)} autoComplete="off" spellCheck={false} />
        </Field>
        <button type="submit" hidden aria-hidden="true" tabIndex={-1} />
      </form>
    </Sheet>
  );
}
