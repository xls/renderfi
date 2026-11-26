//! A sixel decoder (DEC VT340 graphics, `DCS P1;P2;P3 q data ST`).
//!
//! Data bytes come in pieces with [`Sixel::put`]; [`Sixel::finish`] gives
//! the pixels. Supported: colour registers (`#Pc`, defined in RGB or HLS),
//! raster attributes (`"Pan;Pad;Ph;Pv`, the size; the pixel aspect ratio
//! is ignored: pixels are square), repeat (`!Pn`), carriage return (`$`)
//! and new line (`-`). P2 = 1 keeps unset pixels transparent; else they
//! get colour register 0.
//!
//! Each side is limited to [`MAX_SIDE`] pixels; drawing past it is dropped.

use rf_image::ImageBuf;

/// The largest width or height of a sixel image.
pub const MAX_SIDE: usize = 10_000;
/// The most pixels of a sixel image (160 MB of pixels).
pub const MAX_PIXELS: usize = 40_000_000;
/// Colour registers (xterm has up to 1024).
const REGISTERS: usize = 1024;

/// The VT340 default palette, percent RGB.
const VT340: [(u32, u32, u32); 16] = [
    (0, 0, 0),
    (20, 20, 80),
    (80, 13, 13),
    (20, 80, 20),
    (80, 20, 80),
    (20, 80, 80),
    (80, 80, 20),
    (53, 53, 53),
    (26, 26, 26),
    (33, 33, 60),
    (60, 26, 26),
    (33, 60, 33),
    (60, 33, 60),
    (33, 60, 60),
    (60, 60, 33),
    (80, 80, 80),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cmd {
    /// Sixel data bytes.
    Data,
    /// `!` count, then one sixel byte.
    Repeat,
    /// `#` register [; space; a; b; c].
    Color,
    /// `"` Pan; Pad; Ph; Pv.
    Raster,
}

/// One sixel image being decoded.
pub struct Sixel {
    /// Pixels (0: not set), `stride` wide, `cap_h` high.
    pixels: Vec<u32>,
    stride: usize,
    cap_h: usize,
    /// The drawn size so far.
    width: usize,
    height: usize,
    /// Size from the raster attributes.
    raster: (usize, usize),
    x: usize,
    /// Top row of the current band of 6 rows.
    y: usize,
    color: u32,
    palette: Vec<u32>,
    transparent: bool,
    cmd: Cmd,
    params: [u32; 5],
    n_params: usize,
    /// A digit was read for the current parameter.
    digits: bool,
}

fn pct(v: u32) -> u32 {
    (v.min(100) * 255 + 50) / 100
}

fn rgb(r: u32, g: u32, b: u32) -> u32 {
    0xFF00_0000 | r << 16 | g << 8 | b
}

/// DEC HLS (hue 0 is blue, 120 red, 240 green; lightness and saturation 0..100) to RGB.
fn hls(h: u32, l: u32, s: u32) -> u32 {
    let h = ((h % 360) + 240) % 360;
    let (l, s) = (l.min(100) as f32 / 100.0, s.min(100) as f32 / 100.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h as f32 / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let ch = |v: f32| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u32;
    rgb(ch(r), ch(g), ch(b))
}

impl Sixel {
    /// A new image. `p2` is the second DCS parameter (background mode).
    pub fn new(p2: u16) -> Sixel {
        let mut palette = vec![0xFF00_0000; REGISTERS];
        for (i, &(r, g, b)) in VT340.iter().enumerate() {
            palette[i] = rgb(pct(r), pct(g), pct(b));
        }
        Sixel {
            pixels: Vec::new(),
            stride: 0,
            cap_h: 0,
            width: 0,
            height: 0,
            raster: (0, 0),
            x: 0,
            y: 0,
            color: palette[0],
            palette,
            transparent: p2 == 1,
            cmd: Cmd::Data,
            params: [0; 5],
            n_params: 0,
            digits: false,
        }
    }

    /// Make room for pixels up to `w x h`. False when that is past the limit.
    fn reserve(&mut self, w: usize, h: usize) -> bool {
        if w > MAX_SIDE || h > MAX_SIDE {
            return false;
        }
        if w <= self.stride && h <= self.cap_h {
            return true;
        }
        let mut nw = if w > self.stride { w.max(self.stride * 2).clamp(64, MAX_SIDE) } else { self.stride };
        let mut nh = if h > self.cap_h { h.max(self.cap_h * 2).clamp(60, MAX_SIDE) } else { self.cap_h };
        if nw * nh > MAX_PIXELS {
            // no room to grow ahead: exactly what is needed, if that fits
            (nw, nh) = (w.max(self.stride), h.max(self.cap_h));
            if nw * nh > MAX_PIXELS {
                return false;
            }
        }
        let mut px = vec![0u32; nw * nh];
        for row in 0..self.cap_h.min(nh) {
            px[row * nw..row * nw + self.stride].copy_from_slice(&self.pixels[row * self.stride..(row + 1) * self.stride]);
        }
        self.pixels = px;
        self.stride = nw;
        self.cap_h = nh;
        true
    }

    /// Draw sixel `bits` `count` times at the cursor.
    fn sixel(&mut self, bits: u32, count: usize) {
        let count = count.min(MAX_SIDE.saturating_sub(self.x));
        if count == 0 {
            return;
        }
        let x_end = self.x + count;
        let rows = if bits == 0 { 0 } else { 32 - bits.leading_zeros() as usize };
        if !self.reserve(x_end, self.y + rows.max(1)) {
            // past the bottom limit: nothing more can be drawn
            self.x = x_end;
            return;
        }
        for bit in 0..rows {
            if bits >> bit & 1 != 0 {
                let row = (self.y + bit) * self.stride;
                self.pixels[row + self.x..row + x_end].fill(self.color);
            }
        }
        if rows > 0 {
            self.height = self.height.max(self.y + rows);
        }
        self.width = self.width.max(x_end);
        self.x = x_end;
    }

    /// The current command ends: apply it.
    fn end_cmd(&mut self) {
        let p = &self.params;
        let n = self.n_params + self.digits as usize;
        match self.cmd {
            Cmd::Color => {
                let reg = p[0] as usize % REGISTERS;
                if n >= 5 {
                    self.palette[reg] = match p[1] {
                        1 => hls(p[2], p[3], p[4]),
                        _ => rgb(pct(p[2]), pct(p[3]), pct(p[4])),
                    };
                }
                self.color = self.palette[reg];
            }
            Cmd::Raster => {
                if n >= 4 {
                    let (w, h) = ((p[2] as usize).min(MAX_SIDE), (p[3] as usize).min(MAX_SIDE));
                    self.raster = (w, h);
                    self.reserve(w, h);
                }
            }
            Cmd::Repeat | Cmd::Data => {}
        }
        self.cmd = Cmd::Data;
        self.params = [0; 5];
        self.n_params = 0;
        self.digits = false;
    }

    /// More data bytes.
    pub fn put(&mut self, bytes: &[u8]) {
        for &b in bytes {
            match b {
                b'0'..=b'9' if self.cmd != Cmd::Data => {
                    if self.n_params < 5 {
                        let v = &mut self.params[self.n_params];
                        *v = v.saturating_mul(10).saturating_add((b - b'0') as u32).min(1 << 20);
                    }
                    self.digits = true;
                }
                b';' if self.cmd != Cmd::Data => {
                    self.n_params = (self.n_params + 1).min(5);
                    self.digits = false;
                }
                b'?'..=b'~' => {
                    let count = if self.cmd == Cmd::Repeat { (self.params[0] as usize).max(1) } else { 1 };
                    if self.cmd != Cmd::Data && self.cmd != Cmd::Repeat {
                        self.end_cmd();
                    }
                    self.cmd = Cmd::Data;
                    self.params = [0; 5];
                    self.n_params = 0;
                    self.digits = false;
                    self.sixel((b - b'?') as u32, count);
                }
                b'!' | b'#' | b'"' | b'$' | b'-' => {
                    self.end_cmd();
                    match b {
                        b'!' => self.cmd = Cmd::Repeat,
                        b'#' => self.cmd = Cmd::Color,
                        b'"' => self.cmd = Cmd::Raster,
                        b'$' => self.x = 0,
                        _ => {
                            self.x = 0;
                            self.y = (self.y + 6).min(MAX_SIDE);
                        }
                    }
                }
                // other bytes (new lines, controls) are ignored
                _ => {}
            }
        }
    }

    /// The image, or None when nothing was drawn.
    pub fn finish(mut self) -> Option<ImageBuf> {
        self.end_cmd();
        let (w, h) = (self.width.max(self.raster.0), self.height.max(self.raster.1));
        if w == 0 || h == 0 || !self.reserve(w, h) {
            return None;
        }
        let bg = if self.transparent { 0 } else { self.palette[0] };
        let mut out = Vec::with_capacity(w * h);
        for row in self.pixels.chunks_exact(self.stride).take(h) {
            out.extend(row[..w].iter().map(|&p| if p == 0 { bg } else { p }));
        }
        ImageBuf::new(w as u32, h as u32, out).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(data: &[u8], p2: u16) -> ImageBuf {
        let mut s = Sixel::new(p2);
        s.put(data);
        s.finish().expect("an image")
    }

    #[test]
    fn small_image_with_colors_and_repeat() {
        // 4x7: red top 6 rows in columns 0-1, green 2-3; then a band with a blue bottom-row pixel
        let img = decode(b"\"1;1;4;7#1;2;100;0;0#2;2;0;100;0#3;2;0;0;100#1!2~#2~~-#3@", 1);
        assert_eq!((img.width(), img.height()), (4, 7));
        let red = 0xFFFF_0000;
        let green = 0xFF00_FF00;
        for y in 0..6 {
            assert_eq!(img.pixels()[y * 4], red);
            assert_eq!(img.pixels()[y * 4 + 1], red);
            assert_eq!(img.pixels()[y * 4 + 2], green);
            assert_eq!(img.pixels()[y * 4 + 3], green);
        }
        assert_eq!(img.pixels()[6 * 4], 0xFF00_00FF);
        // P2 = 1: unset pixels stay transparent
        assert_eq!(img.pixels()[6 * 4 + 1], 0);
    }

    #[test]
    fn background_and_carriage_return() {
        // P2 = 0: unset pixels get register 0 (black by default), '$' overdraws the band
        let img = decode(b"#1;2;100;100;100A$#2;2;0;0;100?B", 0);
        assert_eq!((img.width(), img.height()), (2, 2));
        assert_eq!(img.pixels(), &[0xFF00_0000, 0xFF00_00FF, 0xFFFF_FFFF, 0xFF00_00FF]);
    }

    #[test]
    fn hls_colors() {
        // DEC hue 120 is red, 240 is green, 0 is blue
        assert_eq!(hls(120, 50, 100), 0xFFFF_0000);
        assert_eq!(hls(240, 50, 100), 0xFF00_FF00);
        assert_eq!(hls(0, 50, 100), 0xFF00_00FF);
        assert_eq!(hls(0, 100, 0), 0xFFFF_FFFF);
    }

    #[test]
    fn limits_and_garbage() {
        // huge repeat counts and raster sizes are cut, never allocated past the limit
        let mut s = Sixel::new(1);
        s.put(b"\"1;1;99999999;10!99999999~");
        let img = s.finish().unwrap();
        assert_eq!((img.width() as usize, img.height() as usize), (MAX_SIDE, 10));
        // too many pixels in all: no image, and no huge allocation
        let mut s = Sixel::new(1);
        s.put(b"\"1;1;9000;9000~");
        assert!(s.finish().is_none());
        // random bytes never panic
        let mut seed = 0x1234_5678u32;
        for _ in 0..200 {
            let mut s = Sixel::new(0);
            let data: Vec<u8> = (0..300)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    b"0123456789;!#\"$-?@AB~ \n"[(seed % 23) as usize]
                })
                .collect();
            s.put(&data);
            let _ = s.finish();
        }
    }
}
