//! Screenshots and golden files.
//!
//! A golden is a stored result that a test compares with: a text (a tree
//! dump) or a pixel hash. Goldens are never pictures: no PNG goes into the
//! repository. On a mismatch the actual output (for a hash, the picture)
//! goes to the out directory. With the environment variable `RF_BLESS`
//! set, the new output is stored as the golden instead.

#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
use crate::{app::TestApp, driver::Driver, locator::Locator};
use renderfi::{Rect, Surface};
use std::path::{Path, PathBuf};

/// The environment variable that stores new goldens instead of comparing.
pub const BLESS: &str = "RF_BLESS";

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
        rf_util::env::on(BLESS)
    }

    /// Start comparing the outputs of the golden `name`: add them with
    /// [`Check::text`] and [`Check::hash`], then call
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

// Pictures need the CPU renderer (the feature `cpu-renderer`).
#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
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

    /// Compare the pixel hash of one element with the golden `name`
    /// (`<name>.hash`).
    #[track_caller]
    pub fn expect_golden_of(&mut self, loc: &Locator, golden: &Golden, name: &str) {
        let s = self.screenshot_of(loc);
        golden.check(name).hash(&s).finish();
    }

    /// Compare the tree dump (`<name>.txt`) and the pixel hash
    /// (`<name>.hash`) of the window with the goldens `name`.
    #[track_caller]
    pub fn expect_golden(&mut self, golden: &Golden, name: &str) {
        let s = self.screenshot();
        golden.check(name).text("txt", &self.ui.dump_tree()).hash(&s).finish();
    }
}
