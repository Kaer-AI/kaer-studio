/** Tests for Connections/model.ts parsing helpers. Run with `npm test -- Connections`. */
import { joinArgs, pairsText, parsePairs, splitArgs, toConnection } from "./model";

const cases: { name: string; fn: () => void }[] = [];
const test = (name: string, fn: () => void) => cases.push({ name, fn });
function ok(cond: unknown, msg: string): void {
  if (!cond) throw new Error(msg);
}
const same = (a: string[], b: string[]) => a.length === b.length && a.every((x, i) => x === b[i]);

test("joinArgs round-trips through splitArgs", () => {
  const words = ["python3", "/Volumes/My Disk/server.py", "--name", 'say "hi"', "back\\slash", "it's", ""];
  const back = splitArgs(joinArgs(words));
  ok(same(back, words), `got ${JSON.stringify(back)}`);
});

test("plain words stay unquoted", () => {
  ok(joinArgs(["npx", "-y", "@scope/server"]) === "npx -y @scope/server", joinArgs(["npx", "-y", "@scope/server"]));
});

test("pairsText round-trips through parsePairs", () => {
  const env = { API_KEY: "***", REGION: "eu-west-1" };
  const parsed = parsePairs(pairsText(env, "="), "=");
  ok(parsed.bad.length === 0 && JSON.stringify(parsed.pairs) === JSON.stringify(env), JSON.stringify(parsed));
  const headers = { Authorization: "***", "X-Team": "art" };
  const h = parsePairs(pairsText(headers, ":"), ":");
  ok(JSON.stringify(h.pairs) === JSON.stringify(headers), JSON.stringify(h));
});

test("toConnection reads the flat ext servers row into spec", () => {
  const c = toConnection({
    id: "textures",
    name: "textures",
    transport: "stdio",
    command: "python3",
    args: ["/a b/server.py"],
    env: { TOKEN: "***" },
    state: "ready",
    tools: 1,
    enabled: true,
  });
  ok(c !== null, "parsed");
  ok(c!.spec.transport === "stdio" && c!.spec.command === "python3", JSON.stringify(c!.spec));
  ok(same(c!.spec.args, ["/a b/server.py"]) && c!.spec.env.TOKEN === "***", JSON.stringify(c!.spec));
  ok(c!.toolCount === 1, `toolCount ${c!.toolCount}`);
});

test("toConnection reads an http row", () => {
  const c = toConnection({ id: "img", name: "img", transport: "http", url: "https://x.test/mcp", headers: { Authorization: "***" }, enabled: false });
  ok(c!.spec.transport === "http" && c!.spec.url === "https://x.test/mcp" && c!.spec.headers.Authorization === "***", JSON.stringify(c!.spec));
  ok(c!.state === "disabled", c!.state);
});

let failed = 0;
for (const c of cases) {
  try {
    c.fn();
    console.log(`ok   connections › ${c.name}`);
  } catch (e) {
    failed += 1;
    console.log(`FAIL connections › ${c.name}\n  ${e instanceof Error ? e.message : String(e)}`);
  }
}
console.log(`connections: ${cases.length - failed}/${cases.length} passed`);
const proc = (globalThis as { process?: { exitCode?: number } }).process;
if (failed && proc) proc.exitCode = 1;
