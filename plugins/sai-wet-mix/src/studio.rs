//! The SAI wet mix brush studio: a panel of the plugin's own (the app's `panel` permission) showing
//! a brush of the motor's settings as the studio page names them — how much ink a dab carries and
//! how small a light pen's dab stays, the dab's edge, how much paint the bristles pick up, how
//! watery it lays and how long it holds what it has picked up, how much the path is smoothed and
//! how the tooth bites, how much it drags the paint under it and how softly, and the paint mode.
//! The app opens it in place of its own brush studio for a brush this plugin's engine made; each
//! change is written back to the brush (the app's `brush.data` permission) and draws from the next
//! stroke on.

use crate::motor::Params;

#[cfg(target_arch = "wasm32")]
mod app {
    #[link(wasm_import_module = "procraft")]
    unsafe extern "C" {
        pub fn show_panel(at: i32, len: i32) -> i32;
        pub fn close_panel();
        pub fn brush_data_len() -> i32;
        pub fn read_brush_data(to: i32) -> i32;
        pub fn write_brush_data(from: i32, len: i32) -> i32;
    }
}

/// The brush's data, as the app keeps it for this plugin's engine; none without one to edit.
fn read_data() -> Option<Vec<u8>> {
    #[cfg(target_arch = "wasm32")]
    {
        let len = usize::try_from(unsafe { app::brush_data_len() }).ok()?;
        let mut data = vec![0_u8; len];
        if unsafe { app::read_brush_data(data.as_mut_ptr() as i32) } != 1 {
            return None;
        }
        Some(data)
    }
    #[cfg(not(target_arch = "wasm32"))]
    None
}

fn write_data(data: &[u8]) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        unsafe { app::write_brush_data(data.as_ptr() as i32, data.len() as i32) == 1 }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = data;
        false
    }
}

fn show(json: &str) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        app::show_panel(json.as_ptr() as i32, json.len() as i32);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = json;
}

fn close() {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        app::close_panel();
    }
}

/// What a touch on a row does.
#[derive(Clone, Debug, PartialEq)]
enum Does {
    /// The row shows and changes nothing.
    Nothing,
    /// One of the brush's settings, by its place in the studio's list.
    Set(Field),
    /// The brush as it was when the studio opened.
    Reset,
}

/// A setting of the brush, by its place in the data's order.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Field {
    MinSize,
    Density,
    MinDensity,
    Hardness,
    Blending,
    Dilution,
    Persistence,
    Stabilizer,
    Grain,
    Drag,
    Blur,
    PaintMode,
    Eraser,
    KeepWet,
    Taps,
    Capped,
}

/// The studio, while it is open.
#[derive(Default)]
pub struct Studio {
    brush: Option<Params>,
    original: Option<Vec<u8>>,
    rows: Vec<Does>,
}

fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn number(v: f32) -> String {
    if v.fract() == 0.0 && v.abs() < 1_000_000.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// The value a 0..1 setting shows at: as a percentage.
fn per(v: f32) -> f32 {
    v * 100.0
}

impl Studio {
    /// The studio opens, on the brush the app hands over.
    pub fn open(&mut self) {
        let Some(data) = read_data() else {
            self.brush = None;
            self.show_text("Pick a brush that the SAI wet mix engine draws, then open its studio.");
            return;
        };
        if self.original.as_ref().is_none_or(|kept| kept != &data) {
            self.original = Some(data.clone());
        }
        self.brush = Params::read(&data);
        self.show();
    }

    /// The studio's panel, as the brush now is.
    fn show(&mut self) {
        let Some(p) = self.brush.clone() else { return };
        let mut rows = Vec::new();
        self.rows.clear();

        let text = |rows: &mut Vec<String>, self_rows: &mut Vec<Does>, text: &str| {
            self_rows.push(Does::Nothing);
            rows.push(format!(r#"{{ "type": "text", "text": {} }}"#, quoted(text)));
        };
        let push = |rows: &mut Vec<String>, self_rows: &mut Vec<Does>, row: String, does: Does| {
            self_rows.push(does);
            rows.push(row);
        };

        text(&mut rows, &mut self.rows, "A wet mixer, as the studio page draws one. The size and opacity sliders stay the app's own.");
        push(
            &mut rows,
            &mut self.rows,
            format!(
                r#"{{ "type": "choice", "label": "Paint mode", "options": ["Normal", "Vivid", "Multiply"], "chosen": {} }}"#,
                p.paint_mode.min(2)
            ),
            Does::Set(Field::PaintMode),
        );
        push(
            &mut rows,
            &mut self.rows,
            format!(r#"{{ "type": "switch", "label": "Eraser", "on": {} }}"#, p.eraser),
            Does::Set(Field::Eraser),
        );
        push(
            &mut rows,
            &mut self.rows,
            format!(r#"{{ "type": "switch", "label": "Keep the paint wet between strokes", "on": {} }}"#, p.keep_wet),
            Does::Set(Field::KeepWet),
        );

        let percent = |rows: &mut Vec<String>, self_rows: &mut Vec<Does>, field: Field, label: &str, value: f32| {
            push(
                rows,
                self_rows,
                format!(
                    r#"{{ "type": "slider", "label": {}, "least": 0, "most": 100, "step": 1, "value": {}, "unit": " %" }}"#,
                    quoted(label),
                    number(per(value))
                ),
                Does::Set(field),
            );
        };
        percent(&mut rows, &mut self.rows, Field::MinSize, "Min size", p.min_size);
        percent(&mut rows, &mut self.rows, Field::Density, "Density", p.density);
        percent(&mut rows, &mut self.rows, Field::MinDensity, "Min density", p.min_density);
        percent(&mut rows, &mut self.rows, Field::Hardness, "Hardness", p.hardness);
        percent(&mut rows, &mut self.rows, Field::Blending, "Blending", p.blending);
        percent(&mut rows, &mut self.rows, Field::Dilution, "Dilution", p.dilution);
        percent(&mut rows, &mut self.rows, Field::Persistence, "Persistence", p.persistence);
        percent(&mut rows, &mut self.rows, Field::Grain, "Grain", p.grain);
        percent(&mut rows, &mut self.rows, Field::Drag, "Drag", p.drag);
        percent(&mut rows, &mut self.rows, Field::Blur, "Blur", p.blur);
        push(
            &mut rows,
            &mut self.rows,
            format!(
                r#"{{ "type": "slider", "label": "Stabiliser", "least": 0, "most": 10, "step": 1, "value": {}, "unit": "" }}"#,
                number(p.stabilizer)
            ),
            Does::Set(Field::Stabilizer),
        );
        push(
            &mut rows,
            &mut self.rows,
            format!(
                r#"{{ "type": "choice", "label": "What a dab asks under it", "options": ["Its middle", "Its middle and its two sides"], "chosen": {} }}"#,
                usize::from(p.taps >= 3)
            ),
            Does::Set(Field::Taps),
        );
        push(
            &mut rows,
            &mut self.rows,
            format!(
                r#"{{ "type": "choice", "label": "How the stroke builds", "options": ["Each dab over the last", "Capped at the dab's ink (SAI)"], "chosen": {} }}"#,
                usize::from(p.capped)
            ),
            Does::Set(Field::Capped),
        );
        push(
            &mut rows,
            &mut self.rows,
            r#"{{ "type": "button", "label": "Back to the brush as it was" }}"#.to_owned(),
            Does::Reset,
        );
        text(
            &mut rows,
            &mut self.rows,
            "Blending picks the canvas up into the brush, persistence holds it there, dilution waters what it lays, and drag smears the paint under the stroke, as real paint does.",
        );

        self.show_rows(&rows);
    }

    fn show_text(&mut self, text: &str) {
        self.rows.clear();
        self.rows.push(Does::Nothing);
        let row = format!(r#"{{ "type": "text", "text": {} }}"#, quoted(text));
        self.show_rows(&[row]);
    }

    fn show_rows(&self, rows: &[String]) {
        let json = format!(r#"{{ "title": "SAI wet mix brush studio", "rows": [{}] }}"#, rows.join(", "));
        show(&json);
    }

    /// A touch on a row of the panel.
    pub fn touched(&mut self, row: usize, value: f32) {
        let Some(does) = self.rows.get(row).cloned() else { return };
        match does {
            Does::Nothing => {}
            Does::Reset => {
                if let Some(original) = self.original.clone() {
                    self.brush = Params::read(&original);
                    write_data(&original);
                }
            }
            Does::Set(field) => {
                let Some(p) = self.brush.as_mut() else { close(); return };
                match field {
                    Field::PaintMode => p.paint_mode = (value.max(0.0) as u8).min(2),
                    Field::Eraser => p.eraser = value >= 0.5,
                    Field::KeepWet => p.keep_wet = value >= 0.5,
                    Field::Taps => p.taps = if value >= 0.5 { 3 } else { 1 },
                    Field::Capped => p.capped = value >= 0.5,
                    Field::Stabilizer => p.stabilizer = value.clamp(0.0, 10.0),
                    Field::MinSize => p.min_size = (value / 100.0).clamp(0.0, 1.0),
                    Field::Density => p.density = (value / 100.0).clamp(0.0, 1.0),
                    Field::MinDensity => p.min_density = (value / 100.0).clamp(0.0, 1.0),
                    Field::Hardness => p.hardness = (value / 100.0).clamp(0.0, 1.0),
                    Field::Blending => p.blending = (value / 100.0).clamp(0.0, 1.0),
                    Field::Dilution => p.dilution = (value / 100.0).clamp(0.0, 1.0),
                    Field::Persistence => p.persistence = (value / 100.0).clamp(0.0, 1.0),
                    Field::Grain => p.grain = (value / 100.0).clamp(0.0, 1.0),
                    Field::Drag => p.drag = (value / 100.0).clamp(0.0, 1.0),
                    Field::Blur => p.blur = (value / 100.0).clamp(0.0, 1.0),
                }
                write_data(&p.write());
            }
        }
        self.show();
    }
}
