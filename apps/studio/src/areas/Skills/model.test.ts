/** Tests for the `skills list` shape in Skills/model.ts (run: see Studio/inspect/selftest.ts). */
import { eq, report, test } from "../Studio/inspect/selftest";
import { skillProblems, skillRows, toSummary, withTitle } from "./model";

const names = (data: unknown) => skillRows(data).map((r) => toSummary(r)?.name ?? null);

test("grouped rows flatten built-in, user, then project", () => {
  const data = {
    count: 2,
    project: "dusk",
    skills: {
      project: [{ name: "storyboard", source: "project", files: 1 }],
      builtin: [{ name: "lighting", source: "builtin", files: 3 }],
      user: [{ name: "lighting", source: "user", shadowed: false }],
    },
  };
  eq(names(data), ["lighting", "lighting", "storyboard"]);
  eq(skillRows(data).map((r) => toSummary(r)?.source), ["builtin", "user", "project"]);
  eq(toSummary(skillRows(data)[0])?.files, [], "list rows only count their files");
});

test("flat lists are still read", () => {
  eq(names([{ name: "a" }]), ["a"]);
  eq(names({ skills: [{ name: "a" }, { name: "b" }] }), ["a", "b"]);
  eq(names({ items: [{ name: "a" }] }), ["a"]);
  eq(names({ skills: {} }), []);
  eq(names(null), []);
});

test("withTitle adds the title heading once", () => {
  eq(withTitle("House style", "## Palette\n"), "# House style\n\n## Palette\n");
  eq(withTitle("House style", "# House style\n\nBody"), "# House style\n\nBody");
  eq(withTitle("House style", "\n# Mine\n"), "\n# Mine\n");
  eq(withTitle("  ", "## Steps\n"), "## Steps\n");
  eq(withTitle("Neon", "#hashtag first\n"), "# Neon\n\n#hashtag first\n");
});

test("rows carry their revision; folders that could not load are read from data.problems", () => {
  eq(toSummary({ name: "neon", source: "user", rev: "r7" })?.rev, "r7");
  eq(toSummary({ name: "neon" })?.rev, undefined);
  const data = {
    skills: { builtin: [], user: [], project: [] },
    problems: [
      { folder: "Neon Signs", source: "user", error: { code: "invalid_argument", message: "missing front matter", hint: "start SKILL.md with ---", at: "SKILL.md:1" }, path: "/Users/me/skills/Neon Signs" },
      { folder: "old", source: "project", error: { message: "not a folder" } },
      { source: "user" },
    ],
  };
  eq(skillProblems(data), [
    { folder: "Neon Signs", source: "user", message: "missing front matter", hint: "start SKILL.md with ---", at: "SKILL.md:1", path: "/Users/me/skills/Neon Signs" },
    { folder: "old", source: "project", message: "not a folder", hint: undefined, at: undefined, path: undefined },
  ]);
  eq(skillProblems({ skills: [] }), []);
});

report("skills");
