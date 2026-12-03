//! GPOS mark positioning: mark-to-base (lookup type 4), mark-to-ligature
//! (type 5) and mark-to-mark (type 6), also through extension lookups
//! (type 9).
//!
//! A mark (an Arabic vowel sign, a Hebrew point, a combining accent) has an
//! anchor point, and so has the glyph it sits on, one per class of marks.
//! The mark is moved so that the two anchors meet.
//!
//! The lookups come from every `mark` and `mkmk` feature of the font, for
//! all scripts: a mark lookup only matches the glyphs of its own script.
//! Lookup flags and mark filtering sets are not handled.

use crate::kern::coverage;
use crate::reader::*;

const MAX_LOOKUPS: usize = 4096;

/// The mark lookups of a font: subtable offsets relative to the GPOS table.
#[derive(Debug, Default)]
pub(crate) struct Marks {
    /// Mark-to-base subtables.
    base: Vec<u32>,
    /// Mark-to-ligature subtables.
    ligature: Vec<u32>,
    /// Mark-to-mark subtables.
    mark: Vec<u32>,
}

/// What a mark is put on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum On {
    Base,
    /// Component `n` of a ligature (0 is the first character).
    Ligature(usize),
    Mark,
}

impl Marks {
    pub(crate) fn is_empty(&self) -> bool {
        self.base.is_empty() && self.ligature.is_empty() && self.mark.is_empty()
    }

    /// How far to move `mark` from the origin of `under` so that their
    /// anchors meet: (x, y) in font units, y up. `None`: the font does not
    /// place this pair.
    pub(crate) fn attach(&self, g: &[u8], under: u16, mark: u16, on: On) -> Option<(i32, i32)> {
        let subs = match on {
            On::Base => &self.base,
            On::Ligature(_) => &self.ligature,
            On::Mark => &self.mark,
        };
        subs.iter().find_map(|&st| attach(g, st as usize, under, mark, on))
    }
}

/// One subtable (format 1 of types 4, 5 and 6: they differ in the array of
/// the glyph under the mark).
fn attach(g: &[u8], st: usize, under: u16, mark: u16, on: On) -> Option<(i32, i32)> {
    let mark_index = coverage(g, st + u16_at(g, st + 2)? as usize, mark)?;
    let under_index = coverage(g, st + u16_at(g, st + 4)? as usize, under)?;
    let classes = u16_at(g, st + 6)? as usize;
    let mark_array = st + u16_at(g, st + 8)? as usize;
    let under_array = st + u16_at(g, st + 10)? as usize;

    if mark_index >= u16_at(g, mark_array)? as usize {
        return None;
    }
    let rec = mark_array + 2 + 4 * mark_index;
    let class = u16_at(g, rec)? as usize;
    if class >= classes || under_index >= u16_at(g, under_array)? as usize {
        return None;
    }
    let mark_anchor = anchor(g, mark_array, u16_at(g, rec + 2)?)?;
    let under_anchor = match on {
        On::Base | On::Mark => anchor(g, under_array, u16_at(g, under_array + 2 + 2 * (classes * under_index + class))?)?,
        On::Ligature(n) => {
            let lig = under_array + u16_at(g, under_array + 2 + 2 * under_index)? as usize;
            let comps = u16_at(g, lig)? as usize;
            // a mark after the last component sits on the last one
            let n = n.min(comps.checked_sub(1)?);
            anchor(g, lig, u16_at(g, lig + 2 + 2 * (classes * n + class))?)?
        }
    };
    Some((under_anchor.0 - mark_anchor.0, under_anchor.1 - mark_anchor.1))
}

/// The point of an anchor table at `base + off` (0: no anchor).
fn anchor(g: &[u8], base: usize, off: u16) -> Option<(i32, i32)> {
    if off == 0 {
        return None;
    }
    let a = base + off as usize;
    Some((i16_at(g, a + 2)? as i32, i16_at(g, a + 4)? as i32))
}

/// Find the mark lookups of GPOS table `g`.
pub(crate) fn resolve(g: &[u8]) -> Marks {
    resolve_opt(g).unwrap_or_default()
}

fn resolve_opt(g: &[u8]) -> Option<Marks> {
    if u16_at(g, 0)? != 1 {
        return None;
    }
    let feature_list = u16_at(g, 6)? as usize;
    let lookup_list = u16_at(g, 8)? as usize;
    let mut lookups: Vec<u16> = Vec::new();
    for fi in 0..u16_at(g, feature_list)? as usize {
        let rec = feature_list + 2 + 6 * fi;
        if !matches!(tag_at(g, rec), Some(t) if &t == b"mark" || &t == b"mkmk") {
            continue;
        }
        let Some(off) = u16_at(g, rec + 4) else { continue };
        let ft = feature_list + off as usize;
        for k in 0..u16_at(g, ft + 2).unwrap_or(0) as usize {
            let Some(li) = u16_at(g, ft + 4 + 2 * k) else { break };
            lookups.push(li);
        }
    }
    rf_util::sort::sort(&mut lookups);
    lookups.dedup();
    lookups.truncate(MAX_LOOKUPS);

    let lookup_count = u16_at(g, lookup_list)? as usize;
    let mut out = Marks::default();
    for li in lookups {
        if li as usize >= lookup_count {
            continue;
        }
        let Some(loff) = u16_at(g, lookup_list + 2 + 2 * li as usize) else { continue };
        let lk = lookup_list + loff as usize;
        let Some(ty) = u16_at(g, lk) else { continue };
        for s in 0..u16_at(g, lk + 4).unwrap_or(0) as usize {
            let Some(so) = u16_at(g, lk + 6 + 2 * s) else { break };
            let mut st = lk + so as usize;
            let mut t = ty;
            if t == 9 {
                let (Some(1), Some(et), Some(eo)) = (u16_at(g, st), u16_at(g, st + 2), u32_at(g, st + 4)) else { continue };
                t = et;
                st += eo as usize;
            }
            if u16_at(g, st) != Some(1) {
                continue;
            }
            let Ok(st) = u32::try_from(st) else { continue };
            match t {
                4 => out.base.push(st),
                5 => out.ligature.push(st),
                6 => out.mark.push(st),
                _ => {}
            }
        }
    }
    Some(out)
}
