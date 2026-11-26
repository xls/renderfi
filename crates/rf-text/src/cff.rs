//! CFF outlines ('OTTO' fonts, table `CFF `), Type 2 charstrings.
//!
//! What is handled: the header, INDEX data, the Top DICT (CharStrings,
//! Private, CharstringType, ROS, FDArray, FDSelect), the Private DICT (Subrs),
//! global and local subroutines, and all Type 2 path and hint operators.
//!
//! Not handled (the outline call returns false):
//! - CFF2 (variable fonts).
//! - `endchar` with accent arguments (the old "seac" composition).
//! - The rare operators `put`, `get`, `ifelse` and `random`.
//!
//! Safety limits: subroutines nest at most 10 deep, the stack holds at most 48
//! values, and one glyph may run a bounded number of operators. Every read is
//! bounds-checked, so bad data gives `false`, never a panic.

use crate::OutlineSink;
use crate::reader::*;

const MAX_STACK: usize = 48;
const MAX_DEPTH: u32 = 10;
/// Upper bound on operators run for one glyph (guards against subroutine fan-out).
const MAX_OPS: u32 = 100_000;
/// Upper bound on path commands for one glyph.
const MAX_CMDS: usize = 1 << 16;
const MAX_FDS: u32 = 256;

/// A CFF INDEX. Positions are relative to the start of the CFF table.
#[derive(Clone, Copy, Debug, Default)]
struct Index {
    count: u32,
    off_size: u8,
    /// Start of the offset array.
    offsets: usize,
    /// Offsets are 1-based: element `i` is `base + off[i] .. base + off[i + 1]`.
    base: usize,
}

impl Index {
    /// Parse the INDEX at `at`. Returns it and the position just past it.
    fn parse(d: &[u8], at: usize) -> Option<(Index, usize)> {
        let count = u16_at(d, at)? as u32;
        if count == 0 {
            return Some((Index::default(), at.checked_add(2)?));
        }
        let off_size = u8_at(d, at + 2)?;
        if !(1..=4).contains(&off_size) {
            return None;
        }
        let offsets = at + 3;
        let base = offsets.checked_add((count as usize + 1) * off_size as usize)? - 1;
        let idx = Index { count, off_size, offsets, base };
        let end = base.checked_add(idx.offset(d, count)?)?;
        if end > d.len() {
            return None;
        }
        Some((idx, end))
    }

    fn offset(&self, d: &[u8], i: u32) -> Option<usize> {
        let os = self.off_size as usize;
        let b = slice(d, self.offsets.checked_add(i as usize * os)?, os)?;
        Some(b.iter().fold(0usize, |v, &x| (v << 8) | x as usize))
    }

    fn get<'a>(&self, d: &'a [u8], i: u32) -> Option<&'a [u8]> {
        if i >= self.count {
            return None;
        }
        let a = self.offset(d, i)?;
        let b = self.offset(d, i + 1)?;
        if a == 0 || b < a {
            return None;
        }
        d.get(self.base.checked_add(a)?..self.base.checked_add(b)?)
    }
}

/// Everything needed to draw glyphs, found once at load time.
#[derive(Debug, Default)]
pub(crate) struct Cff {
    charstrings: Index,
    gsubrs: Index,
    /// Local subroutines of a plain (not CID-keyed) font.
    subrs: Option<Index>,
    /// CID-keyed fonts: local subroutines per Font DICT, and the FDSelect position.
    fd_subrs: Vec<Option<Index>>,
    fd_select: Option<usize>,
}

/// Read DICT data and call `f(operator, operands)` for each entry.
/// Escaped operators are `1200 + second byte`. Real numbers are read as 0
/// (no value this crate needs is a real number).
fn parse_dict(d: &[u8], mut f: impl FnMut(u16, &[f64])) -> Option<()> {
    let mut ops = [0f64; MAX_STACK];
    let mut n = 0usize;
    let mut i = 0usize;
    while i < d.len() {
        let b0 = d[i];
        let v: f64 = match b0 {
            0..=21 => {
                let op = if b0 == 12 {
                    i += 1;
                    1200 + *d.get(i)? as u16
                } else {
                    b0 as u16
                };
                i += 1;
                f(op, &ops[..n]);
                n = 0;
                continue;
            }
            28 => {
                let v = i16_at(d, i + 1)? as f64;
                i += 3;
                v
            }
            29 => {
                let v = u32_at(d, i + 1)? as i32 as f64;
                i += 5;
                v
            }
            30 => {
                // Real number: nibbles up to one that is 0xF.
                i += 1;
                loop {
                    let b = *d.get(i)?;
                    i += 1;
                    if b >> 4 == 0xF || b & 0xF == 0xF {
                        break;
                    }
                }
                0.0
            }
            32..=246 => {
                i += 1;
                b0 as f64 - 139.0
            }
            247..=250 => {
                let b1 = *d.get(i + 1)? as f64;
                i += 2;
                (b0 as f64 - 247.0) * 256.0 + b1 + 108.0
            }
            251..=254 => {
                let b1 = *d.get(i + 1)? as f64;
                i += 2;
                -(b0 as f64 - 251.0) * 256.0 - b1 - 108.0
            }
            _ => return None,
        };
        if n >= MAX_STACK {
            return None;
        }
        ops[n] = v;
        n += 1;
    }
    Some(())
}

/// Turn a DICT operand into a table offset or size.
fn to_usize(v: f64) -> Option<usize> {
    if v >= 0.0 && v <= u32::MAX as f64 { Some(v as usize) } else { None }
}

/// Local subroutines of the Private DICT at `[off, off + size)`.
fn private_subrs(d: &[u8], size: usize, off: usize) -> Option<Index> {
    let p = slice(d, off, size)?;
    let mut subrs = None;
    parse_dict(p, |op, a| {
        if op == 19 && a.len() == 1 {
            subrs = to_usize(a[0]);
        }
    })?;
    let at = off.checked_add(subrs?)?;
    Some(Index::parse(d, at)?.0)
}

/// (size, offset) of the Private DICT named by a Top or Font DICT.
fn private_of(dict: &[u8]) -> Option<(usize, usize)> {
    let mut out = None;
    parse_dict(dict, |op, a| {
        if op == 18 && a.len() == 2 {
            out = to_usize(a[0]).zip(to_usize(a[1]));
        }
    })?;
    out
}

/// Parse the `CFF ` table. `None` when it is not a CFF 1 table we can use.
pub(crate) fn parse(d: &[u8]) -> Option<Cff> {
    if u8_at(d, 0)? != 1 {
        return None; // CFF2 or unknown
    }
    let hdr = u8_at(d, 2)? as usize;
    let (_names, e) = Index::parse(d, hdr)?;
    let (tops, e) = Index::parse(d, e)?;
    let (_strings, e) = Index::parse(d, e)?;
    let (gsubrs, _) = Index::parse(d, e)?;
    let top = tops.get(d, 0)?;

    let mut cs_off = None;
    let mut private = None;
    let mut cs_type = 2.0;
    let mut cid = false;
    let mut fd_array = None;
    let mut fd_select = None;
    parse_dict(top, |op, a| match (op, a.len()) {
        (17, 1) => cs_off = to_usize(a[0]),
        (18, 2) => private = to_usize(a[0]).zip(to_usize(a[1])),
        (1206, 1) => cs_type = a[0],
        (1230, _) => cid = true,
        (1236, 1) => fd_array = to_usize(a[0]),
        (1237, 1) => fd_select = to_usize(a[0]),
        _ => {}
    })?;
    if cs_type != 2.0 {
        return None;
    }
    let (charstrings, _) = Index::parse(d, cs_off?)?;
    let mut cff = Cff { charstrings, gsubrs, ..Cff::default() };
    if cid || fd_array.is_some() {
        let (fds, _) = Index::parse(d, fd_array?)?;
        let sel = fd_select?;
        u8_at(d, sel)?;
        cff.fd_select = Some(sel);
        for i in 0..fds.count.min(MAX_FDS) {
            let subrs = fds.get(d, i).and_then(private_of).and_then(|(s, o)| private_subrs(d, s, o));
            cff.fd_subrs.push(subrs);
        }
    } else if let Some((size, off)) = private {
        cff.subrs = private_subrs(d, size, off);
    }
    Some(cff)
}

/// Font DICT index of a glyph in a CID-keyed font.
fn fd_index(d: &[u8], sel: usize, gid: u16) -> Option<usize> {
    match u8_at(d, sel)? {
        0 => u8_at(d, sel + 1 + gid as usize).map(usize::from),
        3 => {
            let n = u16_at(d, sel + 1)? as usize;
            let rec = |i: usize| sel + 3 + 3 * i;
            if n == 0 || gid < u16_at(d, rec(0))? || gid >= u16_at(d, rec(n))? {
                return None;
            }
            // Last range whose first glyph is <= gid.
            let (mut lo, mut hi) = (0usize, n);
            while hi - lo > 1 {
                let mid = (lo + hi) / 2;
                if u16_at(d, rec(mid))? <= gid {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            u8_at(d, rec(lo) + 2).map(usize::from)
        }
        _ => None,
    }
}

#[inline]
fn bias(count: u32) -> i32 {
    if count < 1240 {
        107
    } else if count < 33900 {
        1131
    } else {
        32768
    }
}

#[derive(Clone, Copy)]
enum Cmd {
    Move(f32, f32),
    Line(f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

struct Interp<'a> {
    d: &'a [u8],
    gsubrs: Index,
    subrs: Option<Index>,
    stack: [f32; MAX_STACK],
    sp: usize,
    x: f32,
    y: f32,
    stems: usize,
    /// True once the first stack-clearing operator ran (the width can only come before it).
    seen_clear: bool,
    open: bool,
    ops: u32,
    out: Vec<Cmd>,
}

type R<T> = Result<T, ()>;

impl Interp<'_> {
    #[inline]
    fn push(&mut self, v: f32) -> R<()> {
        if self.sp >= MAX_STACK {
            return Err(());
        }
        self.stack[self.sp] = v;
        self.sp += 1;
        Ok(())
    }

    #[inline]
    fn pop(&mut self) -> R<f32> {
        if self.sp == 0 {
            return Err(());
        }
        self.sp -= 1;
        Ok(self.stack[self.sp])
    }

    /// Arguments of a stack-clearing operator. On the first such operator an
    /// extra leading value (when `has_width` says so for this count) is the
    /// advance width and is dropped. The stack is cleared.
    fn take_args(&mut self, has_width: impl Fn(usize) -> bool) -> ([f32; MAX_STACK], usize) {
        let mut start = 0;
        if !self.seen_clear {
            self.seen_clear = true;
            if has_width(self.sp) {
                start = 1;
            }
        }
        let mut a = [0f32; MAX_STACK];
        let n = self.sp - start;
        a[..n].copy_from_slice(&self.stack[start..self.sp]);
        self.sp = 0;
        (a, n)
    }

    /// Path arguments (no width allowed). Clears the stack.
    fn path_args(&mut self) -> ([f32; MAX_STACK], usize) {
        let a = self.stack;
        let n = self.sp;
        self.sp = 0;
        (a, n)
    }

    fn emit(&mut self, c: Cmd) -> R<()> {
        if self.out.len() >= MAX_CMDS {
            return Err(());
        }
        self.out.push(c);
        Ok(())
    }

    fn move_to(&mut self, dx: f32, dy: f32) -> R<()> {
        if self.open {
            self.emit(Cmd::Close)?;
        }
        self.x += dx;
        self.y += dy;
        self.open = true;
        self.emit(Cmd::Move(self.x, self.y))
    }

    /// Start a contour at the current point if none is open (bad data, but keep the sink consistent).
    fn ensure_open(&mut self) -> R<()> {
        if !self.open {
            self.open = true;
            self.emit(Cmd::Move(self.x, self.y))?;
        }
        Ok(())
    }

    fn line(&mut self, dx: f32, dy: f32) -> R<()> {
        self.ensure_open()?;
        self.x += dx;
        self.y += dy;
        self.emit(Cmd::Line(self.x, self.y))
    }

    #[allow(clippy::too_many_arguments)]
    fn curve(&mut self, dx1: f32, dy1: f32, dx2: f32, dy2: f32, dx3: f32, dy3: f32) -> R<()> {
        self.ensure_open()?;
        let (c1x, c1y) = (self.x + dx1, self.y + dy1);
        let (c2x, c2y) = (c1x + dx2, c1y + dy2);
        self.x = c2x + dx3;
        self.y = c2y + dy3;
        self.emit(Cmd::Cubic(c1x, c1y, c2x, c2y, self.x, self.y))
    }

    /// hvcurveto / vhcurveto: curves that start alternately horizontal and vertical.
    fn alt_curves(&mut self, a: &[f32], mut horiz: bool) -> R<()> {
        let n = a.len();
        if n < 4 || n % 4 > 1 {
            return Err(());
        }
        let mut i = 0;
        while i + 4 <= n {
            let last = if n - i == 5 { a[i + 4] } else { 0.0 };
            if horiz {
                self.curve(a[i], 0.0, a[i + 1], a[i + 2], last, a[i + 3])?;
            } else {
                self.curve(0.0, a[i], a[i + 1], a[i + 2], a[i + 3], last)?;
            }
            i += 4;
            horiz = !horiz;
        }
        Ok(())
    }

    fn call(&mut self, local: bool, depth: u32) -> R<bool> {
        let idx = if local { self.subrs.ok_or(())? } else { self.gsubrs };
        let i = self.pop()? as i32 + bias(idx.count);
        let sub = u32::try_from(i).ok().and_then(|i| idx.get(self.d, i)).ok_or(())?;
        self.run(sub, depth + 1)
    }

    /// Run one charstring. Returns Ok(true) when `endchar` was reached.
    fn run(&mut self, cs: &[u8], depth: u32) -> R<bool> {
        if depth > MAX_DEPTH {
            return Err(());
        }
        let mut i = 0usize;
        while i < cs.len() {
            let b0 = cs[i];
            i += 1;
            if b0 >= 32 || b0 == 28 {
                let v = match b0 {
                    28 => {
                        let v = i16_at(cs, i).ok_or(())? as f32;
                        i += 2;
                        v
                    }
                    32..=246 => b0 as f32 - 139.0,
                    247..=250 => {
                        let b1 = *cs.get(i).ok_or(())? as f32;
                        i += 1;
                        (b0 as f32 - 247.0) * 256.0 + b1 + 108.0
                    }
                    251..=254 => {
                        let b1 = *cs.get(i).ok_or(())? as f32;
                        i += 1;
                        -(b0 as f32 - 251.0) * 256.0 - b1 - 108.0
                    }
                    _ => {
                        let v = u32_at(cs, i).ok_or(())? as i32 as f32 / 65536.0;
                        i += 4;
                        v
                    }
                };
                self.push(v)?;
                continue;
            }
            self.ops += 1;
            if self.ops > MAX_OPS {
                return Err(());
            }
            match b0 {
                // hstem, vstem, hstemhm, vstemhm
                1 | 3 | 18 | 23 => {
                    let (_, n) = self.take_args(|n| n % 2 == 1);
                    self.stems += n / 2;
                }
                // hintmask, cntrmask: a pending stem list is an implicit vstem.
                19 | 20 => {
                    let (_, n) = self.take_args(|n| n % 2 == 1);
                    self.stems += n / 2;
                    let bytes = self.stems.div_ceil(8);
                    if i + bytes > cs.len() {
                        return Err(());
                    }
                    i += bytes;
                }
                21 => {
                    let (a, n) = self.take_args(|n| n > 2);
                    if n != 2 {
                        return Err(());
                    }
                    self.move_to(a[0], a[1])?;
                }
                22 | 4 => {
                    let (a, n) = self.take_args(|n| n > 1);
                    if n != 1 {
                        return Err(());
                    }
                    if b0 == 22 { self.move_to(a[0], 0.0)? } else { self.move_to(0.0, a[0])? }
                }
                5 => {
                    let (a, n) = self.path_args();
                    if n < 2 || n % 2 != 0 {
                        return Err(());
                    }
                    for p in a[..n].as_chunks::<2>().0 {
                        self.line(p[0], p[1])?;
                    }
                }
                6 | 7 => {
                    let (a, n) = self.path_args();
                    if n == 0 {
                        return Err(());
                    }
                    let mut horiz = b0 == 6;
                    for &v in &a[..n] {
                        if horiz { self.line(v, 0.0)? } else { self.line(0.0, v)? }
                        horiz = !horiz;
                    }
                }
                8 => {
                    let (a, n) = self.path_args();
                    if n < 6 || n % 6 != 0 {
                        return Err(());
                    }
                    for c in a[..n].as_chunks::<6>().0 {
                        self.curve(c[0], c[1], c[2], c[3], c[4], c[5])?;
                    }
                }
                24 => {
                    // rcurveline: curves, then one line.
                    let (a, n) = self.path_args();
                    if n < 8 || (n - 2) % 6 != 0 {
                        return Err(());
                    }
                    for c in a[..n - 2].as_chunks::<6>().0 {
                        self.curve(c[0], c[1], c[2], c[3], c[4], c[5])?;
                    }
                    self.line(a[n - 2], a[n - 1])?;
                }
                25 => {
                    // rlinecurve: lines, then one curve.
                    let (a, n) = self.path_args();
                    if n < 8 || (n - 6) % 2 != 0 {
                        return Err(());
                    }
                    for p in a[..n - 6].as_chunks::<2>().0 {
                        self.line(p[0], p[1])?;
                    }
                    let c = &a[n - 6..n];
                    self.curve(c[0], c[1], c[2], c[3], c[4], c[5])?;
                }
                26 | 27 => {
                    // vvcurveto / hhcurveto, with an optional first extra value.
                    let (a, n) = self.path_args();
                    if n < 4 || n % 4 > 1 {
                        return Err(());
                    }
                    let (mut extra, mut k) = if n % 4 == 1 { (a[0], 1) } else { (0.0, 0) };
                    while k + 4 <= n {
                        let c = &a[k..k + 4];
                        if b0 == 26 {
                            self.curve(extra, c[0], c[1], c[2], 0.0, c[3])?;
                        } else {
                            self.curve(c[0], extra, c[1], c[2], c[3], 0.0)?;
                        }
                        extra = 0.0;
                        k += 4;
                    }
                }
                30 | 31 => {
                    let (a, n) = self.path_args();
                    self.alt_curves(&a[..n], b0 == 31)?;
                }
                10 | 29 => {
                    if self.call(b0 == 10, depth)? {
                        return Ok(true);
                    }
                }
                11 => return Ok(false),
                14 => {
                    let (_, n) = self.take_args(|n| n == 1 || n == 5);
                    if n != 0 {
                        return Err(()); // accent composition (seac) is not supported
                    }
                    if self.open {
                        self.open = false;
                        self.emit(Cmd::Close)?;
                    }
                    return Ok(true);
                }
                12 => {
                    let b1 = *cs.get(i).ok_or(())?;
                    i += 1;
                    self.escape(b1)?;
                }
                _ => return Err(()),
            }
        }
        // Ran off the end: like `return` (lenient for subroutines and top level).
        Ok(false)
    }

    fn escape(&mut self, op: u8) -> R<()> {
        match op {
            34..=37 => {
                let (a, n) = self.path_args();
                let a = &a[..n];
                match (op, n) {
                    // hflex
                    (34, 7) => {
                        self.curve(a[0], 0.0, a[1], a[2], a[3], 0.0)?;
                        self.curve(a[4], 0.0, a[5], -a[2], a[6], 0.0)
                    }
                    // flex
                    (35, 13) => {
                        self.curve(a[0], a[1], a[2], a[3], a[4], a[5])?;
                        self.curve(a[6], a[7], a[8], a[9], a[10], a[11])
                    }
                    // hflex1
                    (36, 9) => {
                        self.curve(a[0], a[1], a[2], a[3], a[4], 0.0)?;
                        self.curve(a[5], 0.0, a[6], a[7], a[8], -(a[1] + a[3] + a[7]))
                    }
                    // flex1
                    (37, 11) => {
                        let dx: f32 = [a[0], a[2], a[4], a[6], a[8]].iter().sum();
                        let dy: f32 = [a[1], a[3], a[5], a[7], a[9]].iter().sum();
                        let (dx6, dy6) = if dx.abs() > dy.abs() { (a[10], -dy) } else { (-dx, a[10]) };
                        self.curve(a[0], a[1], a[2], a[3], a[4], a[5])?;
                        self.curve(a[6], a[7], a[8], a[9], dx6, dy6)
                    }
                    _ => Err(()),
                }
            }
            // Simple arithmetic and stack operators.
            3 | 4 | 10 | 11 | 12 | 15 | 24 => {
                let b = self.pop()?;
                let a = self.pop()?;
                let v = match op {
                    3 => (a != 0.0 && b != 0.0) as u8 as f32,
                    4 => (a != 0.0 || b != 0.0) as u8 as f32,
                    10 => a + b,
                    11 => a - b,
                    12 => {
                        if b == 0.0 {
                            return Err(());
                        }
                        a / b
                    }
                    15 => (a == b) as u8 as f32,
                    _ => a * b,
                };
                self.push(v)
            }
            5 | 9 | 14 | 26 => {
                let a = self.pop()?;
                let v = match op {
                    5 => (a == 0.0) as u8 as f32,
                    9 => a.abs(),
                    14 => -a,
                    _ => a.max(0.0).sqrt(),
                };
                self.push(v)
            }
            18 => self.pop().map(|_| ()),
            27 => {
                let a = self.pop()?;
                self.push(a)?;
                self.push(a)
            }
            28 => {
                let b = self.pop()?;
                let a = self.pop()?;
                self.push(b)?;
                self.push(a)
            }
            _ => Err(()), // put, get, ifelse, random, index, roll and reserved operators
        }
    }
}

/// Draw glyph `gid`. `d` is the `CFF ` table. Returns false for empty glyphs
/// and for bad or unsupported charstrings (nothing is sent to the sink then).
pub(crate) fn outline(d: &[u8], cff: &Cff, gid: u16, sink: &mut dyn OutlineSink) -> bool {
    let Some(cs) = cff.charstrings.get(d, gid as u32) else { return false };
    let subrs = match cff.fd_select {
        Some(sel) => match fd_index(d, sel, gid).and_then(|i| cff.fd_subrs.get(i)) {
            Some(s) => *s,
            None => return false,
        },
        None => cff.subrs,
    };
    let mut it = Interp {
        d,
        gsubrs: cff.gsubrs,
        subrs,
        stack: [0.0; MAX_STACK],
        sp: 0,
        x: 0.0,
        y: 0.0,
        stems: 0,
        seen_clear: false,
        open: false,
        ops: 0,
        out: Vec::new(),
    };
    if it.run(cs, 0).is_err() {
        return false;
    }
    if it.open {
        it.out.push(Cmd::Close);
    }
    if it.out.is_empty() {
        return false;
    }
    for c in &it.out {
        match *c {
            Cmd::Move(x, y) => sink.move_to(x, y),
            Cmd::Line(x, y) => sink.line_to(x, y),
            Cmd::Cubic(a, b, c, d, e, f) => sink.cubic_to(a, b, c, d, e, f),
            Cmd::Close => sink.close(),
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Encode an integer as a charstring operand.
    fn num(v: i32, out: &mut Vec<u8>) {
        if (-107..=107).contains(&v) {
            out.push((v + 139) as u8);
        } else {
            out.push(28);
            out.extend_from_slice(&(v as i16).to_be_bytes());
        }
    }

    fn index(items: &[Vec<u8>]) -> Vec<u8> {
        let mut out = (items.len() as u16).to_be_bytes().to_vec();
        if items.is_empty() {
            return out;
        }
        out.push(4);
        let mut off = 1u32;
        out.extend_from_slice(&off.to_be_bytes());
        for it in items {
            off += it.len() as u32;
            out.extend_from_slice(&off.to_be_bytes());
        }
        for it in items {
            out.extend_from_slice(it);
        }
        out
    }

    struct Rec(Vec<String>);
    impl OutlineSink for Rec {
        fn move_to(&mut self, x: f32, y: f32) {
            self.0.push(format!("M{x},{y}"));
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.0.push(format!("L{x},{y}"));
        }
        fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {
            self.0.push("Q".into());
        }
        fn cubic_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
            self.0.push(format!("C{a},{b},{c},{d},{x},{y}"));
        }
        fn close(&mut self) {
            self.0.push("Z".into());
        }
    }

    /// A small plain CFF font with one glyph, one local and one global subroutine.
    fn build(glyph: Vec<u8>, lsub: Vec<u8>, gsub: Vec<u8>) -> Vec<u8> {
        let header = vec![1, 0, 4, 4];
        let names = index(&[b"T".to_vec()]);
        let strings = index(&[]);
        let gsubrs = index(&[gsub]);
        let charstrings = index(&[glyph]);
        // Private DICT: Subrs at offset = private size (right after it).
        let mut private = Vec::new();
        // Top DICT with fixed-width (5 byte) integers so its size is known up front.
        let top_len = 5 + 1 + 5 + 5 + 1;
        let top_index_len = 2 + 1 + 8 + top_len;
        let cs_off = header.len() + names.len() + top_index_len + strings.len() + gsubrs.len();
        let priv_off = cs_off + charstrings.len();
        let priv_size = 3 + 1; // `28 hi lo` + op 19
        let int5 = |v: i32, o: &mut Vec<u8>| {
            o.push(29);
            o.extend_from_slice(&v.to_be_bytes());
        };
        let mut top = Vec::new();
        int5(cs_off as i32, &mut top);
        top.push(17);
        int5(priv_size, &mut top);
        int5(priv_off as i32, &mut top);
        top.push(18);
        assert_eq!(top.len(), top_len);
        private.push(28);
        private.extend_from_slice(&(priv_size as i16).to_be_bytes());
        private.push(19);
        let lsubrs = index(&[lsub]);
        let mut out = header;
        out.extend(names);
        out.extend(index(&[top]));
        out.extend(strings);
        out.extend(gsubrs);
        assert_eq!(out.len(), cs_off);
        out.extend(charstrings);
        out.extend(private);
        out.extend(lsubrs);
        out
    }

    #[test]
    fn synthetic_charstring() {
        // width 500, hstem 0 10, hintmask (1 byte), rmoveto 10 20, callsubr 0
        // (bias 107), callgsubr 0, hflex, endchar.
        let mut g = Vec::new();
        for v in [500, 0, 10] {
            num(v, &mut g);
        }
        g.push(1);
        num(5, &mut g);
        num(6, &mut g); // implicit vstem
        g.push(19);
        g.push(0xC0);
        num(10, &mut g);
        num(20, &mut g);
        g.push(21);
        num(-107, &mut g);
        g.push(10);
        num(-107, &mut g);
        g.push(29);
        g.push(14);
        // local: hlineto 30 40 (h then v), return
        let mut l = Vec::new();
        num(30, &mut l);
        num(40, &mut l);
        l.push(6);
        l.push(11);
        // global: rrcurveto 1 2 3 4 5 6, return
        let mut gs = Vec::new();
        for v in 1..=6 {
            num(v, &mut gs);
        }
        gs.push(8);
        gs.push(11);
        let font = build(g, l, gs);
        let cff = parse(&font).unwrap();
        let mut r = Rec(Vec::new());
        assert!(outline(&font, &cff, 0, &mut r));
        assert_eq!(r.0, ["M10,20", "L40,20", "L40,60", "C41,62,44,66,49,72", "Z"]);
        // Out-of-range glyph.
        assert!(!outline(&font, &cff, 1, &mut r));
        // Every truncation and many corruptions: no panic, contours always closed.
        for n in 0..font.len() {
            if let Some(c) = parse(&font[..n]) {
                let mut r = Rec(Vec::new());
                outline(&font[..n], &c, 0, &mut r);
            }
        }
        for i in 0..font.len() {
            for v in [0u8, 1, 12, 14, 28, 255, 0x80] {
                let mut d = font.clone();
                d[i] = v;
                if let Some(c) = parse(&d) {
                    let mut r = Rec(Vec::new());
                    if outline(&d, &c, 0, &mut r) {
                        assert_eq!(r.0.last().map(String::as_str), Some("Z"));
                    }
                }
            }
        }
    }

    #[test]
    fn recursion_and_stack_limits() {
        // A local subroutine that calls itself forever.
        let mut l = Vec::new();
        num(-107, &mut l);
        l.push(10);
        let mut g = Vec::new();
        num(-107, &mut g);
        g.push(10);
        g.push(14);
        let font = build(g, l, vec![11]);
        let cff = parse(&font).unwrap();
        assert!(!outline(&font, &cff, 0, &mut Rec(Vec::new())));
        // 49 operands overflow the stack.
        let mut g = Vec::new();
        for _ in 0..49 {
            num(1, &mut g);
        }
        g.push(14);
        let font = build(g, vec![11], vec![11]);
        let cff = parse(&font).unwrap();
        assert!(!outline(&font, &cff, 0, &mut Rec(Vec::new())));
    }

    #[test]
    fn bias_rule() {
        assert_eq!(bias(0), 107);
        assert_eq!(bias(1239), 107);
        assert_eq!(bias(1240), 1131);
        assert_eq!(bias(33899), 1131);
        assert_eq!(bias(33900), 32768);
    }

    struct Null;
    impl OutlineSink for Null {
        fn move_to(&mut self, _: f32, _: f32) {}
        fn line_to(&mut self, _: f32, _: f32) {}
        fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
        fn cubic_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
        fn close(&mut self) {}
    }

    #[test]
    fn real_font_corruptions_never_panic() {
        let path = "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc";
        let Ok(data) = std::fs::read(path) else {
            println!("note: {path} not found, skipping CFF fuzz test");
            return;
        };
        let info = crate::font::parse(&data, 0).unwrap();
        let (tab, _) = info.cff_outlines.as_ref().unwrap();
        let full = tab.get(&data).to_vec();
        let cff = parse(&full).unwrap();
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n.max(1) as u64) as usize
        };
        let glyphs = [9544u16, 34, 72, 1461, 23015, 0, 1, 100, 30000, 65534];
        // Truncations (most fail at parse; the outline must still be safe).
        let mut cut = 0usize;
        while cut < full.len() {
            if let Some(c) = parse(&full[..cut]) {
                for &g in &glyphs {
                    outline(&full[..cut], &c, g, &mut Null);
                }
            }
            cut = cut * 3 / 2 + 1 + rnd(64);
        }
        // Corrupt the header area (INDEX and DICT data).
        for _ in 0..300 {
            let mut d = full.clone();
            for _ in 0..1 + rnd(8) {
                let p = rnd(4096.min(d.len()));
                d[p] = rnd(256) as u8;
            }
            if let Some(c) = parse(&d) {
                for &g in &glyphs {
                    outline(&d, &c, g, &mut Null);
                }
            }
        }
        // Corrupt the charstrings and subroutines the sample glyphs use.
        let mut d = full.clone();
        for _ in 0..3000 {
            let g = glyphs[rnd(glyphs.len())];
            let Some(cs) = cff.charstrings.get(&full, g as u32) else { continue };
            let start = cs.as_ptr() as usize - full.as_ptr() as usize;
            if cs.is_empty() {
                continue;
            }
            let saved = d[start..start + cs.len()].to_vec();
            for _ in 0..1 + rnd(4) {
                d[start + rnd(cs.len())] = rnd(256) as u8;
            }
            let mut ok = 0;
            for &h in &glyphs {
                ok += outline(&d, &cff, h, &mut Null) as u32;
            }
            std::hint::black_box(ok);
            d[start..start + cs.len()].copy_from_slice(&saved);
        }
        // Corrupt global subroutine data.
        for _ in 0..500 {
            let mut d2 = full.clone();
            let i = rnd(cff.gsubrs.count as usize) as u32;
            if let Some(s) = cff.gsubrs.get(&full, i)
                && !s.is_empty()
            {
                let start = s.as_ptr() as usize - full.as_ptr() as usize;
                d2[start + rnd(s.len())] = rnd(256) as u8;
            }
            for &g in &glyphs {
                outline(&d2, &cff, g, &mut Null);
            }
        }
    }
}
