use sai_wet_mix::motor::*;

fn under_square(colour: [u8; 4], side: u32) -> Under {
    let mut pixels = Vec::new();
    for _ in 0..side * side {
        pixels.extend_from_slice(&colour);
    }
    let bytes = {
        let mut b = Vec::new();
        b.extend_from_slice(&0_i32.to_le_bytes());
        b.extend_from_slice(&0_i32.to_le_bytes());
        b.extend_from_slice(&side.to_le_bytes());
        b.extend_from_slice(&pixels);
        b
    };
    Under::read(&bytes).unwrap()
}

#[test]
fn initial_pickup_mixes_the_canvas() {
    let p = Params { blending: 0.65, dilution: 0.35, persistence: 0.72, ..Params::default() };
    // blue canvas, blue colour: the reservoir is blue
    let mut s = Stroke::new(p, [0.0, 0.0, 1.0], 1.0, 34.0, 0, 1, Some(under_square([0, 0, 255, 255], 256)));
    assert!(s.brush[0] < 0.001 && s.brush[2] > 0.999, "blue on blue is blue: {:?}", s.brush);
    // a dab asks what lies under it, and the red it finds is told back: the reservoir moves to
    // purple
    // a few dabs over the red, each told what it found: the reading eases, the brush follows
    for step in 0..6 {
        s.add(&[[100.0 + step as f32 * 3.0, 100.0, 1.0, 0.0, 0.0, 0.0, step as f32 * 8.0]]);
        let asks = s.out.iter().filter(|d| d.flags & TELLS_UNDER != 0).count();
        assert!(asks > 0, "it asks");
        s.told(&vec![[1.0, 0.0, 0.0, 1.0]; asks]);
    }
    println!("after red: {:?}", s.brush);
    assert!(s.brush[0] > 0.2, "red picked up from the first dabs: {:?}", s.brush);
    assert!(s.brush[2] > 0.2, "blue kept: {:?}", s.brush);
}

#[test]
fn stamps_carry_the_reservoir_and_drag() {
    let p = Params { blending: 0.65, dilution: 0.35, persistence: 0.72, drag: 0.25, blur: 0.05, taps: 3, ..Params::default() };
    let mut s = Stroke::new(p, [0.0, 0.0, 1.0], 1.0, 34.0, 0, 1, None);
    let samples: Vec<[f32; 7]> = (0..8).map(|i| [100.0 + i as f32 * 4.0, 100.0, 1.0, 0.0, 0.0, 0.0, i as f32 * 8.0]).collect();
    s.add(&samples);
    let paint: Vec<&Dab> = s.out.iter().filter(|d| d.flags & TELLS_UNDER == 0).collect();
    let asks = s.out.iter().filter(|d| d.flags & TELLS_UNDER != 0).count();
    assert!(asks > 0, "it asks what lies under its dabs");
    assert!(paint.iter().all(|d| d.flags & OWN_COLOUR != 0), "own colour");
    assert!(paint.iter().all(|d| d.flags & MOVES_PAINT != 0 && d.flags & PICKS_BEFORE != 0), "it drags: {:?}", paint.first().map(|d| d.flags));
    let drag = paint.first().unwrap();
    assert!((drag.paint_share - 0.75).abs() < 0.01, "the share of its colour: {}", drag.paint_share);
    // mixing: the taps answered red, the next dabs are purple
    let told: Vec<[f32; 4]> = std::iter::repeat([1.0, 0.0, 0.0, 1.0]).take(asks).collect();
    s.out.clear();
    s.told(&told);
    s.add(&samples);
    let purple = s.out.iter().find(|d| d.flags & TELLS_UNDER == 0).unwrap();
    println!("after red told: {:?}", purple.colour);
    assert!(purple.colour[0] > 0.2, "the next dabs carry the red: {:?}", purple.colour);
}

#[test]
fn the_brush_preset_s_mix_over_red_reaches_purple() {
    // the Brush's preset as the brushset keeps it
    let curve = || {
        let mut c = vec![2u8];
        for (x, y) in [(0u8, 255u8), (255, 0)] { c.push(x); c.push(y); }
        c
    };
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"SAIMIX"); bytes.push(2);
    for v in [34.0f32, 0.15, 0.78, 0.10, 0.45, 0.65, 0.35, 0.72, 4.0, 0.18, 0.25, 0.05] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes.push(0); bytes.push(0); bytes.push(1); bytes.push(3);
    bytes.extend_from_slice(&vec![0]); bytes.extend_from_slice(&curve()); bytes.extend_from_slice(&vec![0]);
    let p = Params::read(&bytes).unwrap();
    let mut s = Stroke::new(p, [0.0, 0.0, 1.0], 1.0, 34.0, 0, 1, Some(under_square([0, 0, 255, 255], 256)));
    // 40 dabs, each told the red it asked about
    for step in 0..40 {
        let samples: Vec<[f32; 7]> = (0..1).map(|i| [100.0 + (step * 4 + i) as f32 * 4.0, 100.0, 1.0, 0.0, 0.0, 0.0, (step * 4 + i) as f32 * 8.0]).collect();
        s.out.clear();
        s.add(&samples);
        let asks = s.out.iter().filter(|d| d.flags & TELLS_UNDER != 0).count();
        let told: Vec<[f32; 4]> = std::iter::repeat([1.0, 0.0, 0.0, 1.0]).take(asks).collect();
        s.told(&told);
        if step % 8 == 0 {
            let laid = s.out.iter().find(|d| d.flags & TELLS_UNDER == 0).unwrap();
            println!("dab {step}: reservoir {:?} laid {:?}", s.brush, laid.colour);
        }
    }
    println!("final reservoir: {:?}", s.brush);
    assert!(s.brush[0] > 0.3, "a brush over red for a stroke's length leans to what blending makes of red: {:?}", s.brush);
}

/// A quiet blue, laid over the same blue again and again, stays that blue: a correction of the
/// mixes applied again and again is what walked it round the wheel to a purple, and piled its
/// chroma past anything either colour had.
#[test]
fn a_mix_correction_keeps_the_hue_and_the_chroma_of_its_colours() {
    // a blue with some grey in it
    let fg = [0.25_f32, 0.35, 0.7];
    let mut p = Params::default();
    p.blending = 0.65;
    p.persistence = 0.72;
    p.saturation = 1.2;
    let mut stroke = Stroke::new(p.clone(), fg, 1.0, 34.0, 0, 0, Some(under_square([60, 80, 160, 255], 64)));
    let lab = linear_to_oklab(fg.map(srgb_to_linear));
    let hue_of = |c: [f32; 3]| linear_to_oklab(c.map(srgb_to_linear))[1].atan2(linear_to_oklab(c.map(srgb_to_linear))[2]);
    let chroma_of = |c: [f32; 3]| {
        let l = linear_to_oklab(c.map(srgb_to_linear));
        l[1].hypot(l[2])
    };
    let mut first_hue = None;
    for i in 0..80 {
        stroke.add(&[[100.0 + i as f32, 100.0, 0.6, 0.0, 0.0, 1.0, 0.0]]);
        stroke.told(&[[0.24, 0.31, 0.63, 0.6]]);
    }
    stroke.finish();
    let mut worst_hue = 0.0_f32;
    let mut most_chroma = 0.0_f32;
    let mut paints = 0;
    for dab in &stroke.out {
        if dab.flags & OWN_COLOUR == 0 {
            continue;
        }
        paints += 1;
        let hue = hue_of(dab.colour);
        let first = *first_hue.get_or_insert(hue);
        let apart = (hue - first).abs();
        let apart = apart.min((apart - std::f32::consts::PI).abs());
        worst_hue = worst_hue.max(apart);
        most_chroma = most_chroma.max(chroma_of(dab.colour));
    }
    eprintln!("dabs {paints}: worst hue walk {worst_hue:.4} rad, most chroma {most_chroma:.4} (fg {})", chroma_of(fg));
    assert!(paints > 40, "the stroke laid its dabs");
    assert!(worst_hue < 0.2, "the hue walked {worst_hue:.4} rad round the wheel");
    // its chroma never passes the more saturated of the two colours it mixed, by a fifth at most
    let canvas = [0.24_f32, 0.31, 0.63];
    assert!(most_chroma <= chroma_of(fg).max(chroma_of(canvas)) * 1.25 + 0.01, "the chroma ran away to {most_chroma}");
}
