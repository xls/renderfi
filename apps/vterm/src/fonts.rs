//! The terminal's font: which files a family name means, and the cell
//! size, computed the way ghostty does.
//!
//! Finding files ([`find_family`]) is the one place that knows about the
//! system's fonts. It asks `fc-match` when it is there, else it looks for
//! file names in the usual font folders. When rf-text gets its own system
//! font index, that function is all that changes.
//!
//! The family comes from `RF_TERM_FONT`, else the CSS variable
//! `--term-font-family` (default `monospace`); the size in points from
//! `RF_TERM_FONT_SIZE`, else `--term-font-size` (default 9). Points become
//! pixels as in ghostty: px = pt * 96 / 72, times the screen scale. The
//! bundled Noto Sans Mono is used when no file is found.

use renderfi::{FontId, Ui};
use std::path::{Path, PathBuf};

/// Font files of one family. Missing faces are drawn with the regular one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Faces {
    pub regular: PathBuf,
    pub bold: Option<PathBuf>,
    pub italic: Option<PathBuf>,
    pub bold_italic: Option<PathBuf>,
}

/// The files of `family` (a name like "JetBrainsMono Nerd Font", or
/// `monospace`). None when nothing is found.
pub fn find_family(family: &str) -> Option<Faces> {
    fc_match_family(family).or_else(|| scan_family(family))
}

fn fc_match(pattern: &str) -> Option<PathBuf> {
    let out = std::process::Command::new("fc-match").args(["-f", "%{file}", pattern]).output().ok()?;
    let path = PathBuf::from(String::from_utf8(out.stdout).ok()?.trim());
    (out.status.success() && path.is_file()).then_some(path)
}

fn fc_match_family(family: &str) -> Option<Faces> {
    let regular = fc_match(&format!("{family}:style=Regular"))?;
    // a style fontconfig does not have comes back as another face: keep only new files
    let style = |s: &str| fc_match(&format!("{family}:style={s}")).filter(|p| *p != regular);
    Some(Faces { bold: style("Bold"), italic: style("Italic"), bold_italic: style("Bold Italic"), regular })
}

/// Lowercase without spaces, '-' and '_'.
fn squash(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, ' ' | '-' | '_')).flat_map(char::to_lowercase).collect()
}

fn font_dirs() -> Vec<PathBuf> {
    // Linux folders, then the macOS ones; folders that do not exist are skipped
    let mut dirs: Vec<PathBuf> =
        vec!["/usr/share/fonts".into(), "/usr/local/share/fonts".into(), "/System/Library/Fonts".into(), "/Library/Fonts".into()];
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        dirs.push(home.join(".local/share/fonts"));
        dirs.push(home.join(".fonts"));
        dirs.push(home.join("Library/Fonts"));
    }
    dirs
}

fn scan_family(family: &str) -> Option<Faces> {
    scan_family_in(family, &font_dirs())
}

/// Find `<Family>-<Style>.ttf`-like files under `dirs` (a few levels deep).
fn scan_family_in(family: &str, dirs: &[PathBuf]) -> Option<Faces> {
    let key = squash(family);
    if key.is_empty() || key == "monospace" {
        return None;
    }
    let mut faces: [Option<PathBuf>; 4] = Default::default();
    let mut stack: Vec<(PathBuf, u32)> = dirs.iter().map(|d| (d.clone(), 0)).collect();
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                if depth < 4 {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
            if !matches!(ext.as_deref(), Some("ttf" | "otf")) {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()).map(squash) else { continue };
            let Some(style) = stem.strip_prefix(&key) else { continue };
            let slot = match style {
                "" | "regular" => 0,
                "bold" => 1,
                "italic" | "oblique" => 2,
                "bolditalic" | "boldoblique" => 3,
                _ => continue,
            };
            // the same file name in two folders: keep the first found
            faces[slot].get_or_insert(path);
        }
    }
    let [regular, bold, italic, bold_italic] = faces;
    Some(Faces { regular: regular?, bold, italic, bold_italic })
}

/// The cell size, from the font's metrics like ghostty: device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    /// The font size in logical pixels.
    pub font_px: f32,
    /// Width: the advance of 'M', rounded to whole device pixels.
    pub width: u32,
    /// Height: ascent + descent + line gap, rounded.
    pub height: u32,
    /// The baseline from the top of the cell: the ascent, rounded.
    pub baseline: u32,
    /// The unrounded advance of 'M' in logical pixels.
    pub advance: f32,
}

/// Points to logical pixels (96 DPI, as ghostty and most desktops).
pub fn points_to_px(pt: f32) -> f32 {
    pt * 96.0 / 72.0
}

/// The cell of `font` at `pt` points on a screen of `scale`.
pub fn cell_metrics(ui: &Ui, font: FontId, pt: f32, scale: f32) -> Option<Cell> {
    let f = ui.fonts().get(font)?;
    let m = f.metrics();
    let upem = m.units_per_em as f32;
    let font_px = points_to_px(pt);
    let dev = font_px * scale / upem;
    let advance = f.glyph_id('M').map_or(upem * 0.6, |g| f.advance(g));
    let width = (advance * dev).round().max(1.0) as u32;
    let height = ((m.ascender - m.descender + m.line_gap) * dev).round().max(1.0) as u32;
    let baseline = (m.ascender * dev).round().max(0.0) as u32;
    Some(Cell { font_px, width, height, baseline, advance: advance * font_px / upem })
}

/// Load `faces` and make them the UI's mono fonts (the bundled fonts stay
/// in the fallback chain after them). Returns false when the regular face
/// cannot be read.
pub fn use_faces(ui: &mut Ui, faces: &Faces) -> bool {
    let load = |p: &Path| std::fs::read(p).ok().and_then(|b| renderfi::Font::from_bytes(b).ok());
    let Some(regular) = load(&faces.regular) else { return false };
    let Some(set) = ui.font_set() else { return false };
    let fonts = ui.fonts_mut();
    let mono = fonts.add(regular);
    let mut face = |p: &Option<PathBuf>| p.as_deref().and_then(load).map_or(mono, |f| fonts.add(f));
    let (mono_bold, mono_italic) = (face(&faces.bold), face(&faces.italic));
    let mono_bold_italic = match &faces.bold_italic {
        Some(_) => face(&faces.bold_italic),
        None => mono_bold,
    };
    ui.set_font_set(renderfi::FontSet { mono, mono_bold, mono_italic, mono_bold_italic, ..set });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_finds_styles_by_file_name() {
        let dir = std::env::temp_dir().join(format!("vterm-fonts-{}", std::process::id()));
        let sub = dir.join("TTF");
        std::fs::create_dir_all(&sub).unwrap();
        for name in ["Fake Mono-Regular.ttf", "FakeMono-Bold.ttf", "fake_mono-BoldItalic.otf", "FakeMonoWide-Regular.ttf", "FakeMono-Regular.txt"] {
            std::fs::write(sub.join(name), b"x").unwrap();
        }
        let f = scan_family_in("Fake Mono", std::slice::from_ref(&dir)).unwrap();
        assert_eq!(f.regular, sub.join("Fake Mono-Regular.ttf"));
        assert_eq!(f.bold, Some(sub.join("FakeMono-Bold.ttf")));
        assert_eq!(f.italic, None);
        assert_eq!(f.bold_italic, Some(sub.join("fake_mono-BoldItalic.otf")));
        assert!(scan_family_in("Other", std::slice::from_ref(&dir)).is_none());
        assert!(scan_family_in("monospace", std::slice::from_ref(&dir)).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ghostty_cell_rule() {
        // the bundled Noto Sans Mono: advance 600/1000, ascent 1069, descent -293, gap 0
        let ui = Ui::with_threads(1);
        let mono = ui.font_set().unwrap().mono;
        let c = cell_metrics(&ui, mono, 9.0, 1.0).unwrap();
        assert_eq!(c.font_px, 12.0);
        let f = ui.fonts().get(mono).unwrap();
        let m = f.metrics();
        let k = 12.0 / m.units_per_em as f32;
        assert_eq!(c.height, ((m.ascender - m.descender + m.line_gap) * k).round() as u32);
        assert_eq!(c.width, (f.advance(f.glyph_id('M').unwrap()) * k).round() as u32);
        // at scale 2 the device cell is computed at the device size, not doubled after rounding
        let c2 = cell_metrics(&ui, mono, 9.0, 2.0).unwrap();
        assert_eq!(c2.width, (f.advance(f.glyph_id('M').unwrap()) * k * 2.0).round() as u32);
    }
}
