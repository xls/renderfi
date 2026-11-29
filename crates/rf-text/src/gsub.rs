//! GSUB glyph substitution: single (type 1, formats 1 and 2) and ligature
//! (type 4) lookups, also when wrapped in extension lookups (type 7). A
//! multiple substitution (type 2) is used where it gives one glyph.
//!
//! Lookups come from the `liga`, `clig`, `rlig` and `ccmp` features and the
//! Arabic joining forms (`isol`, `init`, `medi`, `fina`) of the default
//! language systems of the DFLT, latn, arab and hebr scripts. The ligature
//! features run in lookup-list order. A joining form is applied to one
//! glyph at a time ([`Gsub::form`]): the layout knows which form a letter
//! takes from its neighbours. The single substitutions of `tnum` and of
//! the capital forms (`smcp`, `c2sc`, `pcap`, `c2pc`, `unic`, `titl`) are
//! kept apart ([`Gsub::single`]): only characters styled with tabular
//! numbers or `font-variant-caps` use them.
//!
//! Lookup flags: IgnoreBaseGlyphs, IgnoreLigatures and IgnoreMarks use the
//! GDEF glyph classes. An ignored glyph is never substituted, and a ligature
//! never forms across an ignored glyph (it is not skipped over). Mark
//! attachment types and mark filtering sets are not handled.

use crate::kern::{class_opt, coverage};
use crate::reader::*;

pub(crate) const FEAT_LIGA: u8 = 1;
pub(crate) const FEAT_CLIG: u8 = 2;
pub(crate) const FEAT_RLIG: u8 = 4;
/// Glyph composition (`ccmp`): how emoji fonts join a sequence (a family,
/// a flag, a skin tone) into one glyph.
pub(crate) const FEAT_CCMP: u8 = 8;
/// The Arabic joining forms: alone, first, middle and last letter of a
/// joined group.
pub(crate) const FEAT_ISOL: u8 = 16;
pub(crate) const FEAT_INIT: u8 = 32;
pub(crate) const FEAT_MEDI: u8 = 64;
pub(crate) const FEAT_FINA: u8 = 128;
/// All joining forms.
pub(crate) const FEAT_FORMS: u8 = FEAT_ISOL | FEAT_INIT | FEAT_MEDI | FEAT_FINA;

/// Flag in the count of a buffer entry: the character may be skipped when a
/// ligature is matched (a variation selector, a joiner). A ligature that
/// skips it takes it in.
pub(crate) const IGNORABLE: u16 = 0x8000;

const MAX_LOOKUPS: usize = 4096;
/// Work limit when building the coverage bitset (guards against huge ranges).
const MAX_COVER_WORK: usize = 1 << 21;
/// Longest ligature (in components) we accept.
const MAX_COMPONENTS: usize = 32;

const KIND_SINGLE: u8 = 1;
/// A multiple substitution: used like a single one when it gives one glyph.
const KIND_MULTIPLE: u8 = 2;
const KIND_LIGATURE: u8 = 4;

#[derive(Debug)]
struct Lookup {
    /// Which features (FEAT_*) use this lookup.
    mask: u8,
    flag: u16,
    /// (kind, subtable offset relative to GSUB).
    subs: Vec<(u8, u32)>,
}

#[derive(Debug, Default)]
pub(crate) struct Gsub {
    lookups: Vec<Lookup>,
    /// Union of all features' lookups.
    all_mask: u8,
    /// Bit per glyph: set when the glyph is in the coverage of some lookup
    /// of the ligature features (everything but `ccmp`).
    cover: Vec<u64>,
    /// The same for all lookups, `ccmp` included.
    cover_all: Vec<u64>,
    /// GDEF GlyphClassDef offset relative to the GDEF table data passed in.
    gdef_classes: Option<usize>,
    /// The single substitutions of the features of [`SINGLE_FEATURES`]
    /// (tabular digits, capital forms), one list per feature, in order:
    /// (kind, subtable offset relative to GSUB).
    singles: [Vec<(u8, u32)>; SINGLE_FEATURES.len()],
}

/// The features whose single substitutions are applied one glyph at a
/// time, when the style asks for them ([`Gsub::single`]).
pub(crate) const SINGLE_FEATURES: [[u8; 4]; 7] = [*b"tnum", *b"smcp", *b"c2sc", *b"pcap", *b"c2pc", *b"unic", *b"titl"];
/// Indexes into [`SINGLE_FEATURES`].
pub(crate) const TNUM: usize = 0;
pub(crate) const SMCP: usize = 1;
pub(crate) const C2SC: usize = 2;
pub(crate) const PCAP: usize = 3;
pub(crate) const C2PC: usize = 4;
pub(crate) const UNIC: usize = 5;
pub(crate) const TITL: usize = 6;

/// Parse GSUB `g` (and GDEF `gdef`, may be empty). `None` when there is nothing to apply.
pub(crate) fn parse(g: &[u8], gdef: &[u8], num_glyphs: u16) -> Option<Gsub> {
    let (major, _) = (u16_at(g, 0)?, u16_at(g, 2)?);
    if major != 1 {
        return None;
    }
    let script_list = u16_at(g, 4)? as usize;
    let feature_list = u16_at(g, 6)? as usize;
    let lookup_list = u16_at(g, 8)? as usize;

    let feature_count = u16_at(g, feature_list)? as usize;
    let feat_mask = |fi: usize| -> u8 {
        if fi >= feature_count {
            return 0;
        }
        match tag_at(g, feature_list + 2 + 6 * fi) {
            Some(t) if &t == b"liga" => FEAT_LIGA,
            Some(t) if &t == b"clig" => FEAT_CLIG,
            Some(t) if &t == b"rlig" => FEAT_RLIG,
            Some(t) if &t == b"ccmp" => FEAT_CCMP,
            Some(t) if &t == b"isol" => FEAT_ISOL,
            Some(t) if &t == b"init" => FEAT_INIT,
            Some(t) if &t == b"medi" => FEAT_MEDI,
            Some(t) if &t == b"fina" => FEAT_FINA,
            _ => 0,
        }
    };
    // the place in SINGLE_FEATURES of a feature kept apart
    let single_of = |fi: usize| if fi < feature_count { tag_at(g, feature_list + 2 + 6 * fi).and_then(|t| SINGLE_FEATURES.iter().position(|s| *s == t)) } else { None };
    // The lookups of a feature.
    let feature_lookups = |fi: usize| {
        let ft = u16_at(g, feature_list + 2 + 6 * fi + 4).map(|off| feature_list + off as usize);
        let n = ft.and_then(|ft| u16_at(g, ft + 2)).unwrap_or(0) as usize;
        (0..n.min(MAX_LOOKUPS)).map_while(move |k| u16_at(g, ft? + 4 + 2 * k))
    };

    // Features of the default language systems of the scripts we shape.
    let mut features: Vec<usize> = Vec::new();
    // and the lookups of the features kept apart
    let mut singles: [Vec<u16>; SINGLE_FEATURES.len()] = Default::default();
    let mut found_script = false;
    let script_count = u16_at(g, script_list).unwrap_or(0) as usize;
    for i in 0..script_count {
        let rec = script_list + 2 + 6 * i;
        let Some(tag) = tag_at(g, rec) else { break };
        if !matches!(&tag, b"DFLT" | b"latn" | b"arab" | b"hebr") {
            continue;
        }
        found_script = true;
        let Some(soff) = u16_at(g, rec + 4) else { break };
        let script = script_list + soff as usize;
        let Some(dl) = u16_at(g, script) else { continue };
        if dl == 0 {
            continue;
        }
        let ls = script + dl as usize;
        if let Some(req) = u16_at(g, ls + 2)
            && req != 0xFFFF
            && feat_mask(req as usize) != 0
        {
            features.push(req as usize);
        }
        let n = u16_at(g, ls + 4).unwrap_or(0) as usize;
        for k in 0..n {
            let Some(fi) = u16_at(g, ls + 6 + 2 * k) else { break };
            if feat_mask(fi as usize) != 0 {
                features.push(fi as usize);
            } else if let Some(k) = single_of(fi as usize) {
                singles[k].extend(feature_lookups(fi as usize));
            }
        }
    }
    if !found_script {
        features.extend((0..feature_count).filter(|&fi| feat_mask(fi) != 0));
        for fi in 0..feature_count {
            if let Some(k) = single_of(fi) {
                singles[k].extend(feature_lookups(fi));
            }
        }
    }

    // Lookup index -> feature mask.
    let mut picked: Vec<(u16, u8)> = Vec::new();
    for fi in features {
        let mask = feat_mask(fi);
        picked.extend(feature_lookups(fi).map(|li| (li, mask)));
    }
    picked.sort_unstable();
    // Merge duplicates, OR-ing their masks.
    let mut merged: Vec<(u16, u8)> = Vec::new();
    for (li, m) in picked {
        match merged.last_mut() {
            Some(last) if last.0 == li => last.1 |= m,
            _ => merged.push((li, m)),
        }
    }
    merged.truncate(MAX_LOOKUPS);

    let lookup_count = u16_at(g, lookup_list)? as usize;
    let mut out = Gsub::default();
    for (li, mask) in merged {
        if let Some((flag, subs)) = subtables(g, lookup_list, lookup_count, li as usize) {
            out.all_mask |= mask;
            out.lookups.push(Lookup { mask, flag, subs });
        }
    }
    // The lookups of the features kept apart, in lookup-list order: single
    // substitutions only.
    for (list, out) in singles.iter_mut().zip(out.singles.iter_mut()) {
        list.sort_unstable();
        list.dedup();
        for &li in list.iter() {
            if let Some((_, subs)) = subtables(g, lookup_list, lookup_count, li as usize) {
                out.extend(subs.into_iter().filter(|&(kind, _)| kind != KIND_LIGATURE));
            }
        }
    }
    if out.lookups.is_empty() && out.singles.iter().all(Vec::is_empty) {
        return None;
    }
    out.cover = cover_bits(g, &out.lookups, num_glyphs, !FEAT_CCMP);
    out.cover_all = cover_bits(g, &out.lookups, num_glyphs, !0);
    out.gdef_classes = u16_at(gdef, 4).filter(|&o| o != 0 && u16_at(gdef, 0) == Some(1)).map(usize::from);
    Some(out)
}

/// The flag and the subtables we can apply of lookup `li`: (kind,
/// subtable offset relative to GSUB). `None` when there are none.
fn subtables(g: &[u8], lookup_list: usize, lookup_count: usize, li: usize) -> Option<(u16, Vec<(u8, u32)>)> {
    if li >= lookup_count {
        return None;
    }
    let lk = lookup_list + u16_at(g, lookup_list + 2 + 2 * li)? as usize;
    let (ty, flag) = (u16_at(g, lk)?, u16_at(g, lk + 2)?);
    let n = u16_at(g, lk + 4).unwrap_or(0) as usize;
    let mut subs = Vec::new();
    for s in 0..n {
        let Some(so) = u16_at(g, lk + 6 + 2 * s) else { break };
        let mut st = lk + so as usize;
        let mut t = ty;
        if t == 7 {
            if u16_at(g, st) != Some(1) {
                continue;
            }
            let (Some(et), Some(eo)) = (u16_at(g, st + 2), u32_at(g, st + 4)) else { continue };
            t = et;
            let Some(ns) = st.checked_add(eo as usize) else { continue };
            st = ns;
        }
        let fmt = u16_at(g, st);
        let ok = match t {
            1 => matches!(fmt, Some(1) | Some(2)),
            2 | 4 => fmt == Some(1),
            _ => false,
        };
        if ok && let Ok(v) = u32::try_from(st) {
            subs.push((t as u8, v));
        }
    }
    (!subs.is_empty()).then_some((flag, subs))
}

/// Bitset of every glyph in some subtable's coverage. When the work limit is
/// hit, all bits are set (the bitset is only a fast pre-check).
fn cover_bits(g: &[u8], lookups: &[Lookup], num_glyphs: u16, features: u8) -> Vec<u64> {
    let words = (num_glyphs as usize).div_ceil(64);
    let mut bits = vec![0u64; words];
    let mut work = 0usize;
    let set = |bits: &mut Vec<u64>, gl: u16| {
        if let Some(w) = bits.get_mut(gl as usize / 64) {
            *w |= 1 << (gl % 64);
        }
    };
    for lk in lookups.iter().filter(|lk| lk.mask & features != 0) {
        for &(_, st) in &lk.subs {
            let st = st as usize;
            let Some(co) = u16_at(g, st + 2) else { continue };
            let c = st + co as usize;
            let n = u16_at(g, c + 2).unwrap_or(0) as usize;
            match u16_at(g, c) {
                Some(1) => {
                    for i in 0..n {
                        let Some(gl) = u16_at(g, c + 4 + 2 * i) else { break };
                        set(&mut bits, gl);
                    }
                    work += n;
                }
                Some(2) => {
                    for i in 0..n {
                        let r = c + 4 + 6 * i;
                        let (Some(a), Some(b)) = (u16_at(g, r), u16_at(g, r + 2)) else { break };
                        let b = b.min(num_glyphs.saturating_sub(1));
                        if a <= b {
                            work += (b - a) as usize + 1;
                            if work > MAX_COVER_WORK {
                                break;
                            }
                            for gl in a..=b {
                                set(&mut bits, gl);
                            }
                        }
                    }
                }
                _ => {}
            }
            if work > MAX_COVER_WORK {
                bits.fill(u64::MAX);
                return bits;
            }
        }
    }
    bits
}

impl Gsub {
    /// Feature mask (FEAT_*) of lookups that exist in this font.
    #[inline]
    pub(crate) fn features(&self) -> u8 {
        self.all_mask
    }

    /// Fast pre-check: can a lookup of the ligature features start at this glyph?
    #[inline]
    pub(crate) fn may_cover(&self, glyph: u16) -> bool {
        Self::bit(&self.cover, glyph)
    }

    #[inline]
    fn bit(bits: &[u64], glyph: u16) -> bool {
        bits.get(glyph as usize / 64).is_some_and(|w| w & (1 << (glyph % 64)) != 0)
    }

    fn ignored(&self, gdef: &[u8], flag: u16, glyph: u16) -> bool {
        if flag & 0xE == 0 {
            return false;
        }
        let Some(cd) = self.gdef_classes else { return false };
        match class_opt(gdef, cd, glyph) {
            Some(1) => flag & 2 != 0,
            Some(2) => flag & 4 != 0,
            Some(3) => flag & 8 != 0,
            _ => false,
        }
    }

    /// Run the lookups enabled by `mask` over `buf`, a list of
    /// (glyph, number of source characters). A ligature replaces several
    /// entries with one entry whose count is the sum of theirs.
    pub(crate) fn apply(&self, g: &[u8], gdef: &[u8], mask: u8, buf: &mut Vec<(u16, u16)>) {
        // only clusters of several characters are shaped with `ccmp`, and
        // only they can hold entries a ligature may skip
        let skip = mask & FEAT_CCMP != 0;
        let cover = if skip { &self.cover_all } else { &self.cover };
        for lk in &self.lookups {
            if lk.mask & mask == 0 {
                continue;
            }
            let mut i = 0;
            while i < buf.len() {
                let gl = buf[i].0;
                // Cheap checks first: the coverage bitset, then (only for a
                // match) the GDEF class.
                if !Self::bit(cover, gl) {
                    i += 1;
                    continue;
                }
                for &(kind, st) in &lk.subs {
                    let st = st as usize;
                    if kind != KIND_LIGATURE {
                        if let Some(ng) = one(g, kind, st, gl) {
                            if self.ignored(gdef, lk.flag, gl) {
                                break;
                            }
                            buf[i].0 = ng;
                            break;
                        }
                    } else if let Some((lig, n)) = self.ligature(g, gdef, lk.flag, st, buf, i, skip)
                    {
                        let count = buf[i..i + n].iter().fold(0u16, |s, e| s.saturating_add(e.1 & !IGNORABLE));
                        buf[i] = (lig, count.min(IGNORABLE - 1));
                        buf.drain(i + 1..i + n);
                        break;
                    }
                }
                i += 1;
            }
        }
    }

    /// The glyph of `glyph` in a joining form (`feature`: one of
    /// `FEAT_ISOL`, `FEAT_INIT`, `FEAT_MEDI`, `FEAT_FINA`): the lookups of
    /// that feature, in order, each applied to the result of the one before.
    pub(crate) fn form(&self, g: &[u8], gdef: &[u8], feature: u8, glyph: u16) -> u16 {
        let mut glyph = glyph;
        for lk in self.lookups.iter().filter(|lk| lk.mask & feature != 0) {
            if !Self::bit(&self.cover, glyph) || self.ignored(gdef, lk.flag, glyph) {
                continue;
            }
            if let Some(ng) = lk.subs.iter().find_map(|&(kind, st)| one(g, kind, st as usize, glyph)) {
                glyph = ng;
            }
        }
        glyph
    }

    /// Whether the font has single substitutions of feature `k` (an index
    /// into [`SINGLE_FEATURES`]).
    pub(crate) fn has_single(&self, k: usize) -> bool {
        self.singles.get(k).is_some_and(|l| !l.is_empty())
    }

    /// The form of `glyph` that feature `k` (an index into
    /// [`SINGLE_FEATURES`]: tabular digits, a capital form) gives; `None`
    /// when the font has none for it.
    pub(crate) fn single(&self, g: &[u8], k: usize, glyph: u16) -> Option<u16> {
        let mut out = None;
        for &(kind, st) in self.singles.get(k).map_or(&[][..], |l| &l[..]) {
            if let Some(ng) = one(g, kind, st as usize, out.unwrap_or(glyph)) {
                out = Some(ng);
            }
        }
        out
    }

    /// Match a ligature starting at `buf[i]`: (ligature glyph, number of
    /// buffer entries it takes in). Entries marked `IGNORABLE` that are not
    /// the wanted component are skipped and taken in.
    /// `skip`: the buffer may hold such entries.
    #[allow(clippy::too_many_arguments)]
    fn ligature(&self, g: &[u8], gdef: &[u8], flag: u16, st: usize, buf: &[(u16, u16)], i: usize, skip: bool) -> Option<(u16, usize)> {
        let ci = coverage(g, st + u16_at(g, st + 2)? as usize, buf[i].0)?;
        if ci >= u16_at(g, st + 4)? as usize || self.ignored(gdef, flag, buf[i].0) {
            return None;
        }
        let set = st + u16_at(g, st + 6 + 2 * ci)? as usize;
        let n = u16_at(g, set)? as usize;
        'lig: for k in 0..n {
            let Some(lo) = u16_at(g, set + 2 + 2 * k) else { break };
            let lig = set + lo as usize;
            let Some(glyph) = u16_at(g, lig) else { continue };
            let Some(comps) = u16_at(g, lig + 2).map(usize::from) else { continue };
            if !(2..=MAX_COMPONENTS).contains(&comps) || i + comps > buf.len() {
                continue;
            }
            if !skip {
                // the usual case: the components are the next entries
                for c in 1..comps {
                    let want = u16_at(g, lig + 4 + 2 * (c - 1));
                    let have = buf[i + c].0;
                    if want != Some(have) || self.ignored(gdef, flag, have) {
                        continue 'lig;
                    }
                }
                return Some((glyph, comps));
            }
            let mut j = i + 1;
            for c in 1..comps {
                let want = u16_at(g, lig + 4 + 2 * (c - 1));
                while j < buf.len() && want != Some(buf[j].0) && buf[j].1 & IGNORABLE != 0 {
                    j += 1;
                }
                if j >= buf.len() || want != Some(buf[j].0) || self.ignored(gdef, flag, buf[j].0) {
                    continue 'lig;
                }
                j += 1;
            }
            return Some((glyph, j - i));
        }
        None
    }
}

/// The one glyph a single or multiple substitution subtable gives for
/// `glyph` (a multiple substitution that gives more or fewer: `None`).
#[inline]
fn one(g: &[u8], kind: u8, st: usize, glyph: u16) -> Option<u16> {
    match kind {
        KIND_SINGLE => single(g, st, glyph),
        KIND_MULTIPLE => multiple(g, st, glyph),
        _ => None,
    }
}

fn multiple(g: &[u8], st: usize, glyph: u16) -> Option<u16> {
    let ci = coverage(g, st + u16_at(g, st + 2)? as usize, glyph)?;
    if ci >= u16_at(g, st + 4)? as usize {
        return None;
    }
    let seq = st + u16_at(g, st + 6 + 2 * ci)? as usize;
    if u16_at(g, seq)? == 1 { u16_at(g, seq + 2) } else { None }
}

fn single(g: &[u8], st: usize, glyph: u16) -> Option<u16> {
    let ci = coverage(g, st + u16_at(g, st + 2)? as usize, glyph)?;
    match u16_at(g, st)? {
        1 => Some(glyph.wrapping_add(u16_at(g, st + 4)?)),
        2 => {
            if ci >= u16_at(g, st + 4)? as usize {
                return None;
            }
            u16_at(g, st + 6 + 2 * ci)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(out: &mut Vec<u8>, v: u16) {
        out.extend_from_slice(&v.to_be_bytes());
    }

    /// GSUB with one 'liga' feature: lookup 0 = single (format 2, 5 -> 9),
    /// lookup 1 = extension -> ligature (1 2 3 -> 20, 1 2 -> 21).
    fn build() -> Vec<u8> {
        let mut g = Vec::new();
        w(&mut g, 1);
        w(&mut g, 0);
        w(&mut g, 10); // script list
        w(&mut g, 30); // feature list
        w(&mut g, 46); // lookup list
        // 10: ScriptList: 1 record DFLT -> script at +8
        w(&mut g, 1);
        g.extend_from_slice(b"DFLT");
        w(&mut g, 8);
        // 18: Script: default langsys at +4, 0 langsys records
        w(&mut g, 4);
        w(&mut g, 0);
        // 22: LangSys: lookupOrder, reqFeature 0xFFFF, 1 feature: 0
        w(&mut g, 0);
        w(&mut g, 0xFFFF);
        w(&mut g, 1);
        w(&mut g, 0);
        assert_eq!(g.len(), 30);
        // 30: FeatureList: 1 record 'liga' -> +8
        w(&mut g, 1);
        g.extend_from_slice(b"liga");
        w(&mut g, 8);
        // 38: Feature: params 0, 2 lookups 0 1
        w(&mut g, 0);
        w(&mut g, 2);
        w(&mut g, 0);
        w(&mut g, 1);
        assert_eq!(g.len(), 46);
        // 46: LookupList: 2 lookups at +6 and +20
        w(&mut g, 2);
        w(&mut g, 6);
        w(&mut g, 20);
        // 52: Lookup 0: type 1, flag 0, 1 subtable (offset patched below)
        w(&mut g, 1);
        w(&mut g, 0);
        w(&mut g, 1);
        w(&mut g, 0);
        g.resize(66, 0);
        // 66: Lookup 1: type 7, flag 0, 1 subtable at +8
        w(&mut g, 7);
        w(&mut g, 0);
        w(&mut g, 1);
        w(&mut g, 8);
        // 74: Extension: format 1, type 4, offset 8 (-> 82)
        w(&mut g, 1);
        w(&mut g, 4);
        g.extend_from_slice(&8u32.to_be_bytes());
        // 82: LigatureSubst: format 1, coverage +8, 1 set at +14
        w(&mut g, 1);
        w(&mut g, 8);
        w(&mut g, 1);
        w(&mut g, 14);
        // 90: Coverage format 1: [1]
        w(&mut g, 1);
        w(&mut g, 1);
        w(&mut g, 1);
        // 96: LigatureSet: 2 ligatures at +6, +14
        w(&mut g, 2);
        w(&mut g, 6);
        w(&mut g, 14);
        // 102: Ligature 20 = 1 2 3
        w(&mut g, 20);
        w(&mut g, 3);
        w(&mut g, 2);
        w(&mut g, 3);
        // 110: Ligature 21 = 1 2
        w(&mut g, 21);
        w(&mut g, 2);
        w(&mut g, 2);
        // 116: SingleSubst format 2 for lookup 0: coverage +8, 1 glyph [9].
        let single_at = g.len();
        w(&mut g, 2);
        w(&mut g, 8);
        w(&mut g, 1);
        w(&mut g, 9);
        // Coverage format 2: 5..5
        w(&mut g, 2);
        w(&mut g, 1);
        w(&mut g, 5);
        w(&mut g, 5);
        w(&mut g, 0);
        let rel = (single_at - 52) as u16;
        g[58..60].copy_from_slice(&rel.to_be_bytes());
        g
    }

    #[test]
    fn single_and_ligature() {
        let g = build();
        let gs = parse(&g, &[], 100).unwrap();
        assert_eq!(gs.features(), FEAT_LIGA);
        assert!(gs.may_cover(1) && gs.may_cover(5) && !gs.may_cover(2));
        let mut buf = vec![(5, 1), (1, 1), (2, 1), (3, 1), (1, 1), (2, 1), (1, 1)];
        gs.apply(&g, &[], FEAT_LIGA, &mut buf);
        assert_eq!(buf, [(9, 1), (20, 3), (21, 2), (1, 1)]);
        // An ignorable entry between components is skipped and taken in;
        // one that is not ignorable stops the match.
        let mut buf = vec![(1, 1), (77, 1 | IGNORABLE), (2, 1), (3, 1), (1, 1), (77, 1), (2, 1)];
        // (entries are only skipped together with glyph composition)
        gs.apply(&g, &[], FEAT_LIGA | FEAT_CCMP, &mut buf);
        assert_eq!(buf, [(20, 4), (1, 1), (77, 1), (2, 1)]);
        // Disabled feature: nothing changes.
        let mut buf = vec![(5, 1), (1, 1), (2, 1)];
        gs.apply(&g, &[], FEAT_CLIG, &mut buf);
        assert_eq!(buf, [(5, 1), (1, 1), (2, 1)]);
        // Truncations and corruptions never panic.
        for n in 0..g.len() {
            if let Some(gs) = parse(&g[..n], &[], 100) {
                let mut buf = vec![(5, 1), (1, 1), (2, 1), (3, 1)];
                gs.apply(&g[..n], &[], 7, &mut buf);
            }
        }
        for i in 0..g.len() {
            for v in [0u8, 1, 2, 0x7F, 0xFF] {
                let mut d = g.clone();
                d[i] = v;
                if let Some(gs) = parse(&d, &[], 100) {
                    let mut buf = vec![(5, 1), (1, 1), (2, 1), (3, 1), (1, 1)];
                    gs.apply(&d, &[], 7, &mut buf);
                    let total: u16 = buf.iter().map(|e| e.1).sum();
                    assert_eq!(total, 5);
                }
            }
        }
    }
}
