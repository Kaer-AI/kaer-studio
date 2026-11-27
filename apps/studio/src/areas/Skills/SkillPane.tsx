/** Skills → reader / editor for one skill copy. */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Icon } from "../../icons";
import { ToolError } from "../../lib/api";
import { useHotkeys } from "../../lib/hotkeys";
import { toast } from "../../lib/store";
import { Badge, Button, Empty, GridLoader, IconButton, Markdown, ScrollArea, TextArea, Toggle } from "../../ui";
import { errorLine, firstLine, toastError } from "../../shell/feedback";
import { parseSkillMd, readSkill, readSkillFile, skillAction, updateSkill, validateSkillMd, type SkillDoc, type SkillIssue, type SkillSummary } from "./model";
import { ConfirmSheet } from "./SkillSheets";

const SOURCE_LABEL: Record<SkillSummary["source"], string> = { builtin: "Built-in", user: "Yours", project: "Project" };
const SKILL_MD = "SKILL.md";

/** Props for {@link SkillPane}. */
export interface SkillPaneProps {
  summary: SkillSummary;
  /** Bumps on `skills.changed` (re-read when not editing). */
  reloadTick: number;
  onDirty: (dirty: boolean) => void;
  onToggle: (enabled: boolean) => void;
  onCopied: (name: string) => void;
  onDeleted: () => void;
  onReveal?: () => void;
  /** A built-in skill has the same name (it takes over again after a delete). */
  overridesBuiltin?: boolean;
}

/** Reader + editor for one skill. */
export function SkillPane({ summary, reloadTick, onDirty, onToggle, onCopied, onDeleted, onReveal, overridesBuiltin = false }: SkillPaneProps) {
  const [doc, setDoc] = useState<SkillDoc | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [file, setFile] = useState(SKILL_MD);
  const [fileText, setFileText] = useState<string | null>(null);
  const [fileError, setFileError] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  const [serverIssue, setServerIssue] = useState<string | null>(null);
  /** The save was refused because SKILL.md changed since it was read. */
  const [stale, setStale] = useState(false);
  const [saving, setSaving] = useState(false);
  const [busy, setBusy] = useState<"copy" | "delete" | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const editingRef = useRef(false);
  editingRef.current = editing;

  const builtin = summary.source === "builtin";

  const load = useCallback(async () => {
    if (summary.shadowed) return;
    try {
      const d = await readSkill(summary.name);
      setDoc(d);
      setError(null);
    } catch (err) {
      setError(errorLine(err, "Could not read the skill"));
    }
  }, [summary.name, summary.shadowed]);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    if (reloadTick > 0 && !editingRef.current) void load();
  }, [reloadTick, load]);

  useEffect(() => {
    if (file === SKILL_MD) {
      setFileText(null);
      setFileError(null);
      return undefined;
    }
    let live = true;
    setFileText(null);
    setFileError(null);
    readSkillFile(summary.name, file)
      .then((t) => live && setFileText(t))
      .catch((err) => live && setFileError(errorLine(err, "Could not read the file")));
    return () => {
      live = false;
    };
  }, [file, summary.name]);

  const dirty = editing && !!doc && draft !== doc.raw;
  useEffect(() => onDirty(dirty), [dirty, onDirty]);

  const issues: SkillIssue[] = useMemo(() => (editing ? validateSkillMd(draft, summary.name) : []), [editing, draft, summary.name]);

  /** After a refused save: read SKILL.md again and edit that (the old draft is dropped). */
  const loadCurrent = async () => {
    try {
      const d = await readSkill(summary.name);
      setDoc(d);
      setDraft(d.raw);
      setStale(false);
      setServerIssue(null);
    } catch (err) {
      setServerIssue(errorLine(err, "Could not read the skill"));
    }
  };

  const startEdit = () => {
    if (!doc) return;
    setDraft(doc.raw);
    setStale(false);
    setServerIssue(null);
    setFile(SKILL_MD);
    setEditing(true);
  };

  const cancelEdit = () => {
    setEditing(false);
    setStale(false);
    setServerIssue(null);
    onDirty(false);
  };

  const save = async () => {
    if (!doc || saving) return;
    if (issues.length > 0) return;
    setSaving(true);
    setServerIssue(null);
    try {
      const text = await updateSkill(summary.name, parseSkillMd(draft), doc.rev);
      toast(firstLine(text, `Saved ${summary.name}`), { tone: "ok" });
      setEditing(false);
      onDirty(false);
      await load();
    } catch (err) {
      if (err instanceof ToolError && err.code === "conflict" && err.at === "rev") {
        setStale(true);
        setServerIssue("SKILL.md changed on disk since you opened it (another editor or an agent). Load the current text and apply your change again.");
      } else {
        setServerIssue(err instanceof ToolError ? `${err.at ? `${err.at}: ` : ""}${errorLine(err)}` : errorLine(err, "Could not save"));
      }
    } finally {
      setSaving(false);
    }
  };

  useHotkeys({ "mod+s": () => void save() }, { enabled: editing, inputs: true });

  const customise = async () => {
    setBusy("copy");
    try {
      const text = await skillAction("copy", summary.name);
      toast(firstLine(text, `Copied ${summary.name} to your skills`), { tone: "ok" });
      onCopied(summary.name);
    } catch (err) {
      toastError(err, "Could not copy the skill");
    } finally {
      setBusy(null);
    }
  };

  const remove = async () => {
    setBusy("delete");
    try {
      const text = await skillAction("delete", summary.name, { scope: summary.source });
      toast(firstLine(text, `Deleted ${summary.name}`), { tone: "ok" });
      setConfirmDelete(false);
      onDeleted();
    } catch (err) {
      toastError(err, "Could not delete the skill");
    } finally {
      setBusy(null);
    }
  };

  const files = [SKILL_MD, ...(doc?.files ?? summary.files).filter((f) => f !== SKILL_MD)];

  return (
    <div className="sk-pane">
      <header className="sk-pane__head">
        <div className="sk-pane__title">
          <h1 className="sk-pane__name mono">{summary.name}</h1>
          <Badge tone={builtin ? "neutral" : "accent"} outline={builtin}>
            {SOURCE_LABEL[summary.source]}
          </Badge>
          {summary.shadowed && <Badge outline>shadowed</Badge>}
          <span className="sk-pane__spacer" />
          {!editing && (
            <>
              <Toggle checked={summary.enabled} onChange={onToggle} label={summary.enabled ? "Enabled" : "Disabled"} aria-label={`${summary.enabled ? "Disable" : "Enable"} ${summary.name}`} />
              {builtin ? (
                <Button size="sm" variant="secondary" icon="copy" loading={busy === "copy"} onClick={() => void customise()} disabled={summary.shadowed}>
                  Customise
                </Button>
              ) : (
                <Button size="sm" variant="secondary" icon="pen" onClick={startEdit} disabled={!doc || summary.shadowed}>
                  Edit
                </Button>
              )}
              {onReveal && <IconButton icon="folder" label="Show in Finder" size="sm" onClick={onReveal} />}
              {!builtin && <IconButton icon="trash" label={`Delete ${summary.name}`} size="sm" onClick={() => setConfirmDelete(true)} />}
            </>
          )}
          {editing && (
            <>
              {dirty && <span className="sk-pane__dirty">Unsaved</span>}
              <Button size="sm" variant="ghost" onClick={cancelEdit}>
                Cancel
              </Button>
              <Button size="sm" variant="primary" kbd="mod+s" loading={saving} disabled={issues.length > 0 || !dirty} onClick={() => void save()}>
                Save
              </Button>
            </>
          )}
        </div>
        {summary.description && <p className="sk-pane__desc">{summary.description}</p>}
        {summary.tags.length > 0 && (
          <div className="sk-pane__tags">
            {summary.tags.map((t) => (
              <Badge key={t} outline>
                {t}
              </Badge>
            ))}
          </div>
        )}
      </header>

      {summary.shadowed ? (
        <Empty size="sm" icon="layers" title="Shadowed by another copy" description="A copy with the same name in Yours or Project takes precedence; agents read that one." />
      ) : error && !doc ? (
        <Empty size="sm" icon="warning" title="Couldn’t read this skill" description={error} action={{ label: "Try again", icon: "refresh", variant: "secondary", onClick: () => void load() }} />
      ) : !doc ? (
        <div className="sk-center">
          <GridLoader label="Loading skill" />
        </div>
      ) : editing ? (
        <div className="sk-editor">
          <TextArea
            className="sk-editor__text sk-mono"
            aria-label={`Edit ${SKILL_MD} of ${summary.name}`}
            aria-invalid={issues.length > 0 || !!serverIssue}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            spellCheck={false}
            autoFocus
          />
          {(issues.length > 0 || serverIssue) && (
            <ul className="sk-issues" role="alert">
              {issues.map((i) => (
                <li key={i.message}>
                  <Icon name="warning" size={12} />
                  {i.line != null && <span className="mono">L{i.line}</span>}
                  <span>{i.message}</span>
                </li>
              ))}
              {serverIssue && (
                <li>
                  <Icon name="warning" size={12} />
                  <span>{serverIssue}</span>
                  {stale && (
                    <Button size="sm" variant="secondary" className="sk-issues__action" onClick={() => void loadCurrent()}>
                      Load current text
                    </Button>
                  )}
                </li>
              )}
            </ul>
          )}
        </div>
      ) : (
        <div className="sk-reader">
          {files.length > 1 && (
            <nav className="sk-files" aria-label="Files">
              {files.map((f) => (
                <button key={f} type="button" className="sk-file mono" aria-current={f === file ? "true" : undefined} onClick={() => setFile(f)}>
                  <Icon name={f === SKILL_MD ? "skills" : "copy"} size={12} />
                  <span className="truncate" title={f}>
                    {f}
                  </span>
                </button>
              ))}
            </nav>
          )}
          <ScrollArea className="sk-reader__body">
            <div className="sk-reader__inner selectable">
              {file === SKILL_MD ? (
                <Markdown source={doc.raw || doc.body} />
              ) : fileError ? (
                <p className="sk-file-error">{fileError}</p>
              ) : fileText == null ? (
                <GridLoader label="Loading file" />
              ) : /\.(md|markdown)$/i.test(file) ? (
                <Markdown source={fileText} />
              ) : (
                <pre className="sk-pre mono">{fileText}</pre>
              )}
            </div>
          </ScrollArea>
        </div>
      )}

      <ConfirmSheet
        open={confirmDelete}
        title={`Delete ${summary.name}?`}
        description={
          (summary.source === "project" ? "Removes the skill folder from this project." : "Removes the skill from your skills folder.") +
          (overridesBuiltin ? " The built-in with the same name takes over again." : "")
        }
        confirm="Delete skill"
        danger
        busy={busy === "delete"}
        onClose={() => setConfirmDelete(false)}
        onConfirm={() => void remove()}
      />
    </div>
  );
}
