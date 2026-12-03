//! GPOS pair kerning (lookup type 2, formats 1 and 2, through extension type 9).

use crate::reader::*;

const MAX_LOOKUPS: usize = 4096;

/// Find the lookups referenced by the 'kern' feature (DFLT / latn default language
/// systems) and return, per lookup, the PairPos subtable offsets (relative to GPOS).
pub(crate) fn resolve_gpos(g: &[u8]) -> Vec<Vec<u32>> {
    resolve(g).unwrap_or_default()
}

fn resolve(g: &[u8]) -> Option<Vec<Vec<u32>>> {
    if u16_at(g, 0)? != 1 {
        return None;
    }
    let script_list = u16_at(g, 4)? as usize;
    let feature_list = u16_at(g, 6)? as usize;
    let lookup_list = u16_at(g, 8)? as usize;

    let feature_count = u16_at(g, feature_list)? as usize;
    let is_kern = |fi: usize| -> bool { fi < feature_count && tag_at(g, feature_list + 2 + 6 * fi) == Some(*b"kern") };

    let mut features: Vec<usize> = Vec::new();
    let mut found_script = false;
    let script_count = u16_at(g, script_list).unwrap_or(0) as usize;
    for i in 0..script_count {
        let rec = script_list + 2 + 6 * i;
        let Some(tag) = tag_at(g, rec) else { break };
        if &tag != b"DFLT" && &tag != b"latn" {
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
            && req != 0xFFFF && is_kern(req as usize) {
                features.push(req as usize);
            }
        let n = u16_at(g, ls + 4).unwrap_or(0) as usize;
        for k in 0..n {
            let Some(fi) = u16_at(g, ls + 6 + 2 * k) else { break };
            if is_kern(fi as usize) {
                features.push(fi as usize);
            }
        }
    }
    if !found_script {
        features.extend((0..feature_count).filter(|&fi| is_kern(fi)));
    }

    let mut lookup_indices: Vec<u16> = Vec::new();
    for fi in features {
        let Some(off) = u16_at(g, feature_list + 2 + 6 * fi + 4) else { continue };
        let ft = feature_list + off as usize;
        let n = u16_at(g, ft + 2).unwrap_or(0) as usize;
        for k in 0..n {
            let Some(li) = u16_at(g, ft + 4 + 2 * k) else { break };
            lookup_indices.push(li);
        }
    }
    rf_util::sort::sort(&mut lookup_indices);
    lookup_indices.dedup();
    lookup_indices.truncate(MAX_LOOKUPS);

    let lookup_count = u16_at(g, lookup_list)? as usize;
    let mut out = Vec::new();
    for li in lookup_indices {
        let li = li as usize;
        if li >= lookup_count {
            continue;
        }
        let Some(loff) = u16_at(g, lookup_list + 2 + 2 * li) else { continue };
        let lk = lookup_list + loff as usize;
        let Some(ty) = u16_at(g, lk) else { continue };
        let n = u16_at(g, lk + 4).unwrap_or(0) as usize;
        let mut subs = Vec::new();
        for s in 0..n {
            let Some(so) = u16_at(g, lk + 6 + 2 * s) else { break };
            let mut st = lk + so as usize;
            let mut t = ty;
            if t == 9 {
                if u16_at(g, st) != Some(1) {
                    continue;
                }
                let (Some(et), Some(eo)) = (u16_at(g, st + 2), u32_at(g, st + 4)) else { continue };
                t = et;
                let Some(ns) = st.checked_add(eo as usize) else { continue };
                st = ns;
            }
            if t != 2 {
                continue;
            }
            if matches!(u16_at(g, st), Some(1) | Some(2))
                && let Ok(v) = u32::try_from(st) {
                    subs.push(v);
                }
        }
        if !subs.is_empty() {
            out.push(subs);
        }
    }
    Some(out)
}

/// Sum of XAdvance adjustments on the first glyph over all kerning lookups.
pub(crate) fn pair_adjust(g: &[u8], lookups: &[Vec<u32>], left: u16, right: u16) -> i32 {
    let mut total = 0i32;
    for subs in lookups {
        for &st in subs {
            if let Some(v) = pair_sub(g, st as usize, left, right) {
                total += v as i32;
                break;
            }
        }
    }
    total
}

#[inline]
fn value_size(vf: u16) -> usize {
    2 * (vf & 0xFF).count_ones() as usize
}

#[inline]
fn xadvance(g: &[u8], rec: usize, vf: u16) -> Option<i16> {
    if vf & 4 == 0 {
        return Some(0);
    }
    i16_at(g, rec + 2 * (vf & 3).count_ones() as usize)
}

fn pair_sub(g: &[u8], st: usize, left: u16, right: u16) -> Option<i16> {
    let format = u16_at(g, st)?;
    let cov = st + u16_at(g, st + 2)? as usize;
    let ci = coverage(g, cov, left)?;
    let vf1 = u16_at(g, st + 4)?;
    let vf2 = u16_at(g, st + 6)?;
    let s1 = value_size(vf1);
    let s2 = value_size(vf2);
    match format {
        1 => {
            let count = u16_at(g, st + 8)? as usize;
            if ci >= count {
                return None;
            }
            let ps = st + u16_at(g, st + 10 + 2 * ci)? as usize;
            let n = u16_at(g, ps)? as usize;
            let rs = 2 + s1 + s2;
            let (mut lo, mut hi) = (0usize, n);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let r = ps + 2 + rs * mid;
                let second = u16_at(g, r)?;
                if second < right {
                    lo = mid + 1;
                } else if second > right {
                    hi = mid;
                } else {
                    return xadvance(g, r + 2, vf1);
                }
            }
            None
        }
        2 => {
            let cd1 = st + u16_at(g, st + 8)? as usize;
            let cd2 = st + u16_at(g, st + 10)? as usize;
            let c1n = u16_at(g, st + 12)? as usize;
            let c2n = u16_at(g, st + 14)? as usize;
            let c1 = class(g, cd1, left) as usize;
            let c2 = class(g, cd2, right) as usize;
            if c1 >= c1n || c2 >= c2n {
                return None;
            }
            let r = st + 16 + (c1 * c2n + c2) * (s1 + s2);
            xadvance(g, r, vf1)
        }
        _ => None,
    }
}

pub(crate) fn coverage(g: &[u8], c: usize, glyph: u16) -> Option<usize> {
    let format = u16_at(g, c)?;
    let n = u16_at(g, c + 2)? as usize;
    let (mut lo, mut hi) = (0usize, n);
    match format {
        1 => {
            while lo < hi {
                let mid = (lo + hi) / 2;
                let v = u16_at(g, c + 4 + 2 * mid)?;
                if v < glyph {
                    lo = mid + 1;
                } else if v > glyph {
                    hi = mid;
                } else {
                    return Some(mid);
                }
            }
            None
        }
        2 => {
            while lo < hi {
                let mid = (lo + hi) / 2;
                let r = c + 4 + 6 * mid;
                let start = u16_at(g, r)?;
                let end = u16_at(g, r + 2)?;
                if glyph < start {
                    hi = mid;
                } else if glyph > end {
                    lo = mid + 1;
                } else {
                    return Some(u16_at(g, r + 4)? as usize + (glyph - start) as usize);
                }
            }
            None
        }
        _ => None,
    }
}

fn class(g: &[u8], c: usize, glyph: u16) -> u16 {
    class_opt(g, c, glyph).unwrap_or(0)
}

pub(crate) fn class_opt(g: &[u8], c: usize, glyph: u16) -> Option<u16> {
    match u16_at(g, c)? {
        1 => {
            let start = u16_at(g, c + 2)?;
            let n = u16_at(g, c + 4)?;
            if glyph >= start && glyph - start < n { u16_at(g, c + 6 + 2 * (glyph - start) as usize) } else { None }
        }
        2 => {
            let n = u16_at(g, c + 2)? as usize;
            let (mut lo, mut hi) = (0usize, n);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let r = c + 4 + 6 * mid;
                let start = u16_at(g, r)?;
                let end = u16_at(g, r + 2)?;
                if glyph < start {
                    hi = mid;
                } else if glyph > end {
                    lo = mid + 1;
                } else {
                    return u16_at(g, r + 4);
                }
            }
            None
        }
        _ => None,
    }
}
