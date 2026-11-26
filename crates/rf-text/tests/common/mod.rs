#![allow(dead_code)]
use rf_text::*;

pub fn font_bytes(name: &str) -> Vec<u8> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts").join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("reading {}: {e}", p.display()))
}

pub fn regular() -> Font {
    Font::from_bytes(font_bytes("NotoSans-Regular.ttf")).unwrap()
}
pub fn bold() -> Font {
    Font::from_bytes(font_bytes("NotoSans-Bold.ttf")).unwrap()
}
pub fn mono() -> Font {
    Font::from_bytes(font_bytes("NotoSansMono-Regular.ttf")).unwrap()
}

/// Records outline commands and counts contours.
#[derive(Default)]
pub struct Recorder {
    pub ops: Vec<char>,
    pub contours: usize,
    pub open: bool,
    pub min: (f32, f32),
    pub max: (f32, f32),
}

impl Recorder {
    fn pt(&mut self, x: f32, y: f32) {
        if self.ops.len() == 1 {
            self.min = (x, y);
            self.max = (x, y);
        }
        self.min = (self.min.0.min(x), self.min.1.min(y));
        self.max = (self.max.0.max(x), self.max.1.max(y));
    }
}

impl OutlineSink for Recorder {
    fn move_to(&mut self, x: f32, y: f32) {
        assert!(!self.open, "move_to inside an open contour");
        self.open = true;
        self.contours += 1;
        self.ops.push('M');
        self.pt(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        assert!(self.open);
        self.ops.push('L');
        self.pt(x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        assert!(self.open);
        self.ops.push('Q');
        self.pt(cx, cy);
        self.pt(x, y);
    }
    fn cubic_to(&mut self, _: f32, _: f32, _: f32, _: f32, x: f32, y: f32) {
        assert!(self.open);
        self.ops.push('C');
        self.pt(x, y);
    }
    fn close(&mut self) {
        assert!(self.open);
        self.open = false;
        self.ops.push('Z');
    }
}

pub struct Null;
impl OutlineSink for Null {
    fn move_to(&mut self, _: f32, _: f32) {}
    fn line_to(&mut self, _: f32, _: f32) {}
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
    fn cubic_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
    fn close(&mut self) {}
}
