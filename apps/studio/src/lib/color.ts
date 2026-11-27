/** Colour maths for the colour picker (sRGB, 8-bit, alpha 0..1). */

/** RGBA with r,g,b 0..255 and a 0..1. */
export interface Rgba {
  r: number;
  g: number;
  b: number;
  a: number;
}

/** HSVA with h 0..360, s/v 0..1, a 0..1. */
export interface Hsva {
  h: number;
  s: number;
  v: number;
  a: number;
}

const clamp = (n: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, n));

/** Parse `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa` (with or without #). Null when invalid. */
export function parseHex(input: string): Rgba | null {
  let s = input.trim().replace(/^#/, "");
  if (!/^[0-9a-f]+$/i.test(s)) return null;
  if (s.length === 3 || s.length === 4) s = s.split("").map((c) => c + c).join("");
  if (s.length !== 6 && s.length !== 8) return null;
  const n = (i: number) => parseInt(s.slice(i, i + 2), 16);
  return { r: n(0), g: n(2), b: n(4), a: s.length === 8 ? n(6) / 255 : 1 };
}

/** `#rrggbb`, or `#rrggbbaa` when alpha < 1. Lowercase. */
export function toHex({ r, g, b, a }: Rgba): string {
  const h = (n: number) => Math.round(clamp(n, 0, 255)).toString(16).padStart(2, "0");
  const base = `#${h(r)}${h(g)}${h(b)}`;
  return a < 1 ? `${base}${h(a * 255)}` : base;
}

/** RGBA → HSVA. Hue is 0 for greys. */
export function rgbToHsv({ r, g, b, a }: Rgba): Hsva {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const d = max - min;
  let h = 0;
  if (d > 0) {
    if (max === rn) h = ((gn - bn) / d) % 6;
    else if (max === gn) h = (bn - rn) / d + 2;
    else h = (rn - gn) / d + 4;
    h *= 60;
    if (h < 0) h += 360;
  }
  return { h, s: max === 0 ? 0 : d / max, v: max, a };
}

/** HSVA → RGBA. */
export function hsvToRgb({ h, s, v, a }: Hsva): Rgba {
  const hh = (((h % 360) + 360) % 360) / 60;
  const c = v * s;
  const x = c * (1 - Math.abs((hh % 2) - 1));
  const m = v - c;
  let rgb: [number, number, number];
  if (hh < 1) rgb = [c, x, 0];
  else if (hh < 2) rgb = [x, c, 0];
  else if (hh < 3) rgb = [0, c, x];
  else if (hh < 4) rgb = [0, x, c];
  else if (hh < 5) rgb = [x, 0, c];
  else rgb = [c, 0, x];
  return { r: (rgb[0] + m) * 255, g: (rgb[1] + m) * 255, b: (rgb[2] + m) * 255, a };
}

/** Hex string → HSVA (null when invalid). */
export function hexToHsv(hex: string): Hsva | null {
  const rgb = parseHex(hex);
  return rgb ? rgbToHsv(rgb) : null;
}

/** HSVA → hex string. */
export function hsvToHex(hsv: Hsva): string {
  return toHex(hsvToRgb(hsv));
}

/** Opaque CSS colour for a hue (the SV square background). */
export function hueColor(h: number): string {
  return toHex(hsvToRgb({ h, s: 1, v: 1, a: 1 }));
}

/** Normalise any accepted hex to the canonical form; null when invalid. */
export function normalizeHex(input: string): string | null {
  const rgb = parseHex(input);
  return rgb ? toHex(rgb) : null;
}
