/**
 * Skills data: tolerant parsing of `skills` tool results and the person's
 * actions (update, enable/disable, copy, delete, import, create).
 *
 * Shapes relied on (all optional, parsed tolerantly):
 * - `skills list` data: `{skills: {builtin: [...], user: [...], project: [...]}}`
 *   (a flat `[...]` or `{skills: [...]}` is accepted too) of rows
 *   `{name, description, source: builtin|user|project, enabled, shadowed, path, files, tags}`,
 *   where `files` is a count; only `read` names the files.
 * - `skills read {name}` data: the skill (or `{skill: …}`), summary fields
 *   flattened or under `summary`, plus `body` and `raw` (whole SKILL.md).
 * - `skills file {name, path}` data: `{content}` / `{text}` / a string, else the result text.
 */
import { call } from "../../lib/api";
import { isRecord, listOf, objectOf, str } from "../../shell/feedback";

/** Where a skill comes from. */
export type SkillSource = "builtin" | "user" | "project";

/** One row of the list. */
export interface SkillSummary {
  name: string;
  description: string;
  source: SkillSource;
  enabled: boolean;
  shadowed: boolean;
  path?: string;
  /** Extra file names; empty for list rows, which only count them. */
  files: string[];
  tags: string[];
  /** Revision of its SKILL.md: an update with it is refused when the file changed since. */
  rev?: string;
}

/** A skill folder that could not be loaded (from `skills list` `data.problems`). */
export interface SkillProblem {
  folder: string;
  source: SkillSource;
  message: string;
  hint?: string;
  at?: string;
  /** Where it is (the person only). */
  path?: string;
}

/** The list and the folders that could not be loaded. */
export interface SkillList {
  skills: SkillSummary[];
  problems: SkillProblem[];
}

/** A skill opened in the reader. */
export interface SkillDoc extends SkillSummary {
  body: string;
  /** The whole SKILL.md (front matter + body). */
  raw: string;
}

/** Stable key of a skill copy. */
export function skillKey(s: { name: string; source: SkillSource }): string {
  return `${s.source}:${s.name}`;
}

function toSource(v: unknown): SkillSource {
  const s = typeof v === "string" ? v.toLowerCase().replace(/[-_ ]/g, "") : "";
  if (s === "user" || s === "yours") return "user";
  if (s === "project") return "project";
  return "builtin";
}

function strings(v: unknown): string[] {
  return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
}

/** Normalise a SkillSummary. */
export function toSummary(raw: unknown): SkillSummary | null {
  if (!isRecord(raw)) return null;
  const src = isRecord(raw.summary) ? { ...raw.summary, ...raw } : raw;
  const name = str(src.name);
  if (!name) return null;
  return {
    name,
    description: str(src.description) ?? "",
    source: toSource(src.source ?? src.scope),
    enabled: src.enabled !== false,
    shadowed: src.shadowed === true,
    path: str(src.path),
    files: strings(src.files),
    tags: strings(src.tags),
    ...(str(src.rev) ? { rev: str(src.rev) } : {}),
  };
}

/** `data.problems` of a `skills list` result. */
export function skillProblems(data: unknown): SkillProblem[] {
  const rows = isRecord(data) && Array.isArray(data.problems) ? data.problems : [];
  return rows.flatMap((p): SkillProblem[] => {
    if (!isRecord(p)) return [];
    const folder = str(p.folder);
    if (!folder) return [];
    const err = isRecord(p.error) ? p.error : {};
    return [{ folder, source: toSource(p.source), message: str(err.message) ?? "could not be loaded", hint: str(err.hint), at: str(err.at), path: str(p.path) }];
  });
}

/** Normalise a read result. */
export function toDoc(raw: unknown): SkillDoc | null {
  const obj = objectOf(raw, "skill");
  const summary = toSummary(obj);
  if (!obj || !summary) return null;
  const body = str(obj.body) ?? "";
  const rawText = str(obj.raw) ?? str(obj.content) ?? renderSkillMd({ name: summary.name, description: summary.description, tags: summary.tags }, body);
  return { ...summary, body, raw: rawText };
}

/** Rows of a `skills list` result: the built-in, user and project groups in that order, else a flat list. */
export function skillRows(data: unknown): unknown[] {
  const groups = isRecord(data) && isRecord(data.skills) ? data.skills : null;
  if (!groups) return listOf(data, "skills", "items");
  return [...listOf(groups.builtin), ...listOf(groups.user), ...listOf(groups.project)];
}

/** `skills list`: every copy, shadowed ones included, and the folders that could not be loaded. */
export async function listSkills(): Promise<SkillList> {
  const r = await call("skills", { action: "list" });
  const skills = skillRows(r.data)
    .map(toSummary)
    .filter((s): s is SkillSummary => s !== null);
  return { skills, problems: skillProblems(r.data) };
}

/** `skills read {name}` (the active copy). */
export async function readSkill(name: string): Promise<SkillDoc> {
  const r = await call("skills", { action: "read", name });
  const doc = toDoc(r.data);
  if (doc) return doc;
  // Text-only result: treat the text as SKILL.md.
  const parsed = parseSkillMd(r.text);
  return {
    name,
    description: parsed.fields.description ?? "",
    source: "builtin",
    enabled: true,
    shadowed: false,
    files: [],
    tags: parsed.tags,
    body: parsed.body,
    raw: r.text,
  };
}

/** `skills file {name, path}` → text. */
export async function readSkillFile(name: string, path: string): Promise<string> {
  const r = await call("skills", { action: "file", name, path });
  if (typeof r.data === "string") return r.data;
  if (isRecord(r.data)) return str(r.data.content) ?? str(r.data.text) ?? r.text;
  return r.text;
}

/** Run a person-only skills action and return the result text. */
export async function skillAction(action: "enable" | "disable" | "copy" | "delete", name: string, extra: Record<string, unknown> = {}): Promise<string> {
  const r = await call("skills", { action, name, ...extra });
  return r.text;
}

/** `skills update {name, description, body, tags?, rev?}` from an edited SKILL.md (`rev`: the one it was read at). */
export async function updateSkill(name: string, md: ParsedSkillMd, rev?: string): Promise<string> {
  const r = await call("skills", {
    action: "update",
    name,
    description: md.fields.description ?? "",
    body: md.body,
    ...(md.hasTags ? { tags: md.tags } : {}),
    ...(rev ? { rev } : {}),
  });
  return r.text;
}

/** `skills create {name, description, body}`. */
/** The body New skill saves: `# Title` first, unless the body already opens with a top-level heading. */
export function withTitle(title: string, body: string): string {
  const t = title.trim();
  if (!t || /^\s*#\s/.test(body)) return body;
  return `# ${t}\n\n${body}`;
}

export async function createSkill(name: string, description: string, body: string): Promise<string> {
  const r = await call("skills", { action: "create", name, description, body });
  return r.text;
}

/** `skills import {path, scope?}` (scope only when "project"). */
export async function importSkill(path: string, scope: "user" | "project"): Promise<{ text: string; name?: string }> {
  const r = await call("skills", { action: "import", path, ...(scope === "project" ? { scope } : {}) });
  const s = toSummary(objectOf(r.data, "skill"));
  return { text: r.text, name: s?.name };
}

/* ------------------------------------------------------------ SKILL.md */

/** A parsed SKILL.md. */
export interface ParsedSkillMd {
  /** Simple `key: value` front-matter fields (strings). */
  fields: Record<string, string>;
  tags: string[];
  /** True when the front matter has a `tags` key. */
  hasTags: boolean;
  body: string;
  hasFrontMatter: boolean;
}

function unquote(v: string): string {
  const t = v.trim();
  if ((t.startsWith('"') && t.endsWith('"')) || (t.startsWith("'") && t.endsWith("'"))) return t.slice(1, -1);
  return t;
}

/** Parse front matter (`---` … `---`) into simple fields + the body. */
export function parseSkillMd(text: string): ParsedSkillMd {
  const src = text.replace(/^\uFEFF/, "");
  const m = /^---\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/.exec(src);
  if (!m) return { fields: {}, tags: [], hasTags: false, body: src, hasFrontMatter: false };
  const fields: Record<string, string> = {};
  let tags: string[] = [];
  let hasTags = false;
  let listKey: string | null = null;
  for (const line of m[1].split(/\r?\n/)) {
    const item = /^\s+-\s+(.*)$/.exec(line);
    if (item && listKey === "tags") {
      tags.push(unquote(item[1]));
      continue;
    }
    const kv = /^([A-Za-z_][\w-]*)\s*:\s*(.*)$/.exec(line);
    if (!kv) continue;
    const key = kv[1];
    const value = kv[2];
    listKey = value.trim() === "" ? key : null;
    if (key === "tags") {
      hasTags = true;
      const v = value.trim();
      if (v.startsWith("[")) tags = v.replace(/^\[|\]$/g, "").split(",").map(unquote).filter(Boolean);
      else if (v) tags = v.split(",").map(unquote).filter(Boolean);
      continue;
    }
    fields[key] = unquote(value);
  }
  return { fields, tags, hasTags, body: src.slice(m[0].length).replace(/^\r?\n/, ""), hasFrontMatter: true };
}

/** Build SKILL.md text from fields + body. */
export function renderSkillMd(f: { name: string; description: string; tags?: string[] }, body: string): string {
  const lines = ["---", `name: ${f.name}`, `description: ${f.description.replace(/\n+/g, " ")}`];
  if (f.tags && f.tags.length) lines.push(`tags: [${f.tags.join(", ")}]`);
  lines.push("---", "");
  return `${lines.join("\n")}\n${body.replace(/^\n+/, "")}`;
}

/** One inline problem in an edited SKILL.md (line is 1-based when known). */
export interface SkillIssue {
  message: string;
  line?: number;
}

/** Kebab-case skill name rule (kaer-skills validate_name). */
export const NAME_RE = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;

/** Client-side checks before `skills update` (the server validates again). */
export function validateSkillMd(text: string, expectedName: string): SkillIssue[] {
  const out: SkillIssue[] = [];
  const p = parseSkillMd(text);
  if (!p.hasFrontMatter) {
    out.push({ message: "Missing front matter: start with --- then name: and description: lines, then ---", line: 1 });
    return out;
  }
  const lines = text.split(/\r?\n/);
  const lineOf = (key: string) => {
    const i = lines.findIndex((l) => new RegExp(`^${key}\\s*:`).test(l));
    return i >= 0 ? i + 1 : 1;
  };
  const name = p.fields.name;
  if (name && name !== expectedName) out.push({ message: `name must stay “${expectedName}” (renaming is not supported; create a new skill instead)`, line: lineOf("name") });
  if (name && !NAME_RE.test(name)) out.push({ message: "name must be kebab-case: a-z, 0-9 and single dashes", line: lineOf("name") });
  const desc = (p.fields.description ?? "").trim();
  if (!desc) out.push({ message: "description is required: one line saying when to use this skill", line: lineOf("description") });
  else if (desc.length > 1024) out.push({ message: `description is ${desc.length} characters; keep it under 1024`, line: lineOf("description") });
  if (!p.body.trim()) out.push({ message: "The body is empty: write the technique below the front matter", line: lines.length });
  return out;
}

/** Suggest a kebab-case name from free text. */
export function toSkillName(text: string): string {
  return text
    .normalize("NFKD")
    .replace(/[̀-ͯ]/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 64)
    .replace(/-+$/, "");
}
