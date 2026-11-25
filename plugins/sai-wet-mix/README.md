# SAI wet mix

A ProCraft plugin that is a brush engine (see the guide's "Brush engines of its own"): it draws
Paint Tool SAI-style wet-mix brushes the way the studio page in this folder's parent draws them
(`../sai_style_wet_mix_brush_motor_studio.html`), which the maths here follows dab for dab. It
comes with a set of its brushes (Pencil, Brush, Watercolour, Acrylic, Blender, Eraser), and reads
`.saimix` brush files as they are imported. It comes with the app, off.

## What the motor does

- **Linear light, and OKLab.** The colours the app hands over (sRGB) go through the sRGB transfer
  both ways, and the mixing maths — the reservoir, the pickup, the deposit — works on linear RGB,
  mixed in OKLab. This is why SAI's blending stays clean where an sRGB engine turns grey, and why
  blue and red make a vivid purple that a plain linear mix would darken.
- **A wet reservoir.** Each brush holds a colour of its own, what the foreground colour and the
  canvas have made of each other: at the stroke's first dab it picks up from the canvas under
  where the stroke starts (`Blending` × how much paint is there); at each dab after it picks up
  again where it lands, and holds what it has as long as `Persistence` says before the foreground
  colour takes over. High persistence keeps a stroke following what it finds; low persistence
  reloads the brush's own colour fast. What a dab reads of the canvas is the canvas as it was
  before the dab laid over it: the dab's own paint is taken back out of what is told, so a stroke
  dragging over its own work keeps mixing with what lies under it.
- **Pressure maps the mixing.** `Blending`, `Dilution` and `Persistence` each go through a
  pressure curve of the brush's own: a light touch blends more and lays less, a heavy one
  deposits clean, as SAI's watercolour does. The curves are points from 0 to 1 across and up,
  kept with the brush.
- **Dilution.** How watery the paint lays: it thins the ink a dab deposits while the wet mixing
  keeps working. Over empty canvas, high-Blending brushes hold their deposit back so a wet brush
  dragged out of a shape leaves no hard blob (the studio page's empty-canvas taper).
- **Pressure.** A pen's pressure maps the dab's size by `min_size + (1 − min_size) · p^0.85` and
  its ink by `min_density + (1 − min_density) · p^1.15`. A finger's or a mouse's has none, so one
  is made of how fast the hand goes (slow presses full, fast strokes taper thinner), as the studio
  page makes one.
- **The path.** The input is smoothed by a stabiliser (an average leaning towards the hand), then
  walked along a Catmull-Rom spline, laying dabs as far apart as a share of each dab's radius
  carries (16%, held over half a pixel), so the dabs overlap into a ribbon.
- **The tooth.** The paper's grain is a tileable 128-pixel cold-press texture, made once (three
  octaves of value noise) and read where each dab lands, biting in softly (the app's texture rule
  48, the strength taking the texture away, not the paint) as strongly as `Grain` says, less the
  fuller the dab's ink is.
- **Drag, like real paint.** Where the brush drags (its `Drag`), its dabs move the paint: each dab
  carries what the canvas held a little way back along the path as the stroke found it — the paint
  the brush picked up as it came — laid whole over what is there, so what it drags travels with it
  and trails out of the paint it crossed, and its own colour mixes into what it carries by how
  much it drags. The trail graduates from the colour it dragged towards what the brush holds, as a
  wet brush's does. What the carry picks up is softened by `Blur`.
- **Wet paint.** Where a dragging brush keeps its paint wet (`Keep wet`), its strokes keep what
  they lay with the layer between strokes, so paint piles up and the strokes after meet it, and
  it dries only when another operation touches the layer.
- **Paint modes.** Normal lays the reservoir; Vivid lifts its chroma (its luminance kept); Multiply
  lays the stroke with the layer's multiply mode.
- **The eraser.** Takes paint away with the same hardness profile and tooth, its mixing off.

Everything the app does around a stroke works as with any brush: the size and opacity sliders,
the eraser and smudge tools, layers, masks, alpha lock, undo, QuickShape, symmetry.

## The brush studio

The plugin's studio (its action `SAI wet mix brush studio`, which the app opens in place of its
own for a brush this engine draws) shows the brush's settings as this page names them — density
and min density, hardness, blending, dilution, persistence, grain, drag and blur, the stabiliser,
the paint mode, whether it erases, whether its paint stays wet between strokes, and how many
questions each dab asks of what lies under it. Each change is written back to the brush and draws
from the next stroke on, and the last row puts the brush back as the studio found it.

## What the app hands it

The stroke's samples as they come (a pen's through the app's pressure curve, a finger's or a
mouse's not), and the colours under the dabs it asks about (each dab asks with a `tells under` dab,
answered before the stroke's next samples, so the reservoir is a batch late at most, as the app's
guide says). The dabs it answers are laid by the GPU as its own are: each at its tip (the
hardness profile, drawn once), its texture strength (the tooth, by how much the dab's ink is), its
own colour (the reservoir, in sRGB) and how much it lays (the deposit).

## Brush files

A `.saimix` file is text: a `[Name]` section a brush, `key = value` lines. The keys (each with a
default, what is missing kept as it is):

```text
[Watercolour]
size = 46           ; the brush's size at full pressure, canvas pixels across
min_size = 0.20     ; how small a light pen's dab stays, 0..1 of the size
density = 0.52      ; how much ink a full-pressure dab carries, 0..1
min_density = 0.05  ; how much ink a light pen's dab carries at the least, 0..1
hardness = 0.25     ; the dab's edge: 0 soft all the way in, 1 hard at the rim
blending = 0.82     ; how much paint the bristles pick up from the canvas, 0..1
dilution = 0.68     ; how watery the paint lays, 0..1
persistence = 0.85  ; how long the brush holds what it has picked up, 0..1
stabilizer = 5      ; how much the stroke's path is smoothed, 0..10
grain = 0.28        ; how strongly the paper's tooth bites, 0..1
drag = 0.40         ; how much the dabs drag the paint under them, 0..1
blur = 0.12         ; how much what a dragging dab picks up is softened, 0..1
keep_wet = 1        ; 1 to keep the paint wet with the layer between strokes
taps = 3            ; 1 asks a dab's middle, 3 its middle and its two sides
paint_mode = normal ; normal, vivid or multiply
eraser = 0          ; 1 to take paint away
```

The three pressure curves are keys of their own, points `across:up` from 0 to 1, comma apart: the
pressure at which the brush does the least of its washing comes first. Each is empty unless the
file says:

```text
blending_curve = 0:0.4, 0.5:0.8, 1:1.0
dilution_curve = 0:1.0, 1:0.0
persistence_curve = 0:0.5, 1:1.0
```

A brush's data (`Engine/Data.bin` of its folder in a set, or what an import made) is the same
numbers packed: `SAIMIX`, a version byte (2), the twelve reals little-endian, then the paint mode,
the eraser, keep wet and taps, bytes, then the three curves, each its count and its points, a byte
across and a byte up a point. Version 1's brushes (the ten reals and two bytes alone) read with
none of the newer settings, as they always drew.

## The set it comes with

The presets of the studio page, and the wet ones the motor drags with, as `brushes.brushset`,
written by the core's `write_the_sai_brushes` test (`cargo test -p procraft-core
write_the_sai_brushes -- --ignored`, then `python tools/pack_plugin.py --bundle`):

- **Pencil** — a hard, grainy line that barely mixes, its dilution full at a light pen.
- **Brush** — the studio page's all-rounder: strong pickup, a watery wash at a light pen, a
  quarter of a drag, and its paint staying wet.
- **Watercolour** — the wettest of the mixing ones: it picks most of what it crosses up, holds it,
  and drags it softly, and what it lays stays wet with the layer.
- **Acrylic** — thick and vivid, a hint of a drag, its paint staying wet.
- **Blender** — nearly no pigment of its own: it smears what it finds and softens it, and its
  paint stays wet.
- **Water** — the dragging one: it lays hardly anything, carries what it crosses with it, blurred,
  and its paint stays wet.
- **Gradient** — made for blends: it asks both sides of each dab, holds what it picks up almost
  for good, and drags lightly.
- **Eraser** — the same hardness and tooth, taking paint away.

Each brush's folder keeps the engine's name and its data in `Engine/`, so the brush comes back as
it was.
