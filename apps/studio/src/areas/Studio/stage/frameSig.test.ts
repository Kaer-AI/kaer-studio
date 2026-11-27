/** Tests for stage/frameSig.ts (run: npm test -- frameSig). */
import { eq, ok, report, test } from "../inspect/selftest";
import { frameSignature, nodeMarkup } from "./frameSig";

const frame = (moonX: number, camX = 0, paint = "a.png") =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50"><defs><linearGradient id="g"><stop offset="0"/></linearGradient></defs>` +
  `<g transform="translate(${camX} 0)"><rect data-node="sky" width="100" height="25" fill="url(#g)"/>` +
  `<g data-node="paint-1"><image href="${paint}" width="100" height="50"/></g>` +
  `<circle data-node="moon" cx="${moonX}" cy="10" r="4"/></g></svg>`;

test("an element through its end tag, after the open tags around it", () => {
  eq(nodeMarkup(frame(10), "paint-1"), `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50"><g transform="translate(0 0)"><g data-node="paint-1"><image href="a.png" width="100" height="50"/></g>`);
  eq(nodeMarkup(frame(10), "moon"), `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50"><g transform="translate(0 0)"><circle data-node="moon" cx="10" cy="10" r="4"/>`);
  eq(nodeMarkup(frame(10), "nope"), "");
});

test("ids match whole: paint-1 is not paint-10", () => {
  const svg = `<svg><g data-node="paint-10"><path d="M0 0"/></g><g data-node="paint-1"><path d="M1 1"/></g></svg>`;
  eq(nodeMarkup(svg, "paint-1"), `<svg><g data-node="paint-1"><path d="M1 1"/></g>`);
});

test("a still layer matches while another layer moves", () => {
  const only = new Set(["paint-1"]);
  ok(frameSignature(frame(10), only) === frameSignature(frame(30), only), "paint unchanged");
  ok(frameSignature(frame(10), new Set(["moon"])) !== frameSignature(frame(30), new Set(["moon"])), "moon moved");
});

test("a camera move or a new drawing counts as a change", () => {
  const only = new Set(["paint-1"]);
  ok(frameSignature(frame(10, 0), only) !== frameSignature(frame(10, 5), only), "camera moved");
  ok(frameSignature(frame(10, 0, "a.png"), only) !== frameSignature(frame(10, 0, "b.png"), only), "new drawing");
});

test("no layers: the whole frame", () => {
  ok(frameSignature(frame(10)) === frame(10), "whole frame");
  ok(frameSignature(frame(10), new Set()) !== frameSignature(frame(11), new Set()), "any change counts");
});

report("frameSig");
