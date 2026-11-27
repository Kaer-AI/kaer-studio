/** Tests for tools/stabilize.ts (run: see inspect/selftest.ts). */
import { eq, report, test } from "../inspect/selftest";
import { Stabilizer } from "./stabilize";

const round = (s: { x: number; y: number; p: number } | null) => (s ? [Math.round(s.x * 100) / 100, Math.round(s.y * 100) / 100, s.p] : null);

test("off: every sample passes through", () => {
  const st = new Stabilizer(0);
  eq([st.push({ x: 0, y: 0, p: 0.5 }), st.push({ x: 1, y: 0, p: 0.5 })].map(round), [[0, 0, 0.5], [1, 0, 0.5]]);
  eq(st.finish({ x: 9, y: 9 }), []);
});

test("the brush trails the pointer by the string length", () => {
  const st = new Stabilizer(10);
  eq(round(st.push({ x: 0, y: 0, p: 0.5 })), [0, 0, 0.5], "the first sample starts the stroke");
  eq(st.push({ x: 6, y: 0, p: 0.5 }), null, "jitter inside the string is ignored");
  eq(st.push({ x: -4, y: 7, p: 0.5 }), null);
  eq(round(st.push({ x: 30, y: 0, p: 0.8 })), [20, 0, 0.8], "pulled along, 10 px behind");
  eq(round(st.push({ x: 30, y: 25, p: 0.8 })), [26.29, 15.72, 0.8], "towards the pointer, not to it");
});

test("release finishes the line at the pointer with the brush pressure", () => {
  const st = new Stabilizer(10);
  st.push({ x: 0, y: 0, p: 0.5 });
  st.push({ x: 30, y: 0, p: 0.7 });
  eq(st.finish({ x: 30, y: 0 }).map(round), [[30, 0, 0.7]]);
  eq(st.finish({ x: 30, y: 0 }), [], "already there");
});

test("averaging the pulled points irons out side-to-side wobble", () => {
  const zigzag = (st: Stabilizer) => {
    const ys: number[] = [];
    st.push({ x: 0, y: 0, p: 0.5 });
    for (let i = 1; i <= 60; i += 1) {
      const b = st.push({ x: i * 4, y: i % 2 ? 7 : -7, p: 0.5 });
      if (b && i > 20) ys.push(b.y);
    }
    return Math.max(...ys) - Math.min(...ys);
  };
  const stringOnly = zigzag(new Stabilizer(24));
  const both = zigzag(Stabilizer.of(0.5));
  eq(stringOnly < 14 && both < stringOnly / 3, true, `string ${stringOnly.toFixed(2)} px, with averaging ${both.toFixed(2)} px`);
  eq([Stabilizer.of(0).radius, Stabilizer.of(0).window, Stabilizer.of(1).radius, Stabilizer.of(1).window, Stabilizer.of(Number.NaN).radius], [0, 1, 48, 7, 0]);
});

report("stabilize");
