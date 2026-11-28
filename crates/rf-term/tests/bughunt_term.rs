//! Bug hunt: fuzz tests and small repros for the terminal emulator.
//! Tests marked `#[ignore = "bug: ..."]` fail because of a real bug.

use rf_term::selection::{self, Mode, Point, Selection};
use rf_term::{Terminal, flags};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
}

const TEXTS: &[&str] = &[
    "a",
    "hello world ",
    "\u{0301}",
    "e\u{0301}\u{0302}",
    "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
    "\u{1F1E9}\u{1F1EA}",
    "\u{4E2D}\u{6587}",
    "\u{FE0F}",
    "#\u{FE0F}\u{20E3}",
    "\u{05D0}\u{05D1}",
    "\u{0627}\u{0644}",
    "\u{200D}",
    "\u{200B}",
    "\t",
    "\r",
    "\n",
    "\r\n",
    "\u{8}",
    "\u{0}",
    "\u{2028}",
    "https://example.com/a(b). ",
    "\u{10EEEE}\u{0305}\u{0305}",
    "\u{1F600}",
    "\u{270C}\u{FE0F}",
    "\u{1F44D}\u{1F3FD}",
    "x\u{200D}y",
    "\u{E0001}",
    "\u{FFFD}",
];
const FINALS: &[u8] = b"@ABCDEFGHIJKLMPSTXZ`abcdefghlmnrstuq";
const NUMS: &[u32] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 20, 25, 47, 79, 80, 81, 132, 255, 1000, 1004, 1006, 1047, 1048, 1049, 2004, 2026, 9999, 65535, 65536, 99999999];

fn chunk(r: &mut Rng) -> Vec<u8> {
    match r.below(12) {
        0..=3 => r.pick(TEXTS).as_bytes().to_vec(),
        4..=7 => {
            // CSI
            let mut s = b"\x1b[".to_vec();
            if r.below(4) == 0 {
                s.push(*r.pick(b"?><=!"));
            }
            let n = r.below(4);
            for i in 0..n {
                if i > 0 {
                    s.push(if r.below(8) == 0 { b':' } else { b';' });
                }
                if r.below(6) != 0 {
                    s.extend(r.pick(NUMS).to_string().bytes());
                }
            }
            if r.below(8) == 0 {
                s.push(*r.pick(b" $!\"'"));
            }
            s.push(*r.pick(FINALS));
            s
        }
        8 => {
            // ESC
            let mut s = b"\x1b".to_vec();
            if r.below(3) == 0 {
                s.push(*r.pick(b"()#"));
            }
            s.push(*r.pick(b"78DEHMc=>0B8"));
            s
        }
        9 => {
            // OSC, maybe without an end
            let mut s = b"\x1b]".to_vec();
            s.extend(r.pick(&["0", "2", "8", "52", "1337", "10", "11", "133", "4"]).bytes());
            s.push(b';');
            s.extend(r.pick(&["", "id=x", "c", "File=inline=1:", "?", "title;more"]).bytes());
            s.push(b';');
            s.extend(r.pick(&["", "https://x.y/z", "aGVsbG8=", "?", "\u{1F600}"]).bytes());
            match r.below(4) {
                0 => s.push(7),
                1 => s.extend(b"\x1b\\"),
                2 => s.push(0x18),
                _ => {}
            }
            s
        }
        10 => {
            // DCS / APC
            let mut s = if r.below(2) == 0 { b"\x1bP".to_vec() } else { b"\x1b_G".to_vec() };
            s.extend(
                r.pick(&[
                    "$qm",
                    "$q\"p",
                    "0;1;0q\"1;1;10;10#0;2;0;0;0#0~~@@vv-~~",
                    "q!99999~-!255-",
                    "a=T,f=24,s=1,v=1;AAAA",
                    "a=p,i=1,c=99999,r=99999",
                    "a=d,d=A",
                    "i=1,U=1,c=2,r=2",
                ])
                .bytes(),
            );
            if r.below(3) != 0 {
                s.extend(b"\x1b\\");
            }
            s
        }
        _ => (0..r.below(6)).map(|_| r.next() as u8).collect(),
    }
}

fn check(t: &Terminal, what: &str) {
    let s = &t.screen;
    let (cols, rows) = (s.cols(), s.rows());
    let (x, y) = s.cursor();
    assert!(x < cols && y < rows, "{what}: cursor ({x},{y}) outside {cols}x{rows}");
    for y in 0..rows {
        let row = s.line(y);
        assert_eq!(row.cells.len(), cols, "{what}: row {y} has a wrong length");
        let _ = row.text(0, cols, true);
        let _ = s.view_line(y).text(0, usize::MAX, false);
        for (x, c) in row.cells.iter().enumerate() {
            if c.attr.has(flags::WIDE) {
                assert!(x + 1 < cols && row.cells[x + 1].attr.has(flags::SPACER), "{what}: wide cell without a spacer at ({x},{y})");
            }
            if c.attr.has(flags::SPACER) {
                assert!(x > 0 && row.cells[x - 1].attr.has(flags::WIDE), "{what}: spacer without a wide cell at ({x},{y})");
            }
            let _ = s.cell_link(c);
            let _ = s.extra(&c.attr);
        }
    }
    let _ = s.view_cursor();
    let _ = s.placeholder_placements();
}

fn select(t: &Terminal, r: &mut Rng) {
    let s = &t.screen;
    let first = s.line_number(0);
    let p = |r: &mut Rng| Point { line: first + r.below(s.rows() + 2) as u64, col: r.below(s.cols() + 2) };
    let mode = *r.pick(&[Mode::Cells, Mode::Words, Mode::Lines, Mode::Block]);
    let a = p(r);
    let mut sel = Selection::start(s, a, mode, selection::WORD_CHARS);
    let b = p(r);
    sel.extend(s, b, selection::WORD_CHARS);
    let _ = sel.text(s);
    for y in 0..s.rows() {
        let _ = sel.cols_on(s.line_number(y), s.cols());
    }
    let _ = selection::url_at(s, a);
}

fn run(seed: u64, steps: usize, guard: bool) {
    let mut r = Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
    let sizes = [1usize, 2, 3, 5, 10, 80];
    let mut t = Terminal::new(*r.pick(&sizes), *r.pick(&sizes), *r.pick(&[0usize, 1, 5, 100]));
    for step in 0..steps {
        match r.below(20) {
            0 => {
                if guard {
                    // CAN ends any string and the open cluster: this keeps the
                    // fuzz away from the bug of `a_mark_after_a_resize_panics`
                    t.feed(b"\x18");
                }
                t.screen.resize(*r.pick(&[0usize, 1, 2, 3, 4, 7, 20, 81]), *r.pick(&[0usize, 1, 2, 3, 6, 24]));
            }
            1 => t.screen.scroll_view(r.below(21) as isize - 10),
            2 => select(&t, &mut r),
            _ => {
                let c = chunk(&mut r);
                // sequences may be split anywhere
                let cut = r.below(c.len() + 1);
                t.feed(&c[..cut]);
                t.feed(&c[cut..]);
            }
        }
        check(&t, &format!("seed {seed} step {step}"));
        let _ = t.screen.take_responses();
    }
}

fn fuzz(seeds: std::ops::Range<u64>, steps: usize, guard: bool) {
    let mut bad = Vec::new();
    for seed in seeds {
        if let Err(e) = std::panic::catch_unwind(|| run(seed, steps, guard)) {
            let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            bad.push((seed, msg));
        }
    }
    for (seed, msg) in bad.iter().take(40) {
        eprintln!("seed {seed}: {msg}");
    }
    assert!(bad.is_empty(), "{} seeds failed", bad.len());
}

/// The fuzz with the known bug (a mark after a resize) kept away.
#[test]
fn fuzz_terminal() {
    fuzz(0..3000, 400, true);
}

/// Bug: `Screen::resize` keeps `cluster_cell`, the cell that the next
/// combining mark, joiner or variation selector is added to. After the
/// grid got smaller that cell can be outside the grid. The next mark
/// then indexes outside the grid and panics (screen.rs `extend_cluster`:
/// `self.grid[y]`, or cell.rs `Row::extend_cluster`: `self.cells[x]`).
/// A window resize between a letter and its mark is all it takes.
#[test]
#[ignore = "bug: a combining mark after a resize panics"]
fn a_mark_after_a_resize_panics() {
    // the row is gone
    let mut t = Terminal::new(80, 24, 100);
    t.feed(b"\x1b[24;1He");
    t.screen.resize(80, 5);
    t.feed("\u{0301}".as_bytes());
    // the column is gone
    let mut t = Terminal::new(80, 24, 100);
    t.feed(b"\x1b[1;70He");
    t.screen.resize(10, 24);
    t.feed("\u{0301}".as_bytes());
}

/// The same bug found by the fuzz, without the guard.
#[test]
#[ignore = "bug: a combining mark after a resize panics"]
fn fuzz_terminal_with_resize_between_cluster_parts() {
    fuzz(0..600, 400, false);
}

/// Bug: the cursor position report (CSI 6 n) in origin mode computes
/// `y - self.top`. DECRC (ESC 8) restores a saved cursor row and the
/// saved origin mode without a look at the scroll region of now, so the
/// cursor can be above `top` with origin mode on. Debug builds panic
/// ("attempt to subtract with overflow"); release builds report a row
/// of about 2^64.
#[test]
#[ignore = "bug: cursor report underflows in origin mode after DECRC"]
fn cursor_report_in_origin_mode_after_restore() {
    let mut t = Terminal::new(80, 24, 0);
    // origin mode on, cursor saved at row 0, then a scroll region from row 5
    t.feed(b"\x1b[?6h\x1b7\x1b[5;10r\x1b8");
    let _ = t.screen.take_responses();
    t.feed(b"\x1b[6n");
    let answer = String::from_utf8(t.screen.take_responses()).unwrap();
    let row: u64 = answer.trim_start_matches("\x1b[").split(';').next().unwrap().parse().unwrap();
    assert!(row >= 1 && row <= 24, "reported row {row}");
}

/// Bug: the kitty graphics source rectangle (`x`, `w` keys, each up to
/// 2^32 - 1) is checked with `x + w > iw` in u32. The sum overflows:
/// debug builds panic ("attempt to add with overflow"); release builds
/// wrap, the check passes, and the placement keeps a source rectangle
/// far outside the image (screen/images.rs `kitty_place`).
#[test]
#[ignore = "bug: kitty source rectangle x + w overflows u32"]
fn kitty_source_rectangle_overflow() {
    let mut t = Terminal::new(80, 24, 0);
    // a 2x1 RGB image (6 bytes), shown with a source rectangle from x=1, 2^32-1 wide
    t.feed(b"\x1b_Ga=T,f=24,s=2,v=1,i=1,x=1,w=4294967295;AAAAAAAA\x1b\\");
    for p in t.screen.graphics().placements() {
        let [x, _, w, _] = p.src;
        assert!(x as u64 + w as u64 <= 2, "source rectangle x={x} w={w} of an image 2 wide");
    }
    // the same for y and h
    t.feed(b"\x1b_Ga=p,i=1,y=1,h=4294967295\x1b\\");
}
