# SAI wet mix

A ProCraft plugin that is a brush engine (see the guide's "Brush engines of its own"): it draws
Paint Tool SAI-style wet-mix brushes the way the studio page in this folder's parent draws them
(`../sai_style_wet_mix_brush_motor_studio.html`), which the maths here follows dab for dab. It
comes with a set of its brushes (Pencil, Brush, Watercolour, Acrylic, Blender, Eraser), and reads
`.saimix` brush files as they are imported. It comes with the app, off.

## What the motor does

- **Linear light.** The colours the app hands over (sRGB) go through the sRGB transfer both ways,
  and all the mixing maths — the reservoir, the pickup, the deposit — works on linear RGB. This is
  why SAI's blending stays clean where an sRGB engine turns grey.
- **A wet reservoir.** Each brush holds a colour of its own, what the foreground colour and the
  canvas have made of each other: at the stroke's first dab it picks up from the canvas under
  where the stroke starts (`Blending` × how much paint is there); at each dab after it picks up
  again where it lands, and holds what it has as long as `Persistence` says before the foreground
  colour takes over. High persistence keeps a stroke following what it finds; low persistence
  reloads the brush's own colour fast.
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
- **Paint modes.** Normal lays the reservoir; Vivid lifts its chroma (its luminance kept); Multiply
  lays the stroke with the layer's multiply mode.
- **The eraser.** Takes paint away with the same hardness profile and tooth, its mixing off.

Everything the app does around a stroke works as with any brush: the size and opacity sliders,
the eraser and smudge tools, layers, masks, alpha lock, undo, QuickShape, symmetry.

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
size = 46          ; the brush's size at full pressure, canvas pixels across
min_size = 0.20    ; how small a light pen's dab stays, 0..1 of the size
density = 0.52     ; how much ink a full-pressure dab carries, 0..1
min_density = 0.05 ; how much ink a light pen's dab carries at the least, 0..1
hardness = 0.25    ; the dab's edge: 0 soft all the way in, 1 hard at the rim
blending = 0.82    ; how much paint the bristles pick up from the canvas, 0..1
dilution = 0.68    ; how watery the paint lays, 0..1
persistence = 0.85 ; how long the brush holds what it has picked up, 0..1
stabilizer = 5     ; how much the stroke's path is smoothed, 0..10
grain = 0.28       ; how strongly the paper's tooth bites, 0..1
paint_mode = normal ; normal, vivid or multiply
eraser = 0         ; 1 to take paint away
```

A brush's data (`Engine/Data.bin` of its folder in a set, or what an import made) is the same
numbers packed: `SAIMIX`, a version byte, the ten reals little-endian, then the paint mode and the
eraser, bytes.

## The set it comes with

The six presets of the studio page, as `brushes.brushset`, written by the core's
`write_the_sai_brushes` test (`cargo test -p procraft-core write_the_sai_brushes -- --ignored`,
then `python tools/pack_plugin.py --bundle`). Each brush's folder keeps the engine's name and its
data in `Engine/`, so the brush comes back as it was.
