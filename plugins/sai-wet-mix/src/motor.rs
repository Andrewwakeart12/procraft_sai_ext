//! The SAI-style wet-mix motor, as the studio page (`sai_style_wet_mix_brush_motor_studio.html`)
//! draws it, as a brush engine's strokes and dabs.
//!
//! - All mixing is in linear light, and the reservoir's mixing is in OKLab, so a long mix keeps
//!   its chroma: blue and red make a vivid purple, and gradients stay true. The colours the app
//!   hands over (sRGB 0..1, the layer's pixels as it stores them) go through the sRGB transfer
//!   both ways.
//! - A stroke's samples walk a Catmull-Rom spline (eased by a stabiliser like the studio's), laying
//!   dabs as far apart as a share of the dab's radius carries, and each dab asks the colours under
//!   where it lands (the app's `tells under` dabs, up to three of them: its middle and its two
//!   sides along the stroke, so a stroke crossing a colour's edge carries the gradient it finds),
//!   which answer before the stroke's next samples: the reservoir is a batch late at most.
//! - Blending, dilution and persistence are mapped by the pen's pressure through the brush's own
//!   curves: a light touch blends more and lays less, a heavy one deposits, as SAI's does.
//! - Where the brush drags (its `drag`), its dabs move the paint under them as a wet brush does:
//!   the GPU's smudge carries what lies behind the stroke to the dab, laid over what is there,
//!   blurred as softly as the brush's `blur` says, mixed with the reservoir by how much of what
//!   it lays is its own colour.
//! - Where the brush keeps its paint wet (`keep wet`), its strokes keep what they lay with the
//!   layer between strokes, so paint piles up and the strokes after meet it, as real paint does.

use crate::rec::Record;

// ---------------------------------------------------------------------------
// Brush parameters
// ---------------------------------------------------------------------------

/// A pressure curve: points from 0 to 1 across (the pen's pressure), 0 to 1 up (what a control
/// makes of it), straight between them. Without points, the pressure as it came.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Curve {
    pub points: Vec<(f32, f32)>,
}

impl Curve {
    /// A point's place as text, held to two places so the panel's JSON stays short.
    pub fn point_text(v: f32) -> String {
        format!("{:.2}", v.clamp(0.0, 1.0))
    }

    /// A curve that stands at one: the setting does not follow the pressure at all.
    pub fn flat() -> Curve {
        Curve { points: vec![(0.0, 1.0), (1.0, 1.0)] }
    }

    /// A curve that leans backwards: full at a light pen, falling to `end` at a heavy one (a wet
    /// brush's dilution does this: a light touch washes, a heavy one lays). SAI keeps them level
    /// — the mixing follows the brush over the paint, not the hand's pressure — and a curve the
    /// user draws can bend any of them.
    pub fn backwards(end: f32) -> Curve {
        Curve { points: vec![(0.0, 1.0), (1.0, end.clamp(0.0, 1.0))] }
    }

    pub fn eval(&self, p: f32) -> f32 {
        if self.points.is_empty() {
            return p.clamp(0.0, 1.0);
        }
        let p = p.clamp(0.0, 1.0);
        let mut last = (0.0_f32, self.points[0].1);
        for &(x, y) in &self.points {
            if p <= x {
                let (x0, y0) = last;
                let t = if x > x0 { (p - x0) / (x - x0) } else { 0.0 };
                return y0 + (y - y0) * t.clamp(0.0, 1.0);
            }
            last = (x, y);
        }
        last.1
    }

    /// The curve from `key = value` text: `0:1.0, 0.5:0.9, 1:0.6`.
    fn from_text(value: &str) -> Option<Curve> {
        let mut points = Vec::new();
        for part in value.split(',') {
            let (x, y) = part.trim().split_once(':')?;
            points.push((x.trim().parse::<f32>().ok()?, y.trim().parse::<f32>().ok()?));
        }
        if points.len() < 2 {
            return None;
        }
        Some(Curve { points })
    }

    /// The curve's points, held to 0..1 across and up, rising across, at most 16 of them.
    pub fn tidy(mut points: Vec<(f32, f32)>) -> Curve {
        points.retain(|(x, y)| x.is_finite() && y.is_finite());
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        points.dedup_by(|a, b| (a.0 - b.0).abs() < 0.001);
        points.truncate(16);
        let points =
            points.into_iter().map(|(x, y)| (unit(x), unit(y))).collect::<Vec<_>>();
        if points.len() < 2 {
            return Curve { points: Vec::new() };
        }
        Curve { points }
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.push(self.points.len().min(255) as u8);
        for &(x, y) in &self.points {
            out.push((x * 255.0 + 0.5) as u8);
            out.push((y * 255.0 + 0.5) as u8);
        }
    }

    fn read(bytes: &mut impl Iterator<Item = u8>) -> Curve {
        let mut points = Vec::new();
        let n = bytes.next().unwrap_or(0).min(16) as usize;
        for _ in 0..n {
            let (x, y) = match (bytes.next(), bytes.next()) {
                (Some(x), Some(y)) => (f32::from(x) / 255.0, f32::from(y) / 255.0),
                _ => break,
            };
            points.push((x, y));
        }
        Curve { points }
    }
}

/// What a brush of the motor is set to, as its data keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    /// The brush's size at full pressure, canvas pixels of diameter (the size slider's own, where
    /// the app's goes by, is handed to a stroke as it begins).
    pub size: f32,
    /// How small a light pen's dab stays, 0..1 of the size.
    pub min_size: f32,
    /// How much ink a full-pressure dab carries, 0..1.
    pub density: f32,
    /// How much ink a light pen's dab carries at the least, 0..1.
    pub min_density: f32,
    /// The edge of the dab: 0 soft all the way in, 1 hard at the rim.
    pub hardness: f32,
    /// How much paint the bristles pick up from the canvas, 0..1, as the pressure curve bends it.
    pub blending: f32,
    /// How watery the paint lays, 0..1, as the pressure curve bends it.
    pub dilution: f32,
    /// How long the brush holds what it has picked up before the foreground colour takes over,
    /// 0..1, as the pressure curve bends it.
    pub persistence: f32,
    /// How much the stroke's path is smoothed (the studio's stabiliser, 0..10).
    pub stabilizer: f32,
    /// How strongly the paper's tooth bites into the dab, 0..1.
    pub grain: f32,
    /// How much its dabs drag the paint under them, 0..1: 0 mixes pigment alone, 1 smears like a
    /// wet brush. What it drags is softened by `blur`.
    pub drag: f32,
    /// How much what a dragging dab picks up is blurred, 0..1.
    pub blur: f32,
    /// 0 normal, 1 vivid, 2 multiply.
    pub paint_mode: u8,
    /// Whether it takes paint away.
    pub eraser: bool,
    /// Whether its strokes keep their paint with the layer between strokes, wet, so the strokes
    /// after meet it (only where it drags: a brush that mixes pigment alone dries as it lays).
    pub keep_wet: bool,
    /// How many questions of what lies under a dab it asks: 1 its middle alone, 3 its middle and
    /// its two sides along the stroke.
    pub taps: u8,
    /// Whether the stroke's opacity is capped at the dab's ink (as SAI's density caps a stroke),
    /// rather than each dab building over the last towards the opacity slider.
    pub capped: bool,
    /// How much of its own ink a dab lays, over what the stroke's opacity slider says: the
    /// brush's own opacity, 0..1.
    pub opacity: f32,
    /// How far the mixes lean away from grey, as a chroma multiplier: 1 the mix as it comes, 1.2
    /// a fifth past itself, 2 twice as strong, 0 dulled to grey.
    pub saturation: f32,
    /// How much a mix keeps the brush's own lightness, 0..1: 0 the mix's as it comes, 1 the
    /// brush's lightness whatever it mixed with.
    pub lightness: f32,
    /// Blending, dilution and persistence, each bent by the pen's pressure.
    pub curves: [Curve; 3],
    /// The dab's tip as a picture (its grey, how much it paints: the app's straight greys, 255
    /// painting), in place of the hardness profile — a tip the user picked. None: the profile.
    pub tip: Option<(u32, u32, Vec<u8>)>,
}

impl Default for Params {
    fn default() -> Params {
        Params {
            size: 34.0,
            min_size: 0.15,
            density: 0.78,
            min_density: 0.10,
            hardness: 0.45,
            blending: 0.65,
            dilution: 0.35,
            persistence: 0.72,
            stabilizer: 4.0,
            grain: 0.18,
            drag: 0.0,
            blur: 0.0,
            paint_mode: 0,
            eraser: false,
            keep_wet: false,
            taps: 1,
            capped: false,
            opacity: 1.0,
            saturation: 1.0,
            lightness: 0.0,
            tip: None,
            curves: [Curve::flat(), Curve::flat(), Curve::flat()],
        }
    }
}

impl Params {
    /// The brush's data (see [`Params::write`]) as parameters; none if it isn't one. Version 1's
    /// brushes read with none of the newer settings, as they always drew. What is out of range is
    /// taken to its edge.
    pub fn read(bytes: &[u8]) -> Option<Params> {
        let after = bytes.strip_prefix(MAGIC)?;
        let (&version, after) = after.split_first()?;
        if version > 5 {
            return None;
        }
        let (reals, tail_from) = match version {
            1 => (10, 40),
            5 => (15, 60),
            _ => (12, 48),
        };
        let mut reals = vec![0.0_f32; reals];
        let (words, tail) = after.split_at(tail_from);
        let mut words = words.iter().copied();
        for v in &mut reals {
            let word: [u8; 4] = [words.next()?, words.next()?, words.next()?, words.next()?];
            *v = f32::from_le_bytes(word);
        }
        if reals.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let mut reals = reals.into_iter();
        let mut next = || reals.next().unwrap_or(0.0);
        let size = next();
        let min_size = next();
        let density = next();
        let min_density = next();
        let hardness = next();
        let blending = next();
        let dilution = next();
        let persistence = next();
        let stabilizer = next();
        let grain = next();
        // the first version's brushes carry none of the wet settings: they take the all-rounder's,
        // a quarter of a drag and the blur a third, so they paint as the wet ones do
        let (drag, blur) = if version >= 2 { (next(), next()) } else { (0.25, 0.3) };
        // the brush's own opacity, and the colour's corrections
        let (opacity, saturation, lightness) = match version {
            5 => (next().clamp(0.0, 1.0), next().clamp(0.0, 2.0), next().clamp(0.0, 1.0)),
            _ => (1.0, 1.2, 0.0),
        };
        let mut tail = tail.iter().copied();
        let mut next_byte = || tail.next().unwrap_or(0);
        let paint_mode = next_byte();
        let eraser = next_byte();
        let (keep_wet, taps, capped) = match version {
            1 => (false, 1, false),
            2 => (next_byte() != 0, next_byte().clamp(1, 3), false),
            _ => (next_byte() != 0, next_byte().clamp(1, 3), next_byte() != 0),
        };
        let curves = match version {
            1 => [Curve::flat(), Curve::flat(), Curve::flat()],
            _ => [Curve::read(&mut tail), Curve::read(&mut tail), Curve::read(&mut tail)],
        };
        let tip = if version < 4 {
            // (a version 3 write carried a tip, and read never took it: the picked tips were
            // written and lost. Version 4's and 5's read.)
            None
        } else {
            let has = tail.next().unwrap_or(0) != 0;
            if !has {
                None
            } else {
                let mut word = |_i: usize| -> u32 {
                    u32::from_le_bytes([
                        tail.next().unwrap_or(0),
                        tail.next().unwrap_or(0),
                        tail.next().unwrap_or(0),
                        tail.next().unwrap_or(0),
                    ])
                };
                let (width, height) = (word(0), word(1));
                let side = width.clamp(1, 2048) as usize;
                let side_y = height.clamp(1, 2048) as usize;
                let pixels = tail.take(side * side_y).collect();
                Some((width.min(2048), height.min(2048), pixels))
            }
        };
        Some(Params {
            size: size.max(1.0),
            min_size: unit(min_size),
            density: unit(density),
            min_density: unit(min_density),
            hardness: unit(hardness),
            blending: unit(blending),
            dilution: unit(dilution),
            persistence: unit(persistence),
            stabilizer: stabilizer.clamp(0.0, 10.0),
            grain: unit(grain),
            drag: unit(drag),
            blur: unit(blur),
            paint_mode: paint_mode.min(2),
            eraser: eraser != 0,
            keep_wet,
            taps,
            capped,
            opacity,
            saturation,
            lightness,
            curves,
            tip,
        })
    }

    /// The brush's data as it is kept with it (`Engine/Data.bin` of its folder).
    pub fn write(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.push(5);
        for v in [
            self.size,
            self.min_size,
            self.density,
            self.min_density,
            self.hardness,
            self.blending,
            self.dilution,
            self.persistence,
            self.stabilizer,
            self.grain,
            self.drag,
            self.blur,
            self.opacity,
            self.saturation,
            self.lightness,
        ] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        bytes.push(self.paint_mode);
        bytes.push(u8::from(self.eraser));
        bytes.push(u8::from(self.keep_wet));
        bytes.push(self.taps.clamp(1, 3));
        bytes.push(u8::from(self.capped));
        for curve in &self.curves {
            curve.write(&mut bytes);
        }
        // the tip picture, if the user picked one
        bytes.push(u8::from(self.tip.is_some()));
        if let Some((width, height, pixels)) = &self.tip {
            bytes.extend_from_slice(&width.to_le_bytes());
            bytes.extend_from_slice(&height.to_le_bytes());
            bytes.extend_from_slice(pixels);
        }
        bytes
    }
}

/// The magic a brush's data and a `.saimix` file's binary brush begin with; a version byte follows.
pub const MAGIC: &[u8; 6] = b"SAIMIX";

fn unit(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

/// Which of a brush's three curves a key names.
fn curve_at(key: &str) -> Option<usize> {
    if key.starts_with("blending") {
        Some(0)
    } else if key.starts_with("dilution") {
        Some(1)
    } else if key.starts_with("persistence") {
        Some(2)
    } else {
        None
    }
}

/// The brush's data from a `.saimix` file's section: `key = value` lines. What is missing stays as
/// the defaults say, what is out of range is taken to its edge.
pub fn data_from_text(section: &[(String, String)]) -> Vec<u8> {
    let mut p = Params { ..Params::default() };
    let value = |key: &str| -> Option<f32> {
        section.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).and_then(|(_, v)| v.trim().parse::<f32>().ok())
    };
    let word = |key: &str| -> Option<u8> {
        section.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).and_then(|(_, v)| {
            let v = v.trim();
            if v.eq_ignore_ascii_case("normal") {
                Some(0)
            } else if v.eq_ignore_ascii_case("vivid") {
                Some(1)
            } else if v.eq_ignore_ascii_case("multiply") {
                Some(2)
            } else {
                v.parse::<f32>().ok().map(|v| v as u8)
            }
        })
    };
    let yes = |key: &str| -> Option<bool> {
        section.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| {
            let v = v.trim().to_ascii_lowercase();
            v == "1" || v == "true" || v == "yes" || v == "on"
        })
    };
    if let Some(v) = value("size") {
        p.size = v.max(1.0);
    }
    if let Some(v) = value("min_size").or_else(|| value("minsize")) {
        p.min_size = unit(v);
    }
    if let Some(v) = value("density") {
        p.density = unit(v);
    }
    if let Some(v) = value("min_density").or_else(|| value("mindensity")) {
        p.min_density = unit(v);
    }
    if let Some(v) = value("hardness").or_else(|| value("softness").map(|v| 1.0 - v)) {
        p.hardness = unit(v);
    }
    if let Some(v) = value("blending") {
        p.blending = unit(v);
    }
    if let Some(v) = value("dilution") {
        p.dilution = unit(v);
    }
    if let Some(v) = value("persistence") {
        p.persistence = unit(v);
    }
    if let Some(v) = value("stabilizer") {
        p.stabilizer = v.clamp(0.0, 10.0);
    }
    if let Some(v) = value("grain").or_else(|| value("grain_strength")) {
        p.grain = unit(v);
    }
    if let Some(v) = value("drag") {
        p.drag = unit(v);
    }
    if let Some(v) = value("blur") {
        p.blur = unit(v);
    }
    if let Some(v) = word("paint_mode").or_else(|| word("paintmode")) {
        p.paint_mode = v.min(2);
    }
    if let Some(v) = yes("eraser") {
        p.eraser = v;
    }
    if let Some(v) = yes("keep_wet").or_else(|| yes("keepwet")) {
        p.keep_wet = v;
    }
    if let Some(v) = yes("capped").or_else(|| yes("cap_density")) {
        p.capped = v;
    }
    if let Some(v) = value("taps") {
        p.taps = v.clamp(1.0, 3.0) as u8;
    }
    if let Some(v) = value("opacity") {
        p.opacity = v.clamp(0.0, 1.0);
    }
    if let Some(v) = value("saturation").or_else(|| value("chroma")) {
        p.saturation = v.clamp(0.0, 2.0);
    }
    if let Some(v) = value("lightness") {
        p.lightness = v.clamp(0.0, 1.0);
    }
    for (key, value) in section {
        if let Some(at) = curve_at(key)
            && let Some(curve) = Curve::from_text(value)
        {
            p.curves[at] = Curve::tidy(curve.points);
        }
    }
    p.write()
}

// ---------------------------------------------------------------------------
// Linear light and OKLab
// ---------------------------------------------------------------------------

/// sRGB 0..1 to linear light, as the studio page's table does.
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear light 0..1 to sRGB, as the studio page's table does.
pub fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.0 {
        return 0.0;
    }
    if c >= 1.0 {
        return 1.0;
    }
    if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if edge0 >= edge1 {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Linear light to OKLab (Björn Ottosson's matrices), where a mix of two colours keeps the chroma
/// both brought: blue and red make a vivid purple, a long mix never drifts grey.
pub fn linear_to_oklab(c: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = c;
    let l = 0.412_221_47_f32.mul_add(r, 0.536_332_54 * g) + 0.051_445_993 * b;
    let m = 0.211_903_5_f32.mul_add(r, 0.680_699_5 * g) + 0.107_396_95 * b;
    let s = 0.088_302_46_f32.mul_add(r, 0.281_718_85 * g) + 0.629_978_7 * b;
    let (l_, m_, s_) = (l.cbrt(), m.cbrt(), s.cbrt());
    [
        0.210_454_26_f32.mul_add(l_, 0.793_617_8 * m_) - 0.004_072_047 * s_,
        1.977_998_5_f32.mul_add(l_, -2.428_592_2 * m_) + 0.450_593_7 * s_,
        0.025_904_037_f32.mul_add(l_, 0.782_771_77 * m_) - 0.808_675_77 * s_,
    ]
}

/// OKLab to linear light.
pub fn oklab_to_linear(c: [f32; 3]) -> [f32; 3] {
    let [l_, m_, s_] = [
        c[0] + 0.396_337_78_f32 * c[1] + 0.215_803_76 * c[2],
        c[0] - 0.105_561_35_f32 * c[1] - 0.063_854_17 * c[2],
        c[0] - 0.089_484_18_f32 * c[1] - 1.291_485_5 * c[2],
    ];
    let (l, m, s) = (l_.powi(3), m_.powi(3), s_.powi(3));
    [
        4.076_741_7_f32 * l - 3.307_711_6 * m + 0.230_969_93 * s,
        -1.268_438_f32 * l + 2.609_757_4 * m - 0.341_319_4 * s,
        -0.004_196_086_3_f32 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

/// `a` towards `b` by `t` in OKLab, held to linear light's range.
fn mix_oklab(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let (a, b) = (linear_to_oklab(a), linear_to_oklab(b));
    let mixed = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
    oklab_to_linear(mixed).map(|c| c.clamp(0.0, 1.0))
}

/// How much of its chroma a mix of the canvas keeps: a plain lerp pulls a mix towards grey, and
/// pigment is not to wash out, so the mix leans a fifth past itself away from grey.
/// [`mix_oklab`], with the mix's chroma held up: a blend of two colours keeps more of the
/// saturation the two brought.
fn mix_saturated(a: [f32; 3], b: [f32; 3], t: f32, keep: f32, most: f32) -> [f32; 3] {
    let mixed = mix_oklab(a, b, t);
    let lab = linear_to_oklab(mixed);
    let chroma = lab[1].hypot(lab[2]);
    if chroma < 0.0001 {
        return mixed;
    }
    // the correction leans on a real mix of two colours: a colour alone has nothing to push, and
    // a mix already as far as its two colours need no more (a correction applied again and again
    // to what it corrected is what walked a quiet blue round the wheel). The cap holds all the
    // same: a mix cut to the gamut by the channels can swing past its colours' chroma, and the
    // push brings it back to them either way, up or down.
    let mut want = if t > 0.0001 && t < 0.9999 && keep > 1.0 {
        (chroma * keep.clamp(1.0, 4.0)).min(most)
    } else {
        chroma.min(most)
    };
    if (want - chroma).abs() < 0.0001 {
        return mixed;
    }
    // the push keeps the hue: the chroma grows along the direction it already had, held to what
    // the gamut takes (a push past it, cut by the channels, is what turned blue purple)
    let (a_dir, b_dir) = (lab[1] / chroma, lab[2] / chroma);
    for _ in 0..8 {
        let pushed = [lab[0], a_dir * want, b_dir * want];
        let out = oklab_to_linear(pushed);
        if out.iter().all(|c| (-0.0001..=1.0001).contains(c)) {
            return out.map(|c| c.clamp(0.0, 1.0));
        }
        want *= 0.8;
    }
    mixed
}

// ---------------------------------------------------------------------------
// The paper's tooth, and a dab's tip
// ---------------------------------------------------------------------------

/// The side of the tooth's tile and of a tip.
pub const TEXTURE_SIDE: u32 = 128;

/// The studio page's tileable cold-press paper grain, one byte a pixel.
pub fn paper_grain() -> Vec<u8> {
    fn hash2d(ix: i32, iy: i32, period: i32) -> f32 {
        let x = ((ix % period) + period) % period;
        let y = ((iy % period) + period) % period;
        let mut n = x.wrapping_mul(374_761_393).wrapping_add(y.wrapping_mul(668_265_263));
        n = n.wrapping_mul(1_274_126_177) ^ (n >> 13);
        ((n ^ (n >> 16)) as u32) as f32 / 4_294_967_295.0
    }
    fn tile_noise(u: f32, v: f32, freq: i32) -> f32 {
        let (fx, fy) = ((u * freq as f32).fract(), (v * freq as f32).fract());
        let (ix, iy) = ((u * freq as f32).floor() as i32, (v * freq as f32).floor() as i32);
        let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
        let n00 = hash2d(ix, iy, freq);
        let n10 = hash2d(ix + 1, iy, freq);
        let n01 = hash2d(ix, iy + 1, freq);
        let n11 = hash2d(ix + 1, iy + 1, freq);
        let nx0 = n00 + (n10 - n00) * sx;
        let nx1 = n01 + (n11 - n01) * sx;
        nx0 + (nx1 - nx0) * sy
    }
    let side = TEXTURE_SIDE as usize;
    let mut grain = Vec::with_capacity(side * side);
    for y in 0..side {
        for x in 0..side {
            let (u, v) = (x as f32 / side as f32, y as f32 / side as f32);
            let n1 = tile_noise(u, v, 8);
            let n2 = tile_noise(u, v, 16);
            let n3 = tile_noise(u, v, 32);
            let combined = n1 * 0.45 + n2 * 0.35 + n3 * 0.20;
            grain.push((combined * 255.0 + 0.5) as u8);
        }
    }
    grain
}

/// A dab's tip: the studio page's radial hardness profile, a smoothstep from the edge `h` names
/// in to the rim, one byte a pixel.
pub fn tip_mask(hardness: f32) -> Vec<u8> {
    let side = TEXTURE_SIDE as usize;
    let half = side as f32 * 0.5;
    let mut tip = Vec::with_capacity(side * side);
    for y in 0..side {
        for x in 0..side {
            let (dx, dy) = (x as f32 + 0.5 - half, y as f32 + 0.5 - half);
            let r = (dx * dx + dy * dy).sqrt() / half;
            let mask = 1.0 - smoothstep(hardness * 0.98, 1.0, r);
            tip.push((mask * 255.0 + 0.5) as u8);
        }
    }
    tip
}

// ---------------------------------------------------------------------------
// Dabs
// ---------------------------------------------------------------------------

/// A dab, as the app takes it: 24 words.
#[derive(Clone, Copy, Debug, Default)]
pub struct Dab {
    pub x: f32,
    pub y: f32,
    pub diameter: f32,
    pub angle: f32,
    pub ratio: f32,
    pub opacity: f32,
    pub flow: f32,
    pub tip: u32,
    pub flags: u32,
    pub colour: [f32; 3],
    /// The texture's strength in the dab (the tooth, as its bite).
    pub strength: f32,
    pub texture_offset: (f32, f32),
    pub lightness: f32,
    pub threshold: f32,
    pub softness: f32,
    /// Where the dab drags: how much of what it lays is its colour, what is left the paint it
    /// moved.
    pub paint_share: f32,
    pub radius: f32,
    pub extra: [f32; 3],
    /// A dab that asks the colours under where it lands: how they are weighed (0 the disc).
    pub kind: u32,
}

/// Its own colour (the reservoir's), not the stroke's.
pub const OWN_COLOUR: u32 = 4;
/// It moves the paint under where the stroke's last lay to where it lies, as a smudge's.
pub const MOVES_PAINT: u32 = 16;
/// What it moves laid over what is there, never thinning it, rather than in its place.
pub const LAID_OVER: u32 = 256;
/// It picks up from elsewhere: as far from where it lies as words 20 and 21 say.
pub const PICKS_FROM: u32 = 1024;
/// What it picks up is blurred (word 22, 0..1) before it is laid.
pub const FILTERS: u32 = 4096;
/// It lays nothing: its engine is told the colours of the layer under it before the stroke's next
/// samples.
pub const TELLS_UNDER: u32 = 16384;
/// What it moves picked up from the layer as it was before the stroke.
pub const PICKS_BEFORE: u32 = 8192;

impl Dab {
    pub fn write(&self, out: &mut Vec<u8>) {
        let words: [u32; 24] = [
            self.x.to_bits(),
            self.y.to_bits(),
            self.diameter.to_bits(),
            self.angle.to_bits(),
            self.ratio.to_bits(),
            self.opacity.to_bits(),
            self.flow.to_bits(),
            self.tip,
            self.flags,
            self.colour[0].to_bits(),
            self.colour[1].to_bits(),
            self.colour[2].to_bits(),
            self.strength.to_bits(),
            self.texture_offset.0.to_bits(),
            self.texture_offset.1.to_bits(),
            self.lightness.to_bits(),
            self.threshold.to_bits(),
            self.softness.to_bits(),
            self.paint_share.to_bits(),
            self.radius.to_bits(),
            self.extra[0].to_bits(),
            self.extra[1].to_bits(),
            self.extra[2].to_bits(),
            self.kind,
        ];
        for w in words {
            out.extend_from_slice(&w.to_le_bytes());
        }
    }
}

// ---------------------------------------------------------------------------
// What a stroke keeps as it is drawn
// ---------------------------------------------------------------------------

/// Where a stroke starts, the colours of its layer under it, as the app hands them: a square's
/// left and top (canvas pixels), its side and its pixels (RGBA8, straight).
pub struct Under {
    pub x0: i32,
    pub y0: i32,
    pub side: u32,
    pub pixels: Vec<u8>,
}

impl Under {
    pub fn read(bytes: &[u8]) -> Option<Under> {
        let word = |i: usize| bytes.get(i * 4..i * 4 + 4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes);
        let (x0, y0, side) = (word(0)? as i32, word(1)? as i32, word(2)?);
        let pixels = bytes.get(12..)?.to_vec();
        (pixels.len() as u64 == u64::from(side) * u64::from(side) * 4).then_some(Under { x0, y0, side, pixels })
    }
}

/// A question of what lies under a dab, asked and not yet answered: how many taps it wanted, and
/// what has been told of them so far, each the premultiplied colour and alpha of a small disc —
/// with how much of what lies there is the stroke's own paint, so that it can be taken back out
/// of what is told (the app reads the layer as the stroke has laid it, its own dabs included),
/// and the blending and persistence the dab's own pressure bent.
struct Asking {
    taps: u8,
    told: Vec<[f32; 4]>,
    /// How the dab's pressure bent its blending and its persistence.
    bend: f32,
    hold: f32,
}

/// What a stroke of the motor is, from its first sample to its last.
pub struct Stroke {
    p: Params,
    /// The colour it paints in (sRGB 0..1) and the opacity slider, as the stroke began.
    colour: [f32; 3],
    opacity: f32,
    /// 0 paint, 1 erase, 2 smudge; 0 finger, 1 pen, 2 mouse.
    tool: u8,
    pointer: u8,
    /// The brush's size now (canvas pixels of diameter), as the size slider asks.
    diameter: f32,
    /// The paint the brush carries, in linear light, mixed in OKLab: its own colour where it
    /// started, and the canvas's paint taken in as it went, at the pace the blending and the
    /// persistence say.
    // (host tests read it)
    pub brush: [f32; 3],
    /// How much paint lay under the dabs it last asked about (0 where none), and whether any
    /// reading has come yet (the first dab's, from the square under where the stroke starts).
    canvas_alpha: f32,
    canvas_seen: bool,
    /// The path: the stabilised points (x, y, pressure), the stabiliser's own, where the input
    /// last was, how far to the next dab is carried and how many dabs have been laid.
    points: Vec<[f32; 3]>,
    stab: [f32; 3],
    last_raw: [f32; 3],
    distance_carry: f32,
    dab_count: u32,
    /// How fast the hand has been going on the mean (canvas pixels a millisecond), over the last
    /// few samples: the pressure a finger's stroke is made of, kept from swinging with the
    /// digitiser's sampling.
    vel_ema: f32,
    vel_ema2: f32,
    /// The last pressure a sample laid with, held so that the next can glide to it.
    last_pressure: f32,
    /// The pressure the mixing goes by, on the mean of the last few dabs, twice smoothed: the
    /// colour of the mix is not to swing dab to dab with the hand's tremor, whatever the size and
    /// the ink do.
    mix_pressure: f32,
    mix_pressure2: f32,
    /// What the canvas under the stroke reads, on the mean of the last few dabs: its colour
    /// Where the stroke last laid a dab, for the taps that ask its two sides.
    last_dab: [f32; 2],
    /// How much of a disc the dab's tip covers on the mean, by the weighing the app reads with:
    /// what its own paint takes of what a reading under it finds.
    mask_mean: f32,
    /// How long the brush's last dab holds what it has picked up, as its pressure bent it.
    last_holding: f32,
    /// The questions it has asked and not had answered yet.
    asking: Vec<Asking>,
    /// The answers, taken on one a dab: what the canvas held where each asked, and how far the
    /// brush takes it on. The answers come back in batches (the app tells them between its
    /// chunks of samples), and taken on all at once the brush's colour jumps in blocks along the
    /// stroke — taken on one a dab it follows the canvas as a gradient.
    pending: std::collections::VecDeque<([f32; 3], f32)>,
    /// What it has laid for the app, and what it still wants told.
    pub out: Vec<Dab>,
}

/// The distance a dab's centre may lie from the last point before the path takes it (canvas
/// pixels), as the studio page keeps its path from crowding.
const POINT_SPACE: f32 = 0.35;

/// How far apart dabs lie, as a share of the dab's radius, as the studio page spaces them.
const SPACING: f32 = 0.16;

/// The pressure a tap lays with, before any movement tells how fast the hand went.
const TAP_PRESSURE: f32 = 0.45;

/// How much of a disc a tip of `hardness` covers on the mean, by the weighing the app reads a
/// dab's under with (each pixel by 1 − (d / r)²): what its own paint takes of what a reading
/// under it finds, so that a reading's own part can be taken back out.
fn mask_mean_of(hardness: f32) -> f32 {
    let (mut weight, mut covered) = (0.0_f64, 0.0_f64);
    for i in 0..200 {
        let r = (i as f64 + 0.5) / 200.0;
        let w = 1.0 - r * r;
        let m = 1.0 - smoothstep(hardness * 0.98, 1.0, r as f32) as f64;
        weight += w;
        covered += w * m;
    }
    if weight > 0.0 { (covered / weight) as f32 } else { 0.0 }
}

impl Stroke {
    pub fn new(p: Params, colour: [f32; 3], opacity: f32, diameter: f32, tool: u8, pointer: u8, under: Option<Under>) -> Stroke {
        let fg = colour.map(srgb_to_linear);
        let mut stroke = Stroke {
            p,
            colour,
            opacity: opacity.clamp(0.0, 1.0),
            diameter: diameter.max(1.0),
            tool,
            pointer,
            brush: fg,
            canvas_alpha: 0.0,
            canvas_seen: false,
            points: Vec::new(),
            stab: [0.0; 3],
            last_raw: [0.0; 3],
            distance_carry: 0.0,
            dab_count: 0,
            vel_ema: 0.0,
            vel_ema2: 0.0,
            last_pressure: -1.0,
            mix_pressure: 1.0,
            mix_pressure2: 1.0,
            last_dab: [0.0; 2],
            mask_mean: 0.85,
            last_holding: 0.72,
            asking: Vec::new(),
            pending: std::collections::VecDeque::new(),
            out: Vec::new(),
        };
        stroke.mask_mean = mask_mean_of(stroke.p.hardness);
        stroke.last_holding = stroke.p.persistence;
        // the first dab's pickup: what the canvas holds under where the stroke starts, weighed as
        // the studio page weighs what lies under a dab's footprint. The paint of the strokes
        // before mixes in whole while it is still wet (the brush says it stays wet between
        // strokes); dried, only a little of it does.
        if !stroke.p.eraser
            && let Some(under) = under
        {
            // how much paint lies under where the stroke starts, for the dilution's gate (SAI's
            // dilution holds a brush back over blank canvas alone); the mixing itself takes the
            // canvas's paint in dab by dab, as the answers come
            let radius = (stroke.diameter * 0.5).min(under.side as f32 * 0.5 - 2.0).max(0.5);
            let (cx, cy) = (under.x0 as f32 + under.side as f32 * 0.5, under.y0 as f32 + under.side as f32 * 0.5);
            if let Some((alpha, colour)) = sample_under(&under, cx, cy, radius, stroke.p.hardness) {
                stroke.canvas_alpha = alpha;
                stroke.canvas_seen = true;
                // the first dab's pickup, as the reference stamp does at its first touch: the
                // brush's paint pulled towards the canvas's by the blending, as far as there is
                // paint there
                let pick = (stroke.p.blending * alpha).clamp(0.0, 1.0);
                let canvas_lin = colour.map(srgb_to_linear);
                let pick_lin = [
                    stroke.brush[0] + (canvas_lin[0] - stroke.brush[0]) * pick,
                    stroke.brush[1] + (canvas_lin[1] - stroke.brush[1]) * pick,
                    stroke.brush[2] + (canvas_lin[2] - stroke.brush[2]) * pick,
                ];
                // how far the mixes lean from grey is the brush's to say, capped at the more
                // saturated of the two colours it mixed
                let chroma = |c: [f32; 3]| {
                    let lab = linear_to_oklab(c);
                    lab[1].hypot(lab[2])
                };
                let most = chroma(stroke.brush).max(chroma(canvas_lin));
                stroke.brush = mix_saturated(pick_lin, stroke.brush, (stroke.p.persistence * stroke.p.curves[2].eval(1.0)).clamp(0.0, 1.0), stroke.p.saturation, most);
            }
        }
        stroke
    }


    /// The stroke's samples, each smoothed by the stabiliser, walked along the spline and laid.
    pub fn add(&mut self, samples: &[[f32; 7]]) {
        let alpha = if self.p.stabilizer <= 0.001 {
            1.0
        } else {
            (1.0 - self.p.stabilizer / 11.2).max(0.08)
        };
        for s in samples {
            let (x, y, pressure, ms) = (s[0], s[1], s[2], s[6]);
            // the pressure the dab lays with: a pen's as it came; a finger's or a mouse's made of
            // how fast the hand goes, as the studio page makes one — the speed followed over the
            // last few samples, for the digitiser's sampling is not to swing it dab to dab
            let raw = match self.pointer {
                1 => pressure.clamp(0.0, 1.0),
                _ if pressure != 1.0 && pressure.is_finite() => pressure.clamp(0.0, 1.0),
                _ => {
                    let dt = (ms - self.last_raw[2]).max(1.0);
                    let dist = (x - self.last_raw[0]).hypot(y - self.last_raw[1]);
                    let velocity = dist / dt;
                    self.vel_ema += (velocity - self.vel_ema) * 0.35;
                    self.vel_ema2 += (self.vel_ema - self.vel_ema2) * 0.35;
                    let vel = (0.92 - self.vel_ema2 * 0.22).clamp(0.32, 0.95);
                    vel * (0.45 + 0.55 * ((self.dab_count as f32 + 1.0) / 5.0).min(1.0))
                }
            };
            self.last_raw = [x, y, ms];
            // and the pressure the dab lays with no jump past this per sample either (the
            // stroke's first sample sets it as it came)
            let raw = if self.last_pressure < 0.0 {
                raw
            } else {
                self.last_pressure + (raw - self.last_pressure).clamp(-0.06, 0.06)
            };
            self.last_pressure = raw;
            // where the stroke touches down, it lays its first dab at once, as the studio page's
            // first touch does
            if self.points.is_empty() {
                let init = if self.pointer == 1 || (pressure.is_finite() && pressure != 1.0) { raw } else { TAP_PRESSURE };
                self.stab = [x, y, init.clamp(0.02, 1.0)];
                self.stamp(x, y, self.stab[2]);
                self.points.push(self.stab);
                continue;
            }
            // the stabiliser: an average that leans towards where the hand is
            self.stab[0] += (x - self.stab[0]) * alpha;
            self.stab[1] += (y - self.stab[1]) * alpha;
            self.stab[2] += (raw - self.stab[2]) * alpha.max(0.25);
            let last = *self.points.last().unwrap_or(&self.stab);
            if (self.stab[0] - last[0]).hypot(self.stab[1] - last[1]) < POINT_SPACE {
                continue;
            }
            self.points.push(self.stab);
            let n = self.points.len();
            if n == 2 {
                self.segment([self.points[0], self.points[0], self.points[1], self.points[1]]);
            } else if n >= 4 {
                let seg = [self.points[n - 4], self.points[n - 3], self.points[n - 2], self.points[n - 1]];
                self.segment(seg);
            }
        }
    }

    /// The spline from `p0` through `p3`, dabbed as the studio page's walk does: far enough apart
    /// that their overlap makes a ribbon, near enough that none shows.
    fn segment(&mut self, [p0, p1, p2, p3]: [[f32; 3]; 4]) {
        let seg_dist = (p2[0] - p1[0]).hypot(p2[1] - p1[1]);
        let steps = (seg_dist * 1.5).ceil().max(4.0) as i32;
        let catmull = |a: f32, b: f32, c: f32, d: f32, t: f32| {
            let (t2, t3) = (t * t, t * t * t);
            0.5 * (2.0 * b + (-a + c) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2 + (-a + 3.0 * b - 3.0 * c + d) * t3)
        };
        let mut prev = p1;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let p = [
                catmull(p0[0], p1[0], p2[0], p3[0], t),
                catmull(p0[1], p1[1], p2[1], p3[1], t),
                catmull(p0[2], p1[2], p2[2], p3[2], t).clamp(0.02, 1.0),
            ];
            let dist = (p[0] - prev[0]).hypot(p[1] - prev[1]);
            let radius = self.radius_at(p[2]);
            let spacing = (radius * SPACING).max(0.45);
            let mut walked = 0.0;
            while self.distance_carry + (dist - walked) >= spacing {
                let needed = spacing - self.distance_carry;
                walked += needed;
                let frac = if dist > 0.0001 { walked / dist } else { 0.0 };
                self.stamp(prev[0] + (p[0] - prev[0]) * frac, prev[1] + (p[1] - prev[1]) * frac, prev[2] + (p[2] - prev[2]) * frac);
                self.distance_carry = 0.0;
            }
            self.distance_carry += dist - walked;
            prev = p;
        }
    }

    /// The dab's radius at `pressure` (canvas pixels), as the studio page's size is.
    fn radius_at(&self, pressure: f32) -> f32 {
        let factor = self.p.min_size + (1.0 - self.p.min_size) * pressure.powf(0.85);
        (self.diameter * 0.5 * factor).max(0.5)
    }

    /// A dab at `x`, `y`, laid with `pressure`: its ink taken from the reservoir (what the canvas
    /// and the foreground colour have made of each other so far, in OKLab), its bite from the
    /// paper's tooth, and its questions of what lies under it for the next.
    fn stamp(&mut self, x: f32, y: f32, pressure: f32) {
        let p = &self.p;
        let radius = self.radius_at(pressure);
        let density = p.min_density + (1.0 - p.min_density) * pressure.powf(0.7);
        let dab_density = (p.density * density).clamp(0.0, 1.0);
        let tip_mask_depth = if p.eraser { 0.5 } else { 0.45 };
        // the pressure the mixing goes by, on the mean of the last few dabs: the colour of the
        // mix follows the hand's pressure slowly, whatever the tremor does to a dab's own
        if self.dab_count == 0 {
            self.mix_pressure = pressure;
            self.mix_pressure2 = pressure;
        } else {
            self.mix_pressure += (pressure - self.mix_pressure) * 0.25;
            self.mix_pressure2 += (self.mix_pressure - self.mix_pressure2) * 0.25;
            // and no jump past this per dab, whatever the input did: the colour of the mix glides
            self.mix_pressure2 =
                self.mix_pressure2.clamp(self.mix_pressure2 - 0.04, self.mix_pressure2 + 0.04);
        }
        let mix_p = self.mix_pressure2;
        // what the pressure bends: a light touch blends more and lays less watery, a heavy one
        // deposits clean
        let (bending, watery) = (
            p.blending * p.curves[0].eval(mix_p),
            p.dilution * p.curves[1].eval(mix_p),
        );
        let holding = p.persistence * p.curves[2].eval(mix_p);

        let mut dab = Dab { x, y, diameter: radius * 2.0, opacity: self.opacity, ratio: 1.0, ..Dab::default() };

        if p.eraser || self.tool == 1 {
            // takes paint away as the studio page's eraser does: the tooth bites the same
            dab.flow = dab_density * p.opacity;
            dab.strength = p.grain * (1.0 - dab_density * tip_mask_depth);
            self.out.push(dab);
            self.dab_count += 1;
            self.last_dab = [x, y];
            return;
        }

        // the deposit, as the reference stamp computes it: the dilution lowers the fresh ink,
        // the taper keeps a blending brush from leaving blobs on the empty canvas, and over
        // paint a blending brush keeps a smudge floor; the brush's own opacity holds it down
        // besides (the app's smudge path reads the flow, not a dab's opacity, so this is where
        // the brush's own goes)
        let mut deposit = dab_density * (1.0 - watery * 0.82) * p.opacity;
        // the taper: over blank canvas a blending brush lays as little as its blending says
        let taper = (1.0 - bending) + bending * self.canvas_alpha;
        deposit *= taper;
        // over existing paint, a blending brush keeps a little smudge in it
        if p.blending > 0.5 && self.canvas_alpha > 0.05 {
            deposit = deposit.max(dab_density * 0.14 * p.blending * self.canvas_alpha * p.opacity);
        }

        // the colour it lays: the reservoir, its lightness kept to the brush's own as far as the
        // brush says, then the studio page's vivid lightness-kept chroma
        let mut mix_linear = self.brush;
        if p.lightness > 0.001 {
            let lab = linear_to_oklab(mix_linear);
            let own = linear_to_oklab(self.colour.map(srgb_to_linear));
            mix_linear = oklab_to_linear([lab[0] + (own[0] - lab[0]) * p.lightness, lab[1], lab[2]])
                .map(|c| c.clamp(0.0, 1.0));
        }
        let mut mix = mix_linear.map(linear_to_srgb);
        if p.paint_mode == 1 {
            let lum = 0.2126 * mix[0] + 0.7152 * mix[1] + 0.0722 * mix[2];
            for c in &mut mix {
                *c = (*c - lum).mul_add(1.12, lum).clamp(0.0, 1.0);
            }
        }

        dab.flow = deposit.clamp(0.0, 1.0);
        dab.colour = mix;
        dab.strength = p.grain * (1.0 - dab_density * tip_mask_depth);
        self.last_holding = holding;

        let dragging = p.drag > 0.001 && self.tool != 1;
        if dragging {
            // a wet brush: what it lays is the paint it carries as much as its own colour, laid
            // over what is there, softened where the blur says. What it carries is the canvas as
            // the stroke found it, a little way back along the path — the paint the brush picked
            // up as it came — so what it drags travels with it and trails out of the paint it
            // crossed, and what it lays mixes its own colour in by how much it drags. What it
            // lays of it is still the deposit: the dilution waters even a dragging brush.
            let drag = p.drag * p.curves[0].eval(mix_p);
            // what a dragging brush lays of it is its deposit, held at least to its drag where
            // there is paint to carry: over blank canvas there is nothing to drag, and the
            // deposit alone lays (the dilution waters it there, as SAI's does)
            let drag_floor = if self.canvas_alpha > 0.05 { drag } else { 0.0 };
            dab.flow = deposit.max(drag_floor).clamp(0.0, 1.0);
            dab.flags = OWN_COLOUR | MOVES_PAINT | PICKS_FROM | PICKS_BEFORE | LAID_OVER;
            let back = radius * (1.0 + p.drag);
            let (dx, dy) = match self.points.len() {
                0..=1 => (0.0_f32, 0.0_f32),
                _ => {
                    let (px, py) = (x - self.last_dab[0], y - self.last_dab[1]);
                    let d = (px * px + py * py).sqrt();
                    if d > 0.01 { (px / d, py / d) } else { (0.0, 0.0) }
                }
            };
            dab.extra[0] = -dx * back;
            dab.extra[1] = -dy * back;
            dab.paint_share = (1.0 - drag).clamp(0.0, 1.0);
            let blur = p.blur;
            if blur > 0.001 {
                dab.flags |= FILTERS;
                dab.extra[2] = blur;
            }
        } else {
            dab.flags = OWN_COLOUR;
        }
        // where the brush caps its stroke at its ink, as SAI's density caps a stroke: the dab
        // asks towards that, never past it and never back
        if p.capped && !p.eraser {
            dab.opacity = dab_density;
        }
        self.out.push(dab);
        self.last_dab = [x, y];

        // what the canvas held where an earlier dab asked, taken on now, one step a dab: the
        // brush's colour follows the canvas as a gradient, not in the blocks a batch would make
        if let Some((target, step)) = self.pending.pop_front() {
            self.brush = mix_oklab(self.brush, target, step);
        }

        // what lies under where it landed, for the reservoir before the next dabs: its middle, and
        // where the brush asks, its two sides along the stroke, so a stroke crossing a colour's
        // edge carries the gradient it finds
        if bending > 0.001 {
            let taps = if p.taps >= 3 { 3 } else { 1 };
            self.asking.push(Asking { taps: taps as u8, told: Vec::new(), bend: bending, hold: holding });
            self.out.push(Dab { x, y, diameter: radius * 2.0, flags: TELLS_UNDER, kind: 0, ..Dab::default() });
            if taps == 3 {
                let (dx, dy) = match self.points.len() {
                    0..=1 => (0.0, 0.0),
                    _ => {
                        let (px, py) = (x - self.last_dab[0], y - self.last_dab[1]);
                        let d = (px * px + py * py).sqrt();
                        if d > 0.01 {
                            (px / d, py / d)
                        } else {
                            (0.0, 0.0)
                        }
                    }
                };
                for side in [-1.0_f32, 1.0] {
                    self.out.push(Dab {
                        x: x + dx * radius * 0.45 * side,
                        y: y + dy * radius * 0.45 * side,
                        diameter: radius * 0.9,
                        flags: TELLS_UNDER,
                        kind: 0,
                        ..Dab::default()
                    });
                }
            }
        }
        self.dab_count += 1;
    }

    /// The colours under the dabs it asked about (premultiplied, in order): each dab's answers
    /// make one reading, the readings weighed to a mean of what lies under the whole dab — the
    /// dab's own paint taken back out first, for the app reads the layer as the stroke has laid
    /// it, its own dabs included, where SAI's brush reads the canvas before its dab. Where there
    /// is paint under the dab, the brush's colour leans towards what mixing the canvas with the
    /// foreground colour makes, as far as the brush's blending says, at the pace its persistence
    /// allows; over blank canvas neither acts, and the brush keeps its load, as SAI's does.
    pub fn told(&mut self, told: &[[f32; 4]]) {
        for c in told {
            let Some(asking) = self.asking.first_mut() else { break };
            asking.told.push(*c);
            if (asking.told.len() as u8) < asking.taps {
                continue;
            }
            let Asking { taps: _, told: taps, bend, hold } = self.asking.remove(0);
            // the dab's whole reading: its taps to a mean, the colour by how much paint each
            // found. What is read is the canvas as the stroke has laid it, this dab's paint
            // included, and the brush takes that as it comes — a wet brush passing over its own
            // work picks it up too, and none of it is to swing the mix dab to dab: the reading
            // eases towards what the canvas holds at half a dab's pace
            let (mut weight, mut alpha_weight, mut colour) = (0.0_f64, 0.0_f64, [0.0_f64; 3]);
            for (i, t) in taps.iter().enumerate() {
                let tap_weight = if i == 0 { 1.0 } else { 0.5 };
                let a = f64::from(t[3].clamp(0.0, 1.0));
                weight += tap_weight;
                alpha_weight += tap_weight * a;
                if a > 0.0001 {
                    let lin = [
                        srgb_to_linear(t[0] / a as f32),
                        srgb_to_linear(t[1] / a as f32),
                        srgb_to_linear(t[2] / a as f32),
                    ];
                    for (s, v) in colour.iter_mut().zip(lin) {
                        *s += tap_weight * a * f64::from(v);
                    }
                }
            }
            let alpha = if weight > 0.0 { (alpha_weight / weight) as f32 } else { 0.0 };
            // the mixing, as the reference studio's stamp does: the brush picks the canvas's
            // paint up by the blending, and the persistence says how much of the pick is kept
            // against the brush's own colour replenishing it — a high persistence keeps what it
            // picked up, a low one brings the brush's colour back. The reading is taken as it
            // is, dab by dab: the colour follows the hand.
            if alpha_weight > 0.0001 {
                let canvas: [f32; 3] = colour.map(|c| (c / alpha_weight) as f32);
                // 1) the pick: the brush's paint pulled towards the canvas's, by the blending
                let pick = bend.clamp(0.0, 1.0);
                let picked = [
                    self.brush[0] + (canvas[0] - self.brush[0]) * pick,
                    self.brush[1] + (canvas[1] - self.brush[1]) * pick,
                    self.brush[2] + (canvas[2] - self.brush[2]) * pick,
                ];
                // 2) the persistence: how strongly the pick is kept, against the brush's own
                // colour replenishing it. How far the mixes lean from grey is the brush's to
                // say, capped at the more saturated of the two colours it mixed
                let hold = hold.clamp(0.0, 1.0);
                let own = self.colour.map(srgb_to_linear);
                let chroma = |c: [f32; 3]| {
                    let lab = linear_to_oklab(c);
                    lab[1].hypot(lab[2])
                };
                let most = chroma(own).max(chroma(picked));
                let kept = mix_saturated(picked, own, hold, self.p.saturation, most);
                // the reservoir as it now is, taken on by the next dab laid
                self.pending.push_back((kept, 1.0));
                // a batch far longer than the dabs lay one a dab: take the oldest on at once,
                // so the queue never lags the stroke whole
                while self.pending.len() > 32 {
                    if let Some((kept, _)) = self.pending.pop_front() {
                        self.brush = kept;
                    }
                }
                self.canvas_alpha = alpha;
            } else {
                // over blank canvas nothing is picked up: the brush keeps its load
                self.canvas_alpha = 0.0;
            }
            self.canvas_seen = true;
        }
    }

    /// The stroke's end: the spline's tail, laid as the studio page lets a stroke go.
    pub fn finish(&mut self) {
        let n = self.points.len();
        if n >= 3 {
            let seg = [self.points[n - 3], self.points[n - 2], self.points[n - 1], self.points[n - 1]];
            self.segment(seg);
        }
    }
}

/// The colour and alpha the canvas holds under a dab's footprint, as the studio page's Step A
/// weighs them: each pixel by the dab's own radial mask, the colour by how much paint is there.
fn sample_under(under: &Under, cx: f32, cy: f32, radius: f32, hardness: f32) -> Option<(f32, [f32; 3])> {
    let side = under.side as usize;
    let half = radius.max(0.5);
    let x0 = (cx - half).floor() as i32;
    let y0 = (cy - half).floor() as i32;
    let x1 = (cx + half).ceil() as i32;
    let y1 = (cy + half).ceil() as i32;
    let (mut sum_weight, mut sum_alpha_weight, mut colour) = (0.0_f64, 0.0_f64, [0.0_f64; 3]);
    for py in y0..=y1 {
        for px in x0..=x1 {
            let (dx, dy) = (px as f32 + 0.5 - cx, py as f32 + 0.5 - cy);
            let d2 = dx * dx + dy * dy;
            if d2 >= half * half {
                continue;
            }
            let r = d2.sqrt() / half;
            let weight = (1.0 - smoothstep(hardness * 0.95, 1.0, r)) as f64;
            sum_weight += weight;
            let (ix, iy) = (px - under.x0, py - under.y0);
            if ix < 0 || iy < 0 || ix >= side as i32 || iy >= side as i32 {
                continue;
            }
            let at = (iy as usize * side + ix as usize) * 4;
            let Some(p) = under.pixels.get(at..at + 4) else { continue };
            let a = f64::from(p[3]) / 255.0;
            if a > 0.0001 {
                let aw = weight * a;
                sum_alpha_weight += aw;
                for (s, v) in colour.iter_mut().zip(p[..3].iter()) {
                    *s += f64::from(*v) / 255.0 * aw;
                }
            }
        }
    }
    if sum_alpha_weight <= 0.0001 {
        return Some((0.0, [0.0; 3]));
    }
    let alpha = sum_alpha_weight / sum_weight;
    let colour = colour.map(|c| (c / sum_alpha_weight) as f32);
    Some((alpha as f32, colour))
}

// ---------------------------------------------------------------------------
// How a brush looks to the app
// ---------------------------------------------------------------------------

/// How a brush of the motor looks: its tip (the hardness profile), how its dabs build up (each
/// over the last, as the studio page's dabs do), its blend mode, whether it erases, the paper's
/// tooth as the texture its dabs read where they land, whether its dabs move paint and what the
/// strokes of one that does keep with their layer between strokes, and how big a square of its
/// layer's colours under where it starts it wants.
pub fn look(p: &Params) -> Vec<u8> {
    let mut look = Record::new();
    let mut tip = Record::new();
    // the tip: the user's picture where there is one, the hardness profile where there is not
    let (tip_width, tip_height, pixels) = match &p.tip {
        Some((width, height, pixels)) if !pixels.is_empty() => (*width, *height, pixels.clone()),
        _ => (TEXTURE_SIDE, TEXTURE_SIDE, tip_mask(p.hardness)),
    };
    tip.word(1, tip_width).word(2, tip_height).field(3, &pixels);
    look.field(1, &tip.bytes());
    // each dab laid over the last, or towards the dab's ink and never past it (SAI's density
    // capping a stroke), as the brush says
    look.byte(2, u8::from(p.capped && !p.eraser));
    if p.paint_mode == 2 {
        look.word(3, 1);
    }
    if p.eraser {
        look.byte(4, 1);
    }
    if p.grain > 0.001 {
        let mut texture = Record::new();
        let grain = paper_grain();
        // the tooth, softly: the strength takes the texture away, not the paint
        texture.word(1, TEXTURE_SIDE).word(2, TEXTURE_SIDE).field(3, &grain).real(4, 1.0).word(5, 48);
        look.field(5, &texture.bytes());
    }
    let dragging = p.drag > 0.001 && !p.eraser;
    if dragging {
        // its dabs move paint: a wet brush's smear
        look.byte(9, 1);
        if p.keep_wet {
            // the paint its strokes lay stays with the layer, wet, for the strokes after
            look.byte(12, 1);
        }
    }
    if !p.eraser && p.blending > 0.001 {
        // the colours under where the stroke starts, for its first dab's pickup
        look.word(11, 256);
    }
    look.bytes()
}

// ---------------------------------------------------------------------------
// A .saimix file
// ---------------------------------------------------------------------------

/// The brushes a `.saimix` file holds: each section's name and its data (the same bytes a brush's
/// `Engine/Data.bin` keeps).
pub fn read_saimix(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let text = std::str::from_utf8(bytes).unwrap_or_default();
    let mut brushes = Vec::new();
    let mut name = String::new();
    let mut section: Vec<(String, String)> = Vec::new();
    let flush = |name: &str, section: &mut Vec<(String, String)>, brushes: &mut Vec<(String, Vec<u8>)>| {
        if !section.is_empty() {
            let name = if name.trim().is_empty() { "Brush".to_owned() } else { name.trim().to_owned() };
            brushes.push((name, data_from_text(section)));
            section.clear();
        }
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            flush(&name, &mut section, &mut brushes);
            name = inner.trim().to_owned();
        } else if let Some((key, value)) = line.split_once('=') {
            section.push((key.trim().to_owned(), value.trim().to_owned()));
        }
    }
    flush(&name, &mut section, &mut brushes);
    brushes
}
