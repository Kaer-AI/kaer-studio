// Runs the UI unit tests: every src/**/*.test.ts is bundled with esbuild
// (installed with Vite) and run in Node. A test file prints its own results
// and sets a non-zero exit code when a case fails.
//
//   npm test                 all test files
//   npm test -- matrix tree  only files whose path contains one of the words
import { spawnSync } from "node:child_process";
import { readdirSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const filters = process.argv.slice(2);

/** Every *.test.ts / *.test.tsx under `dir`, sorted for a stable order. */
function findTests(dir) {
  const out = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...findTests(path));
    else if (/\.test\.tsx?$/.test(entry.name)) out.push(path);
  }
  return out.sort();
}

const files = findTests(join(root, "src")).filter((f) => filters.length === 0 || filters.some((w) => f.includes(w)));
if (files.length === 0) {
  console.error(filters.length ? `no test files match ${filters.join(", ")}` : "no test files found");
  process.exit(1);
}

let failed = 0;
for (const file of files) {
  const name = relative(root, file);
  const bundle = await build({
    entryPoints: [file],
    bundle: true,
    platform: "node",
    format: "esm",
    write: false,
    logLevel: "error",
  });
  const run = spawnSync(process.execPath, ["--input-type=module"], {
    input: bundle.outputFiles[0].text,
    stdio: ["pipe", "inherit", "inherit"],
  });
  if (run.status !== 0) {
    failed += 1;
    console.error(`✗ ${name}`);
  }
}

console.log(`\n${files.length - failed}/${files.length} test files passed`);
process.exit(failed ? 1 : 0);
