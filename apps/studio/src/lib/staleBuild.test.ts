/** Tests for lib/staleBuild.ts (run: npm test -- staleBuild). */
import { eq, ok, report, test } from "../areas/Studio/inspect/selftest";
import { entryFromHtml, isLoadError, loadFresh, reloadOnce } from "./staleBuild";

const page = (entry: string) =>
  `<!doctype html><html><head><link rel="icon" href="/kaer.svg"><script type="module" crossorigin src="${entry}"></script>` +
  `<link rel="modulepreload" as="script" crossorigin href="/_app/Tabs-x.js"></head><body><div id="root"></div></body></html>`;

/** Fake browser globals for one case: the page runs `mine`, the server serves `served` (null = unreachable). */
function browser(mine: string, served: string | null) {
  const store = new Map<string, string>();
  const state = { reloads: 0 };
  const g = globalThis as Record<string, unknown>;
  g.document = { querySelector: () => ({ getAttribute: () => mine }) };
  g.location = { pathname: "/", reload: () => (state.reloads += 1) };
  g.sessionStorage = { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => store.set(k, v) };
  g.fetch = async () => {
    if (served === null) throw new TypeError("Failed to fetch");
    return { ok: true, text: async () => page(served) };
  };
  return state;
}

const chunkGone = () => Promise.reject(new TypeError("Failed to fetch dynamically imported module: http://127.0.0.1:4777/_app/Settings-old.js"));
const settled = async (p: Promise<unknown>) => Promise.race([p.then(() => "resolved", () => "rejected"), new Promise((r) => setTimeout(() => r("pending"), 50))]);

test("the entry is the first module script's src", () => {
  eq(entryFromHtml(page("/_app/index-A.js")), "/_app/index-A.js");
  eq(entryFromHtml(`<script src="/legacy.js"></script><script src='/_app/index-B.js' type=module></script>`), "/_app/index-B.js");
  eq(entryFromHtml(`<script type="module">inline()</script><script type="module" src="/@vite/client"></script>`), "/@vite/client");
  eq(entryFromHtml("<p>no scripts</p>"), null);
});

test("load errors of each engine count; other errors do not", () => {
  ok(isLoadError(new TypeError("Failed to fetch dynamically imported module: http://x/_app/A.js")), "Chromium");
  ok(isLoadError(new TypeError("Importing a module script failed.")), "WebKit");
  ok(isLoadError(new TypeError("error loading dynamically imported module: http://x/_app/A.js")), "Firefox");
  ok(!isLoadError(new TypeError("Cannot read properties of undefined (reading 'x')")), "a bug");
  ok(!isLoadError("boom"), "a string");
});

test("a newer build on the server: reload once, the import never settles", async () => {
  const state = browser("/_app/index-A.js", "/_app/index-B.js");
  eq(await settled(loadFresh(chunkGone)()), "pending");
  eq(state.reloads, 1);
});

test("the same build (a chunk really missing) or no server: the error goes to the boundary", async () => {
  let state = browser("/_app/index-A.js", "/_app/index-A.js");
  eq(await settled(loadFresh(chunkGone)()), "rejected");
  eq(state.reloads, 0);
  state = browser("/_app/index-A.js", null);
  eq(await settled(loadFresh(chunkGone)()), "rejected");
  eq(state.reloads, 0);
});

test("a render bug is not a reason to reload", async () => {
  const state = browser("/_app/index-A.js", "/_app/index-B.js");
  eq(await settled(loadFresh(() => Promise.reject(new Error("x is not a function")))()), "rejected");
  eq(state.reloads, 0);
});

test("at most one reload per 30 s, so a missing chunk cannot loop", () => {
  const state = browser("/_app/index-A.js", "/_app/index-B.js");
  ok(reloadOnce(1_000_000), "first reload");
  ok(!reloadOnce(1_010_000), "10 s later");
  ok(reloadOnce(1_031_000), "31 s later");
  eq(state.reloads, 2);
});

test("a successful import passes through", async () => {
  browser("/_app/index-A.js", "/_app/index-B.js");
  eq(await loadFresh(async () => ({ default: 42 }))(), { default: 42 });
});

report("staleBuild");
