/**
 * What a frame draws for some layers, as a string: equal strings draw the
 * same. Onion skin compares a ghost frame with the frame on screen this way
 * and leaves out ghosts that would only tint what does not change.
 *
 * Works on the renderer's frame SVG as text (no DOM): elements carry
 * `data-node="<id>"`, and the open tags around an element (the camera, a
 * parallax layer, an animated parent) place it, so they count too.
 */

/** Index of the `>` ending the tag that starts at `lt` (-1 when unterminated). */
function tagEnd(svg: string, lt: number): number {
  return svg.indexOf(">", lt);
}

/** +1 for an open tag, -1 for a close tag, 0 for self-closing tags, comments and declarations. */
function depthStep(svg: string, lt: number, gt: number): number {
  const c = svg[lt + 1];
  if (c === "/") return -1;
  if (c === "!" || c === "?" || svg[gt - 1] === "/") return 0;
  return 1;
}

/** The element whose start tag holds `data-node="<id>"`, through its end tag, after the open tags around it ("" when absent). */
export function nodeMarkup(svg: string, id: string): string {
  const hit = svg.indexOf(`data-node="${id}"`);
  if (hit < 0) return "";
  const start = svg.lastIndexOf("<", hit);
  if (start < 0) return "";
  // Open tags enclosing the element.
  const around: string[] = [];
  for (let lt = svg.indexOf("<"); lt >= 0 && lt < start; ) {
    const gt = tagEnd(svg, lt);
    if (gt < 0) break;
    const step = depthStep(svg, lt, gt);
    if (step > 0) around.push(svg.slice(lt, gt + 1));
    else if (step < 0) around.pop();
    lt = svg.indexOf("<", gt + 1);
  }
  // The element itself.
  let end = svg.length;
  let depth = 0;
  for (let lt = start; lt >= 0; ) {
    const gt = tagEnd(svg, lt);
    if (gt < 0) break;
    depth += depthStep(svg, lt, gt);
    if (depth <= 0) {
      end = gt + 1;
      break;
    }
    lt = svg.indexOf("<", gt + 1);
  }
  return around.join("") + svg.slice(start, end);
}

/** What `svg` draws for the layers `only` (the whole frame when none are given). */
export function frameSignature(svg: string, only?: ReadonlySet<string> | null): string {
  if (!only || only.size === 0) return svg;
  return [...only]
    .sort()
    .map((id) => nodeMarkup(svg, id))
    .join("\n");
}
