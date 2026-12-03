//! The terminal's font: which fonts a family name means, and the cell
//! size, computed the way ghostty does.
//!
//! The faces come from renderfi's font collection ([`use_family`]): a font
//! the app added, or an installed one when system fonts are on
//! (`Ui::enable_system_fonts`; without them the bundled Noto Sans Mono
//! stays). A bold or italic face the family lacks is made from the regular
//! one. For the generic name `monospace` the family the desktop prefers is
//! asked from `fc-match` when that program is there.
//!
//! The family comes from `VTERM_FONT`, else the CSS variable
//! `--rf-term-font-family` (default `monospace`); the size in points from
//! `VTERM_FONT_SIZE`, else `--rf-term-font-size` (default 9). Points become
//! pixels as in ghostty: px = pt * 96 / 72, times the screen scale.

use renderfi::{FontId, Ui};

/// The family the desktop's font settings pick for a generic name
/// (`monospace`), when `fc-match` is installed.
fn preferred_family(generic: &str) -> Option<String> {
    let out = std::process::Command::new("fc-match").args(["-f", "%{family[0]}", generic]).output().ok()?;
    let name = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !name.is_empty()).then_some(name)
}

/// Make `family` (a name like "JetBrainsMono Nerd Font", or `monospace`)
/// the UI's mono fonts: regular, bold, italic and bold italic. Returns
/// false when the family is not found (the fonts stay as they are).
pub fn use_family(ui: &mut Ui, family: &str) -> bool {
    let Some(set) = ui.font_set() else { return false };
    let fonts = ui.fonts();
    // without system fonts only the app's own fonts can match
    let named = |name: &str| fonts.match_family(name, 400, false).map(|id| (name.to_string(), id));
    let found = if is_generic(family) && fonts.has_system_fonts() {
        preferred_family(family).and_then(|name| named(&name)).or_else(|| named(family))
    } else {
        named(family)
    };
    let Some((name, mono)) = found else { return false };
    let face = |weight: u16, italic: bool| fonts.match_family(&name, weight, italic).unwrap_or(mono);
    let (mono_bold, mono_italic, mono_bold_italic) = (face(700, false), face(400, true), face(700, true));
    ui.set_font_set(renderfi::FontSet { mono, mono_bold, mono_italic, mono_bold_italic, ..set });
    true
}

/// True for the generic names of a monospace font: `monospace`, `mono`, `ui-monospace`.
pub fn is_generic(family: &str) -> bool {
    matches!(family.to_ascii_lowercase().as_str(), "monospace" | "mono" | "ui-monospace")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_come_from_the_font_collection() {
        // the bundled mono font by its own name: no system fonts are needed
        let mut ui = Ui::with_threads(1);
        let before = ui.font_set().unwrap();
        assert!(use_family(&mut ui, "Noto Sans Mono"));
        let set = ui.font_set().unwrap();
        assert_eq!(set.mono, before.mono);
        // the faces the family lacks are made from the regular one
        assert_eq!(set.mono_bold, FontId(before.mono.0 | FontId::BOLD));
        assert_eq!(set.mono_italic, FontId(before.mono.0 | FontId::OBLIQUE));
        assert_eq!(set.mono_bold_italic, FontId(before.mono.0 | FontId::BOLD | FontId::OBLIQUE));
        // an unknown family, or a generic one without system fonts: nothing changes
        assert!(!use_family(&mut ui, "No Such Mono"));
        assert!(!use_family(&mut ui, "monospace"));
        assert_eq!(ui.font_set().unwrap().mono, before.mono);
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
