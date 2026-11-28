//! Screenshots and golden files.
//!
//! A golden is a stored result that a test compares with: a text (a tree
//! dump), a pixel hash, or a PNG compared with a tolerance. On a mismatch
//! the actual output (and for PNGs a diff image) goes to the out
//! directory. With the environment variable `RF_BLESS` set, the new output
//! is stored as the golden instead.

use crate::app::TestApp;
use crate::driver::Driver;
use crate::locator::Locator;
use renderfi::{Rect, Surface};
use std::path::{Path, PathBuf};

/// The environment variable that stores new goldens instead of comparing.
pub const BLESS: &str = "RF_BLESS";

/// How different two images may be and still match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tolerance {
    /// Largest difference of one color channel (0..255) that still counts as the same pixel.
    pub channel: u8,
    /// How many pixels may differ by more than `channel`.
    pub pixels: usize,
}

impl Tolerance {
    /// Every pixel the same.
    pub const EXACT: Tolerance = Tolerance { channel: 0, pixels: 0 };

    pub const fn new(channel: u8, pixels: usize) -> Tolerance {
        Tolerance { channel, pixels }
    }
}

/// A directory of golden files and the directory for actual output.
#[derive(Clone, Debug)]
pub struct Golden {
    dir: PathBuf,
    out: PathBuf,
}

impl Golden {
    pub fn new(dir: impl Into<PathBuf>, out: impl Into<PathBuf>) -> Golden {
        Golden { dir: dir.into(), out: out.into() }
    }

    /// True when `RF_BLESS` is set: goldens are written, not compared.
    pub fn blessing() -> bool {
        std::env::var_os(BLESS).is_some()
    }

    /// Start comparing the outputs of the golden `name`: add them with
    /// [`Check::text`], [`Check::hash`] and [`Check::image`], then call
    /// [`Check::finish`].
    pub fn check(&self, name: &str) -> Check<'_> {
        Check { golden: self, name: name.into(), problems: Vec::new() }
    }

    fn path(&self, name: &str, ext: &str) -> PathBuf {
        self.dir.join(format!("{name}.{ext}"))
    }

    fn write_out(&self, file: &str, write: impl FnOnce(&Path) -> std::io::Result<()>) {
        std::fs::create_dir_all(&self.out).unwrap_or_else(|e| panic!("{}: {e}", self.out.display()));
        let p = self.out.join(file);
        write(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    }
}

/// The outputs of one golden, compared one by one; [`Check::finish`] fails
/// with every difference at once.
#[must_use = "call finish() to fail on differences"]
pub struct Check<'a> {
    golden: &'a Golden,
    name: String,
    problems: Vec<String>,
}

impl Check<'_> {
    /// Compare `actual` with `<name>.<ext>`. On a difference the actual
    /// text goes to the out directory.
    pub fn text(mut self, ext: &str, actual: &str) -> Self {
        let path = self.golden.path(&self.name, ext);
        if Golden::blessing() {
            write(&path, actual.as_bytes());
            return self;
        }
        let want = std::fs::read_to_string(&path).unwrap_or_default();
        if want != actual {
            self.golden.write_out(&format!("{}.{ext}", self.name), |p| std::fs::write(p, actual));
            let line = actual.lines().zip(want.lines()).position(|(a, b)| a != b).unwrap_or(actual.lines().count().min(want.lines().count()));
            self.problems.push(format!("{ext}: differs from line {}: {:?}", line + 1, actual.lines().nth(line).unwrap_or("(end)")));
        }
        self
    }

    /// Compare the pixel hash of `surface` with `<name>.hash` (exact, cheap,
    /// and the same on every machine with the CPU renderer). On a
    /// difference the picture goes to the out directory as `<name>.png`.
    pub fn hash(mut self, surface: &Surface) -> Self {
        let path = self.golden.path(&self.name, "hash");
        let actual = format!("{:016x}\n", surface.hash());
        if Golden::blessing() {
            write(&path, actual.as_bytes());
            return self;
        }
        if std::fs::read_to_string(&path).unwrap_or_default() != actual {
            self.golden.write_out(&format!("{}.png", self.name), |p| surface.save(p));
            self.problems.push(format!("hash: the pixels changed (new hash {})", actual.trim()));
        }
        self
    }

    /// Compare `surface` with `<name>.png` within `tolerance`. On a
    /// difference the picture goes to the out directory as `<name>.png`,
    /// with `<name>.diff.png` showing the differing pixels in red.
    pub fn image(mut self, surface: &Surface, tolerance: Tolerance) -> Self {
        let path = self.golden.path(&self.name, "png");
        if Golden::blessing() {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            surface.save(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            return self;
        }
        let problem = match std::fs::read(&path) {
            Err(e) => Some(format!("png: cannot read {}: {e}", path.display())),
            Ok(bytes) => match renderfi::rf_image::decode(&bytes) {
                Err(e) => Some(format!("png: cannot decode {}: {e}", path.display())),
                Ok(want) => compare(surface, &want, tolerance).map(|(diff, problem)| {
                    if let Some(diff) = diff {
                        self.golden.write_out(&format!("{}.diff.png", self.name), |p| diff.save(p));
                    }
                    problem
                }),
            },
        };
        if let Some(p) = problem {
            self.golden.write_out(&format!("{}.png", self.name), |p| surface.save(p));
            self.problems.push(p);
        }
        self
    }

    /// Fail if anything differed.
    #[track_caller]
    pub fn finish(self) {
        if !self.problems.is_empty() {
            panic!(
                "golden {}: {}.\nThe actual output is in {}. If the change is intended, run with {BLESS}=1.",
                self.name,
                self.problems.join("; "),
                self.golden.out.display()
            );
        }
    }
}

fn write(path: &Path, bytes: &[u8]) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(path, bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

/// Compare pixels (straight alpha). `None` if they match; else a diff
/// image (when the sizes agree) and the problem.
fn compare(actual: &Surface, want: &renderfi::rf_image::ImageBuf, tol: Tolerance) -> Option<(Option<Surface>, String)> {
    let (w, h) = (actual.width(), actual.height());
    if (w, h) != (want.width(), want.height()) {
        return Some((None, format!("png: the size is {w}x{h}, the golden is {}x{}", want.width(), want.height())));
    }
    let mut diff = Surface::new(w, h);
    let (pixels, stride) = diff.pixels_mut();
    let (mut bad, mut worst) = (0usize, 0u8);
    for y in 0..h {
        for x in 0..w {
            let a = actual.pixel(x, y).to_be_bytes(); // [a, r, g, b]
            let [r, g, b, al] = want.rgba(x, y);
            let d = [al, r, g, b].iter().zip(a).map(|(&p, q)| p.abs_diff(q)).max().unwrap_or(0);
            worst = worst.max(d);
            let out = if d > tol.channel {
                bad += 1;
                0xFFFF_0000
            } else {
                // the same pixel, dimmed to gray
                let l = (a[1] as u32 * 3 + a[2] as u32 * 6 + a[3] as u32) / 40;
                0xFF00_0000 | (l << 16) | (l << 8) | l
            };
            pixels[(y * stride + x) as usize] = out;
        }
    }
    (bad > tol.pixels).then(|| (Some(diff), format!("png: {bad} pixels differ by more than {} (largest channel difference {worst}), {} allowed", tol.channel, tol.pixels)))
}

/// The pixels of `rect` (logical pixels at scale 1, rounded) of a surface.
pub fn crop(src: &Surface, rect: Rect) -> Surface {
    let x0 = (rect.x.round().max(0.0) as u32).min(src.width());
    let y0 = (rect.y.round().max(0.0) as u32).min(src.height());
    let x1 = ((rect.x + rect.width).round().max(0.0) as u32).min(src.width());
    let y1 = ((rect.y + rect.height).round().max(0.0) as u32).min(src.height());
    let (w, h) = ((x1 - x0).max(1), (y1 - y0).max(1));
    let mut out = Surface::new(w, h);
    let (from, fs) = src.pixels();
    let (to, ts) = out.pixels_mut();
    for y in 0..h.min(y1 - y0) {
        let s = ((y0 + y) * fs + x0) as usize;
        let d = (y * ts) as usize;
        let n = (x1 - x0) as usize;
        to[d..d + n].copy_from_slice(&from[s..s + n]);
    }
    out
}

impl<D: Driver> TestApp<D> {
    /// Render the whole window (CPU renderer, scale 1).
    pub fn screenshot(&mut self) -> Surface {
        let (w, h) = self.size();
        self.ui.render(w as u32, h as u32, 1.0)
    }

    /// Render the window and cut out the visible part of one element.
    #[track_caller]
    pub fn screenshot_of(&mut self, loc: &Locator) -> Surface {
        let r = self.rect(loc);
        crop(&self.screenshot(), r)
    }

    /// Write a screenshot of the window to a file, in the format of its
    /// extension (`.png`, `.jpg`, `.bmp`).
    pub fn save_screenshot(&mut self, path: &Path) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        self.screenshot().save(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    }

    /// Compare a screenshot of the window with the golden PNG `name`.
    #[track_caller]
    pub fn expect_screenshot(&mut self, golden: &Golden, name: &str, tolerance: Tolerance) {
        let s = self.screenshot();
        golden.check(name).image(&s, tolerance).finish();
    }

    /// Compare a screenshot of one element with the golden PNG `name`.
    #[track_caller]
    pub fn expect_screenshot_of(&mut self, loc: &Locator, golden: &Golden, name: &str, tolerance: Tolerance) {
        let s = self.screenshot_of(loc);
        golden.check(name).image(&s, tolerance).finish();
    }

    /// Compare the tree dump (`<name>.txt`) and the pixel hash
    /// (`<name>.hash`) of the window with the goldens `name`.
    #[track_caller]
    pub fn expect_golden(&mut self, golden: &Golden, name: &str) {
        let s = self.screenshot();
        golden.check(name).text("txt", &self.ui.dump_tree()).hash(&s).finish();
    }
}
