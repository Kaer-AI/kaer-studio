/**
 * Every stylesheet is global once bundled, so two areas that open rules with
 * the same class style each other's elements (the stage's absolutely placed
 * `.st-text` once pulled the Settings path fields to the top of the page).
 * This fails when a class opens rules in more than one stylesheet. The global
 * sheets in styles/ may list component classes in shared utilities.
 * Run: npm test -- cssClasses
 */
import { eq, ok, report, test } from "../areas/Studio/inspect/selftest";

// The UI's tsconfig has no Node types; the test runner runs this file in Node.
interface NodeFs {
  readdirSync(path: string): string[];
  readFileSync(path: string, encoding: "utf8"): string;
  statSync(path: string): { isDirectory(): boolean };
}
interface NodePath {
  join(...parts: string[]): string;
  relative(from: string, to: string): string;
  sep: string;
}
const node = (globalThis as unknown as { process: { cwd(): string; getBuiltinModule(id: string): unknown } }).process;
const { readdirSync, readFileSync, statSync } = node.getBuiltinModule("node:fs") as NodeFs;
const { join, relative, sep } = node.getBuiltinModule("node:path") as NodePath;

/** Split on commas outside brackets (`:is(.a, .b)` stays whole). */
function splitTop(list: string): string[] {
  const out: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < list.length; i += 1) {
    const ch = list[i];
    if (ch === "(" || ch === "[") depth += 1;
    else if (ch === ")" || ch === "]") depth = Math.max(0, depth - 1);
    else if (ch === "," && depth === 0) {
      out.push(list.slice(start, i));
      start = i + 1;
    }
  }
  out.push(list.slice(start));
  return out;
}

/** Classes that open a rule's selector in `css` (`.a .b`, `.a:hover` and `.a__x` open with `a`, `a`, `a__x`). */
export function openingClasses(css: string): Set<string> {
  const out = new Set<string>();
  const text = css.replace(/\/\*[\s\S]*?\*\//g, "");
  for (const m of text.matchAll(/([^{};]+)\{/g)) {
    const prelude = m[1].trim();
    if (prelude.startsWith("@")) continue;
    for (const sel of splitTop(prelude)) {
      const c = /^\.(-?[_a-zA-Z][\w-]*)/.exec(sel.trim());
      if (c) out.add(c[1]);
    }
  }
  return out;
}

function cssFiles(dir: string): string[] {
  const out: string[] = [];
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) out.push(...cssFiles(path));
    else if (name.endsWith(".css")) out.push(path);
  }
  return out.sort();
}

test("opening classes: lists, nesting, comments and :is()", () => {
  const css = `/* .gone {} */ .a, .b:hover > .c { x: 1 } @media (width < 9px) { .d__e[data-x] { y: 2 } } :is(.f, .g) .h { z: 3 } @keyframes k { from { o: 0 } }`;
  eq([...openingClasses(css)].sort(), ["a", "b", "d__e"]);
});

test("no class opens rules in two stylesheets", () => {
  const src = join(node.cwd(), "src");
  const files = cssFiles(src);
  ok(files.length > 10, `expected the app's stylesheets under ${src}, found ${files.length} (run from apps/studio)`);
  const owners = new Map<string, string[]>();
  for (const file of files) {
    const rel = relative(src, file).split(sep).join("/");
    if (rel.startsWith("styles/")) continue;
    for (const cls of openingClasses(readFileSync(file, "utf8"))) owners.set(cls, [...(owners.get(cls) ?? []), rel]);
  }
  const shared = [...owners].filter(([, where]) => where.length > 1).map(([cls, where]) => `.${cls} in ${where.join(", ")}`);
  eq(shared, [], "classes styled by more than one stylesheet");
});

report("cssClasses");
