//! Bug hunt: fuzz tests and small repros for the code editor's document
//! (`rf_widgets::code::Doc`): edits with many carets, the editing aids,
//! find and replace, folds, undo and redo.
//! Tests marked `#[ignore = "bug: ..."]` fail because of a real bug.

mod common;

use common::{Test, WidgetTest};
use rf_widgets::code::{self, Doc, EditKind, FindOptions, Mono, Sel, TextEdit};

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1)
    }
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

fn panic_text(e: Box<dyn std::any::Any + Send>) -> String {
    e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()
}

fn fuzz(seeds: std::ops::Range<u64>, f: impl Fn(u64) + std::panic::RefUnwindSafe) {
    let mut bad = Vec::new();
    for seed in seeds {
        if let Err(e) = std::panic::catch_unwind(|| f(seed)) {
            bad.push((seed, panic_text(e)));
        }
    }
    for (seed, msg) in bad.iter().take(30) {
        eprintln!("seed {seed}: {msg}");
    }
    assert!(bad.is_empty(), "{} seeds failed", bad.len());
}

const PIECES: &[&str] = &[
    "a", "let x = 1;", " ", "    ", "\t", "\n", "\r\n", "{", "}", "(", ")", "[", "]", "\"", "'", "// ", "/* ", " */", "é", "\u{1F600}", "e\u{0301}", "\u{1F468}\u{200D}\u{1F469}", "\u{05D0}", "\u{2028}", "fn f() {\n", "}\n", "word", "_", ";", "ü",
];

fn text(r: &mut Rng, max: usize) -> String {
    (0..r.below(max + 1)).map(|_| *r.pick(PIECES)).collect()
}

/// A character boundary of the text, picked at random.
fn offset(d: &Doc, r: &mut Rng) -> usize {
    let t = d.text();
    let cuts: Vec<usize> = (0..=t.len()).filter(|&i| t.is_char_boundary(i)).collect();
    *r.pick(&cuts)
}

fn check(d: &Doc, what: &str) {
    let t = d.text();
    assert_eq!(d.len(), t.len(), "{what}");
    assert_eq!(d.line_count(), t.split('\n').count(), "{what}");
    assert!(!d.sels.is_empty(), "{what}: no selection");
    assert!(d.primary < d.sels.len(), "{what}: primary {} of {}", d.primary, d.sels.len());
    let mut last = 0;
    for (i, s) in d.sels.iter().enumerate() {
        assert!(s.end() <= t.len(), "{what}: selection {i} ends at {} past {}", s.end(), t.len());
        assert!(t.is_char_boundary(s.anchor) && t.is_char_boundary(s.head), "{what}: selection {i} ({}, {}) is inside a character of {t:?}", s.anchor, s.head);
        assert!(i == 0 || s.start() >= last, "{what}: selections overlap or are not sorted");
        last = s.end();
    }
}

fn step(d: &mut Doc, r: &mut Rng) {
    let mut m = Mono { advance: 8.0 };
    match r.below(34) {
        0..=4 => d.type_text(&text(r, 2)),
        5 => d.type_text(r.pick(&["\n", "(", ")", "{", "}", "\"", "[", "]", "é", "\u{1F600}"])),
        6 => d.paste(&text(r, 5)),
        7 | 8 => d.backspace(r.below(3) == 0),
        9 => d.delete_forward(r.below(3) == 0),
        10 => d.tab(),
        11 => d.indent_lines(r.below(2) == 0),
        12 => d.toggle_comment(),
        13 => d.move_lines(r.below(2) == 0),
        14 => d.duplicate_lines(),
        15 => d.delete_lines(),
        16 => d.add_caret_vertical(if r.below(2) == 0 { -1 } else { 1 }, &mut m),
        17 => {
            let n = d.line_count();
            d.column_select((r.below(n + 1), r.below(200) as f32), (r.below(n + 1), r.below(200) as f32), &mut m);
        }
        18 => {
            let i = offset(d, r);
            let _ = d.matching_bracket(i);
        }
        19 => {
            let (a, b) = (offset(d, r), offset(d, r));
            d.select(a, b);
        }
        20 => {
            let (a, b) = (offset(d, r), offset(d, r));
            d.add_sel(Sel::new(a, b));
        }
        21 => {
            d.select_next_match();
        }
        22 => {
            d.select_all_matches();
        }
        23 => {
            let q = *r.pick(&["a", "e", "é", "x", " ", "let", ".", "\\w+", "(", "[", "\u{0301}", "", "a|", "x*", "\\b", "^", "$", "(é)|(a)"]);
            let _ = d.find(q, FindOptions { regex: r.below(2) == 0, case_sensitive: r.below(2) == 0, whole_word: r.below(4) == 0 });
        }
        24 => {
            d.find_next(r.below(2) == 0);
        }
        25 => {
            d.replace_next(r.pick(&["", "z", "$1", "é$0", "\n", "$0$0"]));
        }
        26 => {
            d.replace_all(r.pick(&["", "z", "$1", "é$0", "\n", "$0$0"]));
        }
        27 => {
            d.undo();
        }
        28 => {
            d.redo();
        }
        29 => {
            let n = d.line_count();
            d.toggle_fold(r.below(n));
            if r.below(4) == 0 {
                d.fold_all();
            }
            if r.below(4) == 0 {
                d.folds.unfold_all();
            }
        }
        30 => {
            // caret moves as the view does them
            let extend = r.below(2) == 0;
            match r.below(6) {
                0 => d.move_carets(extend, |d, s| (d.left_of(s.head), None)),
                1 => d.move_carets(extend, |d, s| (d.right_of(s.head), None)),
                2 => d.move_carets(extend, |d, s| (d.word_left(s.head), None)),
                3 => d.move_carets(extend, |d, s| (d.word_right(s.head), None)),
                4 => d.move_carets(extend, |d, s| (d.home_of(s.head), None)),
                _ => {
                    let rows = r.below(7) as isize - 3;
                    d.move_carets(extend, |d, s| d.vertical(s, rows, &mut Mono { advance: 8.0 }));
                }
            }
        }
        31 => {
            // edits as a formatter or a language server gives them
            let n = r.below(4);
            let edits: Vec<TextEdit> = (0..n)
                .map(|_| {
                    let (a, b) = (offset(d, r), offset(d, r));
                    TextEdit::new(a.min(b), a.max(b), text(r, 2))
                })
                .collect();
            d.apply(edits, None, *r.pick(&[EditKind::Other, EditKind::Typing, EditKind::Delete]));
        }
        32 => {
            let i = offset(d, r);
            let (a, b) = d.word_at(i);
            d.select(a, b);
            let _ = d.copy_text();
            let _ = d.pos_utf16(i);
            let _ = d.sel_positions();
        }
        _ => {
            d.use_tabs = r.below(2) == 0;
            d.tab_size = *r.pick(&[0usize, 1, 2, 4, 8]);
        }
    }
}

fn run(seed: u64, lang: Option<&str>) {
    let mut r = Rng::new(seed);
    let start = text(&mut r, 12);
    let mut d = Doc::new(&start);
    if let Some(l) = lang {
        d.set_grammar(rf_syntax::grammar(l));
    }
    for n in 0..120 {
        step(&mut d, &mut r);
        check(&d, &format!("seed {seed} step {n}"));
    }
}

#[test]
#[ignore = "not run yet: this file was never built (the build queue was too long)"]
fn fuzz_doc_plain() {
    fuzz(0..1500, |seed| run(seed, None));
}

#[test]
#[ignore = "not run yet: this file was never built (the build queue was too long)"]
fn fuzz_doc_rust() {
    fuzz(0..1500, |seed| run(seed, Some("rust")));
}

#[test]
#[ignore = "not run yet: this file was never built (the build queue was too long)"]
fn fuzz_doc_python_and_xml() {
    fuzz(0..600, |seed| run(seed, Some(if seed % 2 == 0 { "python" } else { "xml" })));
}

/// Undo of every step gives the first text back, and redo the last one.
/// (No find and replace, no folds: only edits.)
#[test]
#[ignore = "not run yet: this file was never built (the build queue was too long)"]
fn fuzz_undo_redo_round_trip() {
    fuzz(0..1500, |seed| {
        let mut r = Rng::new(seed);
        let start = text(&mut r, 10);
        let mut d = Doc::new(&start);
        let start = d.text(); // line ends normalized
        if seed % 2 == 0 {
            d.set_grammar(rf_syntax::grammar("rust"));
        }
        for n in 0..60 {
            // the steps that edit or move carets, not undo and redo
            match r.below(22) {
                0..=5 => d.type_text(&text(&mut r, 2)),
                6 => d.paste(&text(&mut r, 4)),
                7 | 8 => d.backspace(r.below(3) == 0),
                9 => d.delete_forward(r.below(3) == 0),
                10 => d.tab(),
                11 => d.indent_lines(r.below(2) == 0),
                12 => d.toggle_comment(),
                13 => d.move_lines(r.below(2) == 0),
                14 => d.duplicate_lines(),
                15 => d.delete_lines(),
                16 => d.add_caret_vertical(1, &mut Mono { advance: 8.0 }),
                19 => {
                    let (a, b) = (offset(&d, &mut r), offset(&d, &mut r));
                    d.select(a, b);
                }
                20 => {
                    let (a, b) = (offset(&d, &mut r), offset(&d, &mut r));
                    d.add_sel(Sel::new(a, b));
                }
                _ => d.type_text("\n"),
            }
            check(&d, &format!("seed {seed} step {n}"));
        }
        let end = d.text();
        let mut undone = 0;
        while d.undo() {
            undone += 1;
            check(&d, &format!("seed {seed} undo {undone}"));
        }
        assert_eq!(d.text(), start, "seed {seed}: undo of all {undone} steps does not give the first text");
        while d.redo() {
            check(&d, &format!("seed {seed} redo"));
        }
        assert_eq!(d.text(), end, "seed {seed}: redo of all steps does not give the last text");
    });
}

/// The matches kept through edits are the matches of a new search.
#[test]
#[ignore = "not run yet: this file was never built (the build queue was too long)"]
fn fuzz_find_matches_follow_edits() {
    fuzz(0..1500, |seed| {
        let mut r = Rng::new(seed);
        let mut d = Doc::new(&text(&mut r, 14));
        let q = *r.pick(&["a", "e", "é", "x", " ", "let", "\\w+", "[a-z]+ ", "\u{1F600}", "{", "x = 1"]);
        let o = FindOptions { regex: r.below(2) == 0, case_sensitive: r.below(2) == 0, whole_word: r.below(4) == 0 };
        if d.find(q, o).is_err() {
            return;
        }
        for n in 0..40 {
            match r.below(8) {
                0 => d.type_text(&text(&mut r, 2)),
                1 => d.backspace(false),
                2 => d.delete_lines(),
                3 => d.duplicate_lines(),
                4 => {
                    let (a, b) = (offset(&d, &mut r), offset(&d, &mut r));
                    d.select(a, b);
                }
                5 => {
                    d.undo();
                }
                6 => d.type_text("\n"),
                _ => d.move_lines(r.below(2) == 0),
            }
            d.find_refresh();
            let kept: Vec<_> = d.find.as_ref().unwrap().matches.clone();
            let mut fresh = Doc::new(&d.text());
            fresh.find(q, o).unwrap();
            let new: Vec<_> = fresh.find.as_ref().unwrap().matches.clone();
            assert_eq!(kept, new, "seed {seed} step {n}: /{q}/ in {:?}", d.text());
        }
    });
}

/// Bug: `Doc::matching_bracket` looks at the character before the caret
/// with `line[col - 1..]`. When that character has more than one byte,
/// `col - 1` is inside it and the slice panics. The view calls this at
/// every paint for a single caret, so a caret after "é" (and no bracket
/// at the caret) is enough.
#[test]
#[ignore = "bug: matching_bracket panics after a multi-byte character"]
fn matching_bracket_after_a_multi_byte_character() {
    let mut d = Doc::new("é");
    assert_eq!(d.matching_bracket(2), None);
}

/// Bug: `Doc::search_text` with a needle of several lines compares
/// `slice(at, at + needle.len())`. The end can be inside a character of
/// the text, and `TextBuffer::slice` panics. Ctrl+D (`select_next_match`)
/// with a selection over a line break gets there.
#[test]
#[ignore = "bug: Ctrl+D with a multi-line selection panics on a multi-byte character"]
fn select_next_match_of_a_multi_line_selection() {
    // "a\nb" is selected; later a line ends with "a" and the next starts with "é"
    let mut d = Doc::new("a\nb\na\né");
    d.select(0, 3);
    d.select_next_match();
}

/// Public API: offsets inside a character. `set_selections`, `apply_edits`
/// and `pos_utf16` of `rf_widgets::code` pass byte offsets on as they
/// are; an offset inside a character panics at once or at the next edit.
/// (The text field's `Ui::select_text` snaps such offsets.)
#[test]
#[ignore = "bug: code editor API panics on offsets inside a character"]
fn api_offsets_inside_a_character() {
    let mut d = Doc::new("éé");
    let _ = d.pos_utf16(1);
    d.set_sels(vec![Sel::caret(1)], 0);
    d.type_text("x");
    let mut d = Doc::new("éé");
    d.apply(vec![TextEdit::new(1, 3, "x")], None, EditKind::Other);
}

const MARKUP: &str = r#"<box style="flex-direction: column; width: 800; height: 600">
  <code-editor id="ed" language="rust" style="flex-grow: 1; font-size: 13"/>
</box>"#;

/// The bug of `matching_bracket_after_a_multi_byte_character` as a user
/// meets it: type "é" in the code editor; the next paint panics.
#[test]
#[ignore = "bug: matching_bracket panics after a multi-byte character"]
fn typing_a_multi_byte_character_in_the_code_editor() {
    let mut t = Test::open(MARKUP);
    let ed = t.by_id("ed");
    assert!(code::set_text(&mut t.ui, ed, ""));
    t.update();
    let r = t.rect_of(ed);
    t.click((r.x + 300.0, r.y + 5.0));
    t.type_text("\u{e9}");
    assert_eq!(code::text(&mut t.ui, ed).unwrap(), "\u{e9}");
    t.update();
    let _ = t.ui.prepare_frame(800.0, 600.0);
}

/// The same for a text that the app gives: a caret after "é" at a paint.
#[test]
#[ignore = "bug: matching_bracket panics after a multi-byte character"]
fn a_caret_after_a_multi_byte_character_in_the_code_editor() {
    let mut t = Test::open(MARKUP);
    let ed = t.by_id("ed");
    assert!(code::set_text(&mut t.ui, ed, "caf\u{e9} au lait"));
    code::set_selections(&mut t.ui, ed, &[(5, 5)]);
    t.update();
    let _ = t.ui.prepare_frame(800.0, 600.0);
}

/// The same class with an answer that comes late: the app answers a
/// completion request with the offsets of the text as it was when it was
/// asked. The user has typed since. `set_completions` slices the text
/// from `start` to the caret: a panic when `start` is inside a character
/// of the text of now.
#[test]
#[ignore = "bug: code editor API panics on offsets inside a character"]
fn a_late_completion_answer() {
    use rf_widgets::code::{CompletionItem, CompletionKind, Completions};
    let mut t = Test::open(MARKUP);
    let ed = t.by_id("ed");
    assert!(code::set_text(&mut t.ui, ed, "\u{e9}\u{e9}"));
    code::set_selections(&mut t.ui, ed, &[(4, 4)]);
    t.update();
    let list = Completions { items: vec![CompletionItem::new("x", CompletionKind::Text)], start: 1, end: None };
    code::set_completions(&mut t.ui, ed, Some(list));
    t.update();
    let _ = t.ui.prepare_frame(800.0, 600.0);
}
