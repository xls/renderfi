//! Table directory, head/hhea/hmtx/maxp/OS-2/name/cmap parsing.

use crate::reader::*;
use crate::{FontError, FontMetrics};

/// A validated table location: `data[off..off + len]` is in bounds.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Tab {
    pub off: usize,
    pub len: usize,
}

impl Tab {
    #[inline]
    pub fn get<'a>(&self, data: &'a [u8]) -> &'a [u8] {
        data.get(self.off..self.off + self.len).unwrap_or(&[])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CmapKind {
    Format0,
    Format4,
    Format6,
    Format12,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Cmap {
    pub kind: CmapKind,
    /// Subtable start (absolute) to the end of the cmap table.
    pub tab: Tab,
    /// Mac Roman subtable: only trust code points < 128.
    pub mac: bool,
    /// Windows symbol subtable: also try U+F000 + byte.
    pub symbol: bool,
}

/// Everything resolved at load time. Shared behind an `Arc` by `Font`.
#[derive(Debug, Default)]
pub(crate) struct FontInfo {
    pub metrics: FontMetrics,
    pub num_glyphs: u16,
    pub num_hmetrics: u16,
    pub long_loca: bool,
    pub hmtx: Tab,
    pub loca: Option<Tab>,
    pub glyf: Option<Tab>,
    pub cff: bool,
    /// The `CFF ` table and what was parsed from it (None: no usable CFF 1 data).
    pub cff_outlines: Option<(Tab, crate::cff::Cff)>,
    pub cmap: Option<Cmap>,
    pub name: Option<Tab>,
    /// 'kern' format 0 pair array (absolute offset of first pair) and pair count.
    pub kern_pairs: Option<(usize, usize)>,
    pub gpos: Option<Tab>,
    /// For each kerning lookup: PairPos subtable offsets relative to the GPOS table.
    pub gpos_lookups: Vec<Vec<u32>>,
    /// The GPOS mark positioning lookups.
    pub marks: crate::mark::Marks,
    /// GSUB table and its resolved ligature / single substitution lookups.
    pub gsub: Option<(Tab, crate::gsub::Gsub)>,
    pub gdef: Option<Tab>,
    /// The `MATH` table (formula layout).
    pub math: Option<Tab>,
    /// Hinting zones, measured on first use.
    pub zones: std::sync::OnceLock<crate::Zones>,
    /// Colour glyph tables (COLR, CBDT, sbix, SVG).
    pub color: crate::color::ColorTables,
    /// `color` has a usable table.
    pub has_color: bool,
    /// Weight, slant and pitch of the face.
    pub style: crate::system::face::Style,
    /// The variation tables (`fvar`, `avar`, `gvar`, `HVAR`) of a variable font.
    pub var: crate::var::VarTables,
}

const TAG_TTCF: [u8; 4] = *b"ttcf";

/// The table directory of one face of a font file.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TableDir {
    /// Offset of the first table record.
    records: usize,
    count: usize,
    /// CFF-flavoured OpenType ('OTTO').
    pub cff: bool,
}

impl TableDir {
    /// The table with this tag, when it lies inside `data`.
    pub(crate) fn find(&self, data: &[u8], tag: &[u8; 4]) -> Option<Tab> {
        for i in 0..self.count {
            let rec = self.records + 16 * i;
            if tag_at(data, rec)? == *tag {
                let off = u32_at(data, rec + 8)? as usize;
                let len = u32_at(data, rec + 12)? as usize;
                slice(data, off, len)?;
                return Some(Tab { off, len });
            }
        }
        None
    }
}

/// Number of faces in a font file: 1 for plain fonts, n for collections,
/// 0 when the data does not start like a font.
pub(crate) fn face_count(data: &[u8]) -> u32 {
    match tag_at(data, 0) {
        Some(TAG_TTCF) => u32_at(data, 8).unwrap_or(0).min((data.len().saturating_sub(12) / 4) as u32),
        Some([0, 1, 0, 0]) | Some([b't', b'r', b'u', b'e']) | Some([b'O', b'T', b'T', b'O']) => 1,
        _ => 0,
    }
}

/// Find the table directory of face `index` (0 for plain fonts).
pub(crate) fn table_dir(data: &[u8], index: u32) -> Result<TableDir, FontError> {
    let magic = tag_at(data, 0).ok_or(FontError::Malformed("file too short"))?;
    let dir = if magic == TAG_TTCF {
        let n = u32_at(data, 8).ok_or(FontError::Malformed("truncated ttc header"))?;
        if index >= n {
            return Err(FontError::BadIndex);
        }
        let o = 12usize.checked_add(index as usize * 4).ok_or(FontError::Malformed("ttc offset"))?;
        u32_at(data, o).ok_or(FontError::Malformed("truncated ttc header"))? as usize
    } else {
        if index != 0 {
            return Err(FontError::BadIndex);
        }
        0
    };
    let version = tag_at(data, dir).ok_or(FontError::Malformed("truncated table directory"))?;
    let cff = match &version {
        [0, 1, 0, 0] | b"true" => false,
        b"OTTO" => true,
        _ => return Err(FontError::Malformed("unknown sfnt version")),
    };
    let count = u16_at(data, dir + 4).ok_or(FontError::Malformed("truncated table directory"))? as usize;
    Ok(TableDir { records: dir + 12, count, cff })
}

pub(crate) fn parse(data: &[u8], index: u32) -> Result<FontInfo, FontError> {
    let dir = table_dir(data, index)?;
    let cff = dir.cff;
    let find = |tag: &[u8; 4]| dir.find(data, tag);

    let head = find(b"head").ok_or(FontError::Malformed("missing head"))?.get(data);
    let upem = u16_at(head, 18).ok_or(FontError::Malformed("truncated head"))?;
    if upem == 0 {
        return Err(FontError::Malformed("unitsPerEm is 0"));
    }
    let long_loca = i16_at(head, 50).ok_or(FontError::Malformed("truncated head"))? == 1;

    let maxp = find(b"maxp").ok_or(FontError::Malformed("missing maxp"))?.get(data);
    let num_glyphs = u16_at(maxp, 4).ok_or(FontError::Malformed("truncated maxp"))?;

    let hhea = find(b"hhea").ok_or(FontError::Malformed("missing hhea"))?.get(data);
    let hhea_asc = i16_at(hhea, 4).ok_or(FontError::Malformed("truncated hhea"))?;
    let hhea_desc = i16_at(hhea, 6).ok_or(FontError::Malformed("truncated hhea"))?;
    let hhea_gap = i16_at(hhea, 8).ok_or(FontError::Malformed("truncated hhea"))?;
    let mut num_hmetrics = u16_at(hhea, 34).ok_or(FontError::Malformed("truncated hhea"))?;

    let hmtx = find(b"hmtx").ok_or(FontError::Malformed("missing hmtx"))?;
    // Clamp to what is actually present rather than failing.
    num_hmetrics = num_hmetrics.min((hmtx.len / 4).min(u16::MAX as usize) as u16);

    let mut metrics = FontMetrics {
        units_per_em: upem,
        ascender: hhea_asc as f32,
        descender: hhea_desc as f32,
        line_gap: hhea_gap as f32,
        ..FontMetrics::default()
    };
    // where the font wants an underline (post) and a line through (OS/2)
    if let Some(post) = find(b"post").map(|t| t.get(data))
        && let (Some(pos), Some(thick)) = (i16_at(post, 8), i16_at(post, 10))
        && thick > 0
    {
        (metrics.underline_position, metrics.underline_thickness) = (pos as f32, thick as f32);
    }
    if let Some(os2) = find(b"OS/2").map(|t| t.get(data))
        && let (Some(size), Some(pos)) = (i16_at(os2, 26), i16_at(os2, 28))
        && size > 0
    {
        (metrics.strikeout_position, metrics.strikeout_thickness) = (pos as f32, size as f32);
    }
    // the heights of the small and the capital letters (OS/2 version 2 on)
    if let Some(os2) = find(b"OS/2").map(|t| t.get(data))
        && u16_at(os2, 0).is_some_and(|v| v >= 2)
        && let (Some(x), Some(cap)) = (i16_at(os2, 86), i16_at(os2, 88))
    {
        (metrics.x_height, metrics.cap_height) = (x.max(0) as f32, cap.max(0) as f32);
    }
    if let Some(os2) = find(b"OS/2").map(|t| t.get(data))
        && let (Some(sel), Some(a), Some(d), Some(g)) =
            (u16_at(os2, 62), i16_at(os2, 68), i16_at(os2, 70), i16_at(os2, 72))
        {
            let use_typo = sel & (1 << 7) != 0;
            if use_typo || (hhea_asc == 0 && hhea_desc == 0) {
                metrics.ascender = a as f32;
                metrics.descender = d as f32;
                metrics.line_gap = g as f32;
            }
        }

    let (loca, glyf) = if cff { (None, None) } else { (find(b"loca"), find(b"glyf")) };
    let cff_outlines = if cff {
        find(b"CFF ").and_then(|t| crate::cff::parse(t.get(data)).map(|c| (t, c)))
    } else {
        None
    };
    let cmap = find(b"cmap").and_then(|t| select_cmap(data, t));
    let name = find(b"name");
    let kern_pairs = find(b"kern").and_then(|t| parse_kern(t.get(data)).map(|(o, n)| (t.off + o, n)));
    let gpos = find(b"GPOS");
    let gpos_lookups = gpos.map(|t| crate::kern::resolve_gpos(t.get(data))).unwrap_or_default();
    let marks = gpos.map(|t| crate::mark::resolve(t.get(data))).unwrap_or_default();
    let gdef = find(b"GDEF");
    let gdef_data = gdef.map_or(&[][..], |t| t.get(data));
    let gsub = find(b"GSUB").and_then(|t| crate::gsub::parse(t.get(data), gdef_data, num_glyphs).map(|g| (t, g)));

    let color = crate::color::ColorTables {
        colr: find(b"COLR").and_then(|t| crate::colr::parse(t.get(data)).map(|c| (t, c))),
        cpal: find(b"CPAL"),
        cblc: find(b"CBLC"),
        cbdt: find(b"CBDT"),
        sbix: find(b"sbix"),
        svg: find(b"SVG "),
    };
    // without the `color-emoji` feature colour fonts draw their outlines, in one colour
    let has_color = cfg!(feature = "color-emoji") && color.any();

    Ok(FontInfo {
        metrics,
        num_glyphs,
        num_hmetrics,
        long_loca,
        hmtx,
        loca,
        glyf,
        cff,
        cff_outlines,
        cmap,
        name,
        kern_pairs,
        gpos,
        gpos_lookups,
        marks,
        gsub,
        gdef,
        math: find(b"MATH"),
        zones: Default::default(),
        color,
        has_color,
        style: crate::system::face::style(data, &dir),
        var: if cff { crate::var::VarTables::default() } else { crate::var::parse(data, &dir) },
    })
}

// ---------------------------------------------------------------------------
// cmap

pub(crate) fn select_cmap(data: &[u8], t: Tab) -> Option<Cmap> {
    let cm = t.get(data);
    let n = u16_at(cm, 2)? as usize;
    let mut best: Option<(u32, Cmap)> = None;
    for i in 0..n {
        let rec = 4 + 8 * i;
        let (Some(pid), Some(eid), Some(off)) = (u16_at(cm, rec), u16_at(cm, rec + 2), u32_at(cm, rec + 4)) else {
            break;
        };
        let off = off as usize;
        let Some(format) = u16_at(cm, off) else { continue };
        let unicode = pid == 0 || (pid == 3 && (eid == 1 || eid == 10));
        let symbol = pid == 3 && eid == 0;
        let mac = pid == 1 && eid == 0;
        let (kind, score) = match (format, unicode, symbol, mac) {
            (12, true, _, _) => (CmapKind::Format12, 10),
            (4, true, _, _) => (CmapKind::Format4, 8),
            (6, true, _, _) => (CmapKind::Format6, 6),
            (0, true, _, _) => (CmapKind::Format0, 5),
            (4, _, true, _) => (CmapKind::Format4, 4),
            (6, _, _, true) => (CmapKind::Format6, 3),
            (0, _, _, true) => (CmapKind::Format0, 2),
            _ => continue,
        };
        if best.as_ref().is_some_and(|(s, _)| *s >= score) {
            continue;
        }
        let tab = Tab { off: t.off + off, len: t.len - off };
        best = Some((score, Cmap { kind, tab, mac, symbol }));
    }
    best.map(|(_, c)| c)
}

pub(crate) fn cmap_lookup(data: &[u8], cmap: &Cmap, ch: char) -> Option<u16> {
    let s = cmap.tab.get(data);
    let c = ch as u32;
    if cmap.mac && c >= 128 {
        return None;
    }
    let g = match cmap.kind {
        CmapKind::Format4 => {
            let g = lookup4(s, c);
            if g.is_none() && cmap.symbol && c < 256 { lookup4(s, 0xF000 + c) } else { g }
        }
        CmapKind::Format12 => lookup12(s, c),
        CmapKind::Format0 => {
            if c < 256 {
                u8_at(s, 6 + c as usize).map(u16::from)
            } else {
                None
            }
        }
        CmapKind::Format6 => {
            let first = u16_at(s, 6)? as u32;
            let count = u16_at(s, 8)? as u32;
            if c >= first && c - first < count { u16_at(s, 10 + 2 * (c - first) as usize) } else { None }
        }
    }?;
    if g == 0 { None } else { Some(g) }
}

fn lookup4(s: &[u8], c: u32) -> Option<u16> {
    if c > 0xFFFF {
        return None;
    }
    let segx2 = u16_at(s, 6)? as usize;
    let seg = segx2 / 2;
    let ends = 14;
    let starts = 16 + segx2;
    let deltas = 16 + 2 * segx2;
    let ranges = 16 + 3 * segx2;
    // First segment whose endCode >= c.
    let (mut lo, mut hi) = (0usize, seg);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if (u16_at(s, ends + 2 * mid)? as u32) < c {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    if lo >= seg {
        return None;
    }
    let start = u16_at(s, starts + 2 * lo)? as u32;
    if c < start {
        return None;
    }
    let delta = u16_at(s, deltas + 2 * lo)?;
    let ro = u16_at(s, ranges + 2 * lo)? as usize;
    if ro == 0 {
        Some((c as u16).wrapping_add(delta))
    } else {
        let addr = ranges + 2 * lo + ro + 2 * (c - start) as usize;
        let g = u16_at(s, addr)?;
        if g == 0 { None } else { Some(g.wrapping_add(delta)) }
    }
}

fn lookup12(s: &[u8], c: u32) -> Option<u16> {
    let n = u32_at(s, 12)? as usize;
    let n = n.min(s.len().saturating_sub(16) / 12);
    let (mut lo, mut hi) = (0usize, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let g = 16 + 12 * mid;
        let start = u32_at(s, g)?;
        let end = u32_at(s, g + 4)?;
        if c < start {
            hi = mid;
        } else if c > end {
            lo = mid + 1;
        } else {
            let id = u32_at(s, g + 8)?.checked_add(c - start)?;
            return u16::try_from(id).ok();
        }
    }
    None
}

// ---------------------------------------------------------------------------
// kern (format 0)

/// Returns (offset of the pair array relative to the kern table, pair count).
fn parse_kern(k: &[u8]) -> Option<(usize, usize)> {
    // Only the OpenType (Microsoft) layout: version u16 = 0.
    if u16_at(k, 0)? != 0 {
        return None;
    }
    let n = u16_at(k, 2)? as usize;
    let mut off = 4usize;
    for _ in 0..n {
        let len = u16_at(k, off + 2)? as usize;
        let coverage = u16_at(k, off + 4)?;
        let format = coverage >> 8;
        let horizontal = coverage & 1 != 0;
        let minimum = coverage & 2 != 0;
        let cross = coverage & 4 != 0;
        if format == 0 && horizontal && !minimum && !cross {
            let npairs = u16_at(k, off + 6)? as usize;
            let pairs = off + 14;
            let avail = k.len().saturating_sub(pairs) / 6;
            return Some((pairs, npairs.min(avail)));
        }
        if len < 6 {
            return None;
        }
        off += len;
    }
    None
}

pub(crate) fn kern_lookup(data: &[u8], pairs: usize, n: usize, left: u16, right: u16) -> Option<i16> {
    let key = ((left as u32) << 16) | right as u32;
    let (mut lo, mut hi) = (0usize, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let rec = pairs + 6 * mid;
        let k = u32_at(data, rec)?;
        if k < key {
            lo = mid + 1;
        } else if k > key {
            hi = mid;
        } else {
            return i16_at(data, rec + 4);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// name

pub(crate) fn family_name(name: &[u8]) -> Option<String> {
    let count = u16_at(name, 2)? as usize;
    let storage = u16_at(name, 4)? as usize;
    // Rank: (nameID 16 before 1) then (Windows en-US, Windows other, Unicode, Mac Roman).
    let mut best: Option<(u32, usize, usize, bool)> = None;
    for i in 0..count {
        let r = 6 + 12 * i;
        let (Some(pid), Some(eid), Some(lang), Some(nid), Some(len), Some(off)) = (
            u16_at(name, r),
            u16_at(name, r + 2),
            u16_at(name, r + 4),
            u16_at(name, r + 6),
            u16_at(name, r + 8),
            u16_at(name, r + 10),
        ) else {
            break;
        };
        let id_rank = match nid {
            16 => 0,
            1 => 10,
            _ => continue,
        };
        let (plat_rank, utf16) = match (pid, eid) {
            (3, 1) | (3, 10) | (3, 0) => (if lang == 0x409 { 0 } else { 1 }, true),
            (0, _) => (2, true),
            (1, 0) => (3, false),
            _ => continue,
        };
        let rank = id_rank + plat_rank;
        if len == 0 || best.as_ref().is_some_and(|b| b.0 <= rank) {
            continue;
        }
        best = Some((rank, storage + off as usize, len as usize, utf16));
    }
    let (_, off, len, utf16) = best?;
    let bytes = slice(name, off, len)?;
    if utf16 {
        let units = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]]));
        Some(char::decode_utf16(units).map(|r| r.unwrap_or('\u{FFFD}')).collect())
    } else {
        Some(bytes.iter().map(|&b| mac_roman(b)).collect())
    }
}

const MAC_ROMAN_HIGH: &str = concat!(
    "ÄÅÇÉÑÖÜáàâäãåçéè",
    "êëíìîïñóòôöõúùûü",
    "†°¢£§•¶ß®©™´¨≠ÆØ",
    "∞±≤≥¥µ∂∑∏π∫ªºΩæø",
    "¿¡¬√ƒ≈∆«»…\u{A0}ÀÃÕŒœ",
    "–—“”‘’÷◊ÿŸ⁄€‹›ﬁﬂ",
    "‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔ",
    "\u{F8FF}ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ",
);

fn mac_roman(b: u8) -> char {
    if b < 128 { b as char } else { MAC_ROMAN_HIGH.chars().nth((b - 128) as usize).unwrap_or('\u{FFFD}') }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_roman_table_complete() {
        assert_eq!(MAC_ROMAN_HIGH.chars().count(), 128);
        assert_eq!(mac_roman(0x8E), 'é');
        assert_eq!(mac_roman(0xFF), 'ˇ');
        assert_eq!(mac_roman(b'A'), 'A');
    }

    #[test]
    fn format4_synthetic() {
        // Two segments: 'A'..'C' -> 10..12 via delta, and the 0xFFFF terminator.
        let mut s = vec![0u8; 14];
        s[0..2].copy_from_slice(&4u16.to_be_bytes());
        s[6..8].copy_from_slice(&4u16.to_be_bytes()); // segCountX2
        let push = |s: &mut Vec<u8>, v: u16| s.extend_from_slice(&v.to_be_bytes());
        push(&mut s, 0x43);
        push(&mut s, 0xFFFF); // ends
        push(&mut s, 0); // pad
        push(&mut s, 0x41);
        push(&mut s, 0xFFFF); // starts
        push(&mut s, (10u16).wrapping_sub(0x41));
        push(&mut s, 1); // deltas
        push(&mut s, 0);
        push(&mut s, 0); // range offsets
        assert_eq!(lookup4(&s, 0x41), Some(10));
        assert_eq!(lookup4(&s, 0x43), Some(12));
        assert_eq!(lookup4(&s, 0x40), None);
        assert_eq!(lookup4(&s, 0x44), None);
        assert_eq!(lookup4(&s, 0x1F600), None);
        // Truncations never panic.
        for n in 0..s.len() {
            let _ = lookup4(&s[..n], 0x42);
        }
    }

    #[test]
    fn kern_format0_synthetic() {
        let mut k = Vec::new();
        let push = |k: &mut Vec<u8>, v: u16| k.extend_from_slice(&v.to_be_bytes());
        push(&mut k, 0);
        push(&mut k, 1); // version, nTables
        push(&mut k, 0);
        push(&mut k, 14 + 12);
        push(&mut k, 1); // subtable header: horizontal, format 0
        push(&mut k, 2);
        push(&mut k, 12);
        push(&mut k, 1);
        push(&mut k, 0);
        push(&mut k, 5);
        push(&mut k, 7);
        push(&mut k, (-30i16) as u16);
        push(&mut k, 6);
        push(&mut k, 1);
        push(&mut k, 15);
        let (off, n) = parse_kern(&k).unwrap();
        assert_eq!(n, 2);
        assert_eq!(kern_lookup(&k, off, n, 5, 7), Some(-30));
        assert_eq!(kern_lookup(&k, off, n, 6, 1), Some(15));
        assert_eq!(kern_lookup(&k, off, n, 6, 2), None);
    }
}
