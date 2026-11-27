# Scene model

Everything in Kaer Studio is a **scene**: a painting, a character sheet, a
background or an animated **shot**. Scenes hold a tree of **nodes** (layers),
optional **tracks** (keyframes) and a **camera**. The JSON below is exactly what
agents send and read.

## Coordinates

- Pixels. Origin is the **top-left of the scene frame**, +x right, **+y down**.
- Angles are **degrees, clockwise**.
- Frames are **0-based**; a shot of `duration: 72` at `fps: 24` runs frames 0–71 (3 s).
- Colours are CSS: `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb()`, `hsl()`, names like `tomato`, `transparent`.

## Scene

```json
{
  "id": "shot-01", "name": "Rooftop", "kind": "shot",
  "width": 1920, "height": 1080, "fps": 24, "duration": 72,
  "background": "#101820",
  "camera": { "x": 960, "y": 540, "zoom": 1, "rotate": 0 },
  "shot": { "number": "1", "action": "Hana runs to the edge", "dialogue": "HANA: Wait for me!", "camera": "slow push in", "notes": "", "status": "wip" }
}
```

`kind` is `still` (one image) or `shot` (timed; part of the film in storyboard order).

## Nodes

Every node is a flat object: common props + type props.

```json
{ "id": "sun", "type": "ellipse", "x": 1500, "y": 220, "rx": 90, "ry": 90, "fill": "#ffd27a", "blur": 2 }
```

### Common props

| prop | type | default | animates |
|---|---|---|---|
| `id` | string | from `name` | — |
| `name` | string | = id | — |
| `type` | `group` `rect` `ellipse` `path` `text` `image` `paint` | — | — |
| `x`, `y` | px | 0 | yes |
| `rotate` | degrees | 0 | yes |
| `scale_x`, `scale_y` (`scale` sets both) | factor | 1 | yes |
| `pivot` | `[x, y]` local px | geometry centre | yes |
| `opacity` | 0–1 | 1 | yes |
| `blend` | `normal` `multiply` `screen` `overlay` `darken` `lighten` `color-dodge` `color-burn` `hard-light` `soft-light` `difference` `exclusion` `hue` `saturation` `color` `luminosity` | normal | step |
| `visible` | bool | true | step |
| `locked` | bool | false | — |
| `parallax` | 0–1+ (top-level nodes) | 1 | yes |
| `fill` | colour, gradient or `"none"` | see below | yes |
| `stroke` | `{color,width,cap,join,dash,dash_offset}`, a colour, or `"none"` | none | yes |
| `blur` | px | 0 | yes |
| `shadow` | `{dx,dy,blur,color}` or null | null | yes |
| `meta` | object | {} | — |

Transform order: `translate(x,y) · translate(pivot) · rotate · scale · translate(-pivot)`.
So `x`,`y` place the node's local origin, and rotation/scale happen around `pivot`.

**Fill default** when you create a shape without `fill`: black, except a `rect`,
`ellipse` or `path` that has a `stroke` gets no fill. Say `"fill": "none"` to be explicit.

### Types

| type | props | local geometry |
|---|---|---|
| `group` | `children`, `mask` (bool), `switch` (child name or null) | union of children |
| `rect` | `w`, `h`, `r` (corner radius) | (0,0)–(w,h) |
| `ellipse` | `rx`, `ry` | centred on (0,0) |
| `path` | `d` (SVG path data), `fill_rule` (`nonzero`/`evenodd`) | as drawn |
| `text` | `text` (`\n` = new line), `font`, `size`, `weight`, `italic`, `align` (`start`/`middle`/`end`), `line_height`, `letter_spacing`, `reveal` (characters shown, line breaks not counted: ⌊reveal⌋, null = all; hidden ones keep their place) | (0,0) = top of first line at left / centre / right |
| `image` | `asset` (hash), `w`, `h` | (0,0)–(w,h) |
| `paint` | `w`, `h`, `cels`, `cel` | raster layer (0,0)–(w,h) |

- **Groups** draw children bottom → top. A group made with children gets its
  `pivot` set to the centre of its content. `mask: true` uses the first child's
  alpha as a mask for the rest.
- **Switch groups**: `"switch": "open"` draws only the child named `open`.
  This is replacement animation: put mouth shapes `closed`, `half`, `open` in a
  `mouth` group and key `switch`.
- **Paint layers** hold raster pixels painted with the `paint` tool. A layer can
  hold several **cels** (drawings); `cel` picks the one shown. Key `cel` for
  frame-by-frame animation.
- **Images** reference assets imported with `library` or produced by external tools.

### Gradients

```json
{ "type": "linear", "x1": 0, "y1": 0, "x2": 0, "y2": 1, "stops": [[0, "#ffb88c"], [1, "#2b1d4d"]] }
{ "type": "radial", "cx": 0.5, "cy": 0.4, "r": 0.6, "stops": [[0, "#fff"], [1, "#fff0"]] }
```

Coordinates are 0–1 of the shape's bounding box (`"units": "user"` for local px).
`spread`: `pad` (default), `reflect`, `repeat`.

## Addressing

A **target** is any of:

- an id: `sky`
- a name path from the top: `/hana/head/mouth`
- a name that is unique in the scene: `mouth`

Ids are readable (made from names: `"Hana head"` → `hana-head`), stable, and
unique per scene. You may choose ids yourself on create.

## Animation

Tracks animate one prop of one node (or the camera):

```json
{ "target": "hana", "prop": "x", "keys": [
  { "frame": 0, "value": 200, "ease": "ease-out" },
  { "frame": 24, "value": 900 } ] }
```

- `ease` is the curve **from this key to the next**: `linear` (default), `hold`,
  `ease`, `ease-in`, `ease-out`, `ease-in-out`, `back-in`, `back-out`,
  `back-in-out`, `elastic-out`, `bounce-out`, `cubic-bezier(x1,y1,x2,y2)`.
- Before the first key the first value holds; after the last, the last value.
- Numbers interpolate; colours interpolate; `d` morphs when both paths have the
  same command structure (else holds); `[x,y]` interpolates; everything else
  (`switch`, `cel`, `text`, `visible`, `blend`) holds.
- Animating a prop overrides its static value at render time.

### Camera

`camera.x`/`camera.y` is the world point at the centre of the frame; `zoom` 1 =
100%; `rotate` in degrees. Key it with target `"camera"` and props `x`, `y`,
`zoom`, `rotate`. Top-level nodes with `parallax` < 1 move less than the camera
(multiplane depth): sky 0.1, far hills 0.3, street 1, foreground 1.3.
`parallax: 0` pins a layer to the screen (titles, subtitles, UI).

## Film

The film is every `shot` scene in storyboard order, plus audio clips placed on
the film timeline (`film` tool) and optional burned-in subtitles from each
shot's `dialogue`.
