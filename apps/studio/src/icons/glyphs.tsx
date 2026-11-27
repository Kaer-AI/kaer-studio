/**
 * Kaer Studio icon glyphs.
 *
 * Every glyph is drawn on a 16 x 16 grid with a 1.5 px stroke, round caps and
 * joins, no fills except tiny dots, and `currentColor` only. Keep new glyphs
 * inside the 1.5..14.5 live area so strokes never clip.
 */
import type { ReactElement } from "react";

/** Dot helper for the few filled marks (more, drag handle, info, warning). */
function dot(cx: number, cy: number, r = 1, key?: string): ReactElement {
  return <circle key={key ?? `${cx}-${cy}`} cx={cx} cy={cy} r={r} fill="currentColor" stroke="none" />;
}

/** All glyph bodies, keyed by icon name. */
export const GLYPHS = {
  /* brand + areas */
  kaer: (
    <>
      <path d="M4.5 3.5v9M4.5 8.6 9 4.1M6.4 6.7l4.6 5.8" />
      {dot(12, 4, 1.25)}
    </>
  ),
  studio: (
    <>
      <path d="M8 1.75v1.5" />
      <rect x="2.5" y="3.25" width="11" height="7.25" rx="1.25" />
      <path d="M5.25 14.25 6.5 10.5M10.75 14.25 9.5 10.5M8 10.5v3.75" />
    </>
  ),
  board: (
    <>
      <rect x="2" y="2.75" width="5" height="4.25" rx="1" />
      <rect x="9" y="2.75" width="5" height="4.25" rx="1" />
      <rect x="2" y="9" width="5" height="4.25" rx="1" />
      <rect x="9" y="9" width="5" height="4.25" rx="1" />
    </>
  ),
  library: (
    <>
      <path d="M3 2.75v10.5M6 2.75v10.5" />
      <path d="m8.6 3.45 2.45-.66 2.73 10.15-2.45.66z" />
    </>
  ),
  agents: (
    <>
      <path d="M3 2.5 6.6 12l1.45-4 4-1.45z" />
      <circle cx="12" cy="12" r="1.75" />
    </>
  ),
  skills: (
    <>
      <rect x="3" y="2" width="10" height="12" rx="1.5" />
      <path d="M6.25 2v5l1.5-1.1 1.5 1.1V2M6 10.5h4" />
    </>
  ),
  connections: (
    <>
      <circle cx="4" cy="4.5" r="1.75" />
      <circle cx="12" cy="4.5" r="1.75" />
      <circle cx="8" cy="12" r="1.75" />
      <path d="M5.75 4.5h4.5M4.85 6.05l2.3 4.4M11.15 6.05l-2.3 4.4" />
    </>
  ),
  renders: (
    <>
      <rect x="2.25" y="5" width="9" height="8.5" rx="1.25" />
      <path d="M5 2.75h7.5a1.25 1.25 0 0 1 1.25 1.25v7" />
      <path d="M5.75 7.5v3.5l3-1.75z" />
    </>
  ),
  settings: (
    <>
      <path d="M2.5 5h5.75M11.75 5h1.75M2.5 11h1.75M7.75 11h5.75" />
      <circle cx="10" cy="5" r="1.75" />
      <circle cx="6" cy="11" r="1.75" />
    </>
  ),

  /* tools */
  select: <path d="M3.5 2.5 12.5 7l-4 1.5-1.5 4z" />,
  hand: (
    <path d="M5.5 8.5V4a1 1 0 0 1 2 0v3.5M7.5 7V3a1 1 0 0 1 2 0v4M9.5 7.25V4.25a1 1 0 0 1 2 0v5.25a4.5 4.5 0 0 1-4.5 4.5h-.35a4 4 0 0 1-3.15-1.55L2.2 10a1.05 1.05 0 0 1 1.6-1.35L5.5 10.5" />
  ),
  pen: (
    <>
      <path d="M8 1.75 12 8l-1.5 4.25h-5L4 8z" />
      <path d="M8 1.75V7M5.5 14.25h5" />
      <circle cx="8" cy="8.5" r="1" />
    </>
  ),
  rect: <rect x="2.5" y="3.5" width="11" height="9" rx="1" />,
  ellipse: <ellipse cx="8" cy="8" rx="5.75" ry="4.75" />,
  ink: <path d="M8 1.75c2.6 3 4 5.2 4 7.25a4 4 0 0 1-8 0c0-2.05 1.4-4.25 4-7.25zM6.25 9.5a1.9 1.9 0 0 0 1.5 1.75" />,
  brush: (
    <>
      <path d="m13.75 2.25-5.6 5.6" />
      <path d="M7.4 8.6c-1.4-1.3-3.75-.6-3.85 1.7-.05 1.45-.55 2.45-1.55 3 2.4.55 5.35.05 6.05-1.75.45-1.15.2-2.2-.65-2.95z" />
    </>
  ),
  eraser: (
    <>
      <path d="m2.9 9.9 6.6-6.6a1.5 1.5 0 0 1 2.1 0l2.1 2.1a1.5 1.5 0 0 1 0 2.1l-6.2 6.2H5.2z" />
      <path d="m6.2 6.6 4.2 4.2M7.75 13.7h6" />
    </>
  ),
  bucket: (
    <>
      <path d="m7.25 2.25 5.5 5.5-5 5a1.4 1.4 0 0 1-2 0l-3.5-3.5a1.4 1.4 0 0 1 0-2z" />
      <path d="M2.5 8.25h10.25" />
      <path d="M13.5 10.25c.75 1 1.1 1.7 1.1 2.15a1.1 1.1 0 0 1-2.2 0c0-.45.35-1.15 1.1-2.15z" />
    </>
  ),
  text: <path d="M3.5 4.25V3h9v1.25M8 3v10M6 13h4" />,
  eyedropper: (
    <>
      <path d="m9.6 5 1.4 1.4-6 6-2 .6.6-2z" />
      <path d="m8.2 3.6 4.2 4.2M10 5.4l1.65-1.65a1.45 1.45 0 0 1 2.05 2.05L12.05 7.45" />
    </>
  ),
  zoom: (
    <>
      <circle cx="7" cy="7" r="4.5" />
      <path d="m10.5 10.5 3 3M5.25 7h3.5M7 5.25v3.5" />
    </>
  ),

  /* layer states */
  eye: (
    <>
      <path d="M1.75 8S4 3.5 8 3.5 14.25 8 14.25 8 12 12.5 8 12.5 1.75 8 1.75 8z" />
      <circle cx="8" cy="8" r="2" />
    </>
  ),
  "eye-off": (
    <>
      <path d="M6.4 3.7A6.1 6.1 0 0 1 8 3.5c4 0 6.25 4.5 6.25 4.5a11 11 0 0 1-1.6 2.25M10.1 11.95A5.7 5.7 0 0 1 8 12.5C4 12.5 1.75 8 1.75 8a10.8 10.8 0 0 1 2.4-3" />
      <path d="M6.6 6.6a2 2 0 0 0 2.8 2.8M2.5 2.5l11 11" />
    </>
  ),
  lock: (
    <>
      <rect x="3.5" y="7" width="9" height="6.5" rx="1.5" />
      <path d="M5.5 7V5a2.5 2.5 0 0 1 5 0v2" />
    </>
  ),
  unlock: (
    <>
      <rect x="3.5" y="7" width="9" height="6.5" rx="1.5" />
      <path d="M5.5 7V5a2.5 2.5 0 0 1 4.85-.85" />
    </>
  ),

  /* node types */
  group: (
    <>
      <path d="M2.5 5V3.5a1 1 0 0 1 1-1H5M11 2.5h1.5a1 1 0 0 1 1 1V5M13.5 11v1.5a1 1 0 0 1-1 1H11M5 13.5H3.5a1 1 0 0 1-1-1V11" />
      <rect x="5.5" y="5.5" width="5" height="5" rx="0.75" />
    </>
  ),
  path: (
    <>
      <path d="M4.25 11.75C5.5 6 8.5 4.75 11.75 4.25" />
      <rect x="2" y="11" width="3" height="3" rx="0.5" />
      <rect x="11" y="2" width="3" height="3" rx="0.5" />
    </>
  ),
  image: (
    <>
      <rect x="2.25" y="2.75" width="11.5" height="10.5" rx="1.5" />
      <circle cx="6" cy="6.5" r="1.25" />
      <path d="m2.5 11.75 3.25-3.25 3 3 1.5-1.5 3.25 3" />
    </>
  ),
  "paint-layer": (
    <>
      <rect x="2.25" y="2.25" width="11.5" height="11.5" rx="1.75" />
      <path d="M4.75 10.75c1.1-2.6 2.7-.6 3.9-2.2.9-1.2 1.35-2.4 2.6-3.3" />
    </>
  ),

  /* basic */
  plus: <path d="M8 3v10M3 8h10" />,
  minus: <path d="M3 8h10" />,
  close: <path d="m4 4 8 8M12 4l-8 8" />,
  check: <path d="m3 8.5 3.25 3.25L13 5" />,
  "chevron-down": <path d="M4.5 6.25 8 9.75l3.5-3.5" />,
  "chevron-up": <path d="M4.5 9.75 8 6.25l3.5 3.5" />,
  "chevron-left": <path d="M9.75 4.5 6.25 8l3.5 3.5" />,
  "chevron-right": <path d="M6.25 4.5 9.75 8l-3.5 3.5" />,

  /* transport */
  play: <path d="M5 3.25v9.5L12.5 8z" />,
  pause: <path d="M5.5 3.5v9M10.5 3.5v9" />,
  "step-back": <path d="M4 3.5v9M12.5 3.75 6.5 8l6 4.25z" />,
  "step-forward": <path d="M12 3.5v9M3.5 3.75 9.5 8l-6 4.25z" />,
  /* jump to the previous / next key: a key diamond against the stop bar */
  "key-prev": <path d="M3.5 3.5v9M10 4.25 13.75 8 10 11.75 6.25 8z" />,
  "key-next": <path d="M12.5 3.5v9M6 4.25 9.75 8 6 11.75 2.25 8z" />,
  loop: <path d="M2.75 7.25v-.5a3 3 0 0 1 3-3h7.5M11 1.5l2.25 2.25L11 6M13.25 8.75v.5a3 3 0 0 1-3 3h-7.5M5 14.5l-2.25-2.25L5 10" />,
  onion: (
    <>
      <rect x="6.25" y="2.75" width="7.5" height="10.5" rx="1.5" />
      <path d="M4 4.25v7.5" opacity="0.6" />
      <path d="M1.75 5.75v4.5" opacity="0.32" />
    </>
  ),
  keyframe: <path d="m8 2.25 5.75 5.75L8 13.75 2.25 8z" />,

  /* history */
  undo: <path d="M5.5 3.25 2.5 6.25l3 3M2.5 6.25h7.25a3.5 3.5 0 0 1 0 7H7" />,
  redo: <path d="m10.5 3.25 3 3-3 3M13.5 6.25H6.25a3.5 3.5 0 0 0 0 7H9" />,
  history: (
    <>
      <path d="M2.5 8a5.5 5.5 0 1 0 1.6-3.9L2.5 5.75" />
      <path d="M2.5 2.75v3h3M8 5.25V8l2 1.5" />
    </>
  ),

  /* files + data */
  search: (
    <>
      <circle cx="7" cy="7" r="4.5" />
      <path d="m10.5 10.5 3 3" />
    </>
  ),
  copy: (
    <>
      <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" />
      <path d="M10.5 5.5v-2a1 1 0 0 0-1-1h-6a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2" />
    </>
  ),
  paste: (
    <>
      <path d="M10.5 3H12a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h1.5" />
      <rect x="5.5" y="2" width="5" height="2.5" rx="0.75" />
    </>
  ),
  trash: (
    <path d="M2.5 4.5h11M6 4.5V3a.5.5 0 0 1 .5-.5h3a.5.5 0 0 1 .5.5v1.5M4 4.5l.7 8.6a1 1 0 0 0 1 .9h4.6a1 1 0 0 0 1-.9L12 4.5M6.75 7v4.25M9.25 7v4.25" />
  ),
  folder: <path d="M2 4.5a1 1 0 0 1 1-1h3.2l1.5 1.5H13a1 1 0 0 1 1 1V12a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1z" />,
  upload: <path d="M8 10.25V2.5M4.75 5.75 8 2.5l3.25 3.25M2.5 10v2.5a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1V10" />,
  download: <path d="M8 2.5v7.75M4.75 7 8 10.25 11.25 7M2.5 10v2.5a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1V10" />,
  export: (
    <path d="M8 9.25v-7M5.25 5 8 2.25 10.75 5M5.5 7H4a1 1 0 0 0-1 1v4.5a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1V8a1 1 0 0 0-1-1h-1.5" />
  ),
  external: <path d="M9 2.5h4.5V7M13.5 2.5 7.25 8.75M11.5 9.5v3a1 1 0 0 1-1 1h-7a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1h3" />,
  link: (
    <path d="m6.5 9.5 3-3M7.25 4.75l1.1-1.1a2.65 2.65 0 0 1 3.75 3.75L11 8.5M8.75 11.25l-1.1 1.1a2.65 2.65 0 0 1-3.75-3.75L5 7.5" />
  ),

  /* media */
  film: (
    <>
      <rect x="2.5" y="2.5" width="11" height="11" rx="1.5" />
      <path d="M5.25 2.5v11M10.75 2.5v11M2.5 6h2.75M2.5 10h2.75M10.75 6h2.75M10.75 10h2.75" />
    </>
  ),
  camera: (
    <>
      <path d="M2 5.5a1 1 0 0 1 1-1h1.8l1-1.5h4.4l1 1.5H13a1 1 0 0 1 1 1V12a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1z" />
      <circle cx="8" cy="8.5" r="2.25" />
    </>
  ),
  music: (
    <>
      <path d="M6 11.5V3.75L13 2.5V10" />
      <circle cx="4.5" cy="11.5" r="1.5" />
      <circle cx="11.5" cy="10" r="1.5" />
    </>
  ),
  volume: (
    <>
      <path d="M2.5 6.25h2.25L8 3.5v9L4.75 9.75H2.5z" />
      <path d="M10.5 6.1a2.6 2.6 0 0 1 0 3.8M12.4 4.4a5 5 0 0 1 0 7.2" />
    </>
  ),
  "volume-off": (
    <>
      <path d="M2.5 6.25h2.25L8 3.5v9L4.75 9.75H2.5z" />
      <path d="M10.75 6.25 14 9.75M14 6.25l-3.25 3.5" />
    </>
  ),

  /* agents + system */
  sparkle: <path d="M8 2c.5 3.3 2 5.5 6 6-4 .5-5.5 2.7-6 6-.5-3.3-2-5.5-6-6 4-.5 5.5-2.7 6-6z" />,
  wand: (
    <>
      <path d="m2.5 13.5 7.25-7.25M9.75 6.25l1.5-1.5" />
      <path d="M12.75 1.75v2.5M11.5 3h2.5M5.75 2.25v1.5M5 3h1.5M13.25 8.25v1.5M12.5 9H14" />
    </>
  ),
  plug: <path d="M6 2.25v3.25M10 2.25v3.25M4.5 5.5h7v2a3.5 3.5 0 0 1-7 0zM8 11v2.75" />,
  terminal: (
    <>
      <rect x="2" y="3" width="12" height="10" rx="1.5" />
      <path d="m5 6.5 2 1.5-2 1.5M8.5 10H11" />
    </>
  ),
  key: (
    <>
      <circle cx="5.25" cy="10.75" r="2.75" />
      <path d="m7.25 8.75 6-6M11.25 4.75l1.75 1.75M9.5 6.5 11 8" />
    </>
  ),
  sun: (
    <>
      <circle cx="8" cy="8" r="2.75" />
      <path d="M8 1.5v1.25M8 13.25v1.25M1.5 8h1.25M13.25 8h1.25M3.4 3.4l.9.9M11.7 11.7l.9.9M3.4 12.6l.9-.9M11.7 4.3l.9-.9" />
    </>
  ),
  moon: <path d="M13.25 9.6A5.5 5.5 0 1 1 6.4 2.75a4.5 4.5 0 0 0 6.85 6.85z" />,
  monitor: (
    <>
      <rect x="2" y="2.5" width="12" height="8.5" rx="1.5" />
      <path d="M6 13.5h4M8 11v2.5" />
    </>
  ),
  grid: (
    <>
      <rect x="2.5" y="2.5" width="11" height="11" rx="1.5" />
      <path d="M2.5 6.17h11M2.5 9.83h11M6.17 2.5v11M9.83 2.5v11" />
    </>
  ),
  more: <>{[dot(3.5, 8, 1.1, "a"), dot(8, 8, 1.1, "b"), dot(12.5, 8, 1.1, "c")]}</>,
  "drag-handle": (
    <>{[dot(6, 4, 1, "a"), dot(10, 4, 1, "b"), dot(6, 8, 1, "c"), dot(10, 8, 1, "d"), dot(6, 12, 1, "e"), dot(10, 12, 1, "f")]}</>
  ),
  refresh: <path d="M13.5 8a5.5 5.5 0 1 1-1.6-3.9M12.25 1.75v2.6h-2.6" />,
  send: <path d="M13.75 2.25 7 9M13.75 2.25 9.5 13.75 7 9 2.25 6.5z" />,
  stop: <rect x="4" y="4" width="8" height="8" rx="1.5" />,
  warning: (
    <>
      <path d="M7.1 2.75a1 1 0 0 1 1.8 0l5.1 9.5a1 1 0 0 1-.9 1.5H2.9a1 1 0 0 1-.9-1.5z" />
      <path d="M8 6.25v3" />
      {dot(8, 11.4, 0.85)}
    </>
  ),
  info: (
    <>
      <circle cx="8" cy="8" r="6" />
      <path d="M8 7.5v3.5" />
      {dot(8, 5.1, 0.85)}
    </>
  ),
  review: (
    <>
      <rect x="3" y="3" width="10" height="11" rx="1.5" />
      <path d="M6 1.75h4v2.5H6zM5.75 9l1.5 1.5L10.25 7.5" />
    </>
  ),
  edit: (
    <>
      <path d="M10.75 2.75a1.77 1.77 0 0 1 2.5 2.5L5.5 13H3v-2.5z" />
      <path d="m9.25 4.25 2.5 2.5" />
    </>
  ),
  comment: (
    <path d="M2.5 4A1.5 1.5 0 0 1 4 2.5h8A1.5 1.5 0 0 1 13.5 4v5.5A1.5 1.5 0 0 1 12 11H7.25L4.5 13.5V11h-.5a1.5 1.5 0 0 1-1.5-1.5z" />
  ),
  layers: <path d="M8 2 13.5 5 8 8 2.5 5zM2.5 8 8 11l5.5-3M2.5 11 8 14l5.5-3" />,
  palette: (
    <>
      <path d="M8 2a6 6 0 0 0 0 12c.9 0 1.4-.6 1.4-1.3 0-.9-.75-1.2-.75-2 0-.7.6-1.2 1.3-1.2H12a2 2 0 0 0 2-2C14 4.6 11.3 2 8 2z" />
      {dot(5, 7.6, 0.9, "a")}
      {dot(6.4, 4.9, 0.9, "b")}
      {dot(9.6, 4.9, 0.9, "c")}
    </>
  ),
} satisfies Record<string, ReactElement>;

/** Every icon name in the set. */
export type IconName = keyof typeof GLYPHS;

/** Icon names in display order (kitchen grid, pickers). */
export const ICON_NAMES = Object.keys(GLYPHS) as IconName[];
