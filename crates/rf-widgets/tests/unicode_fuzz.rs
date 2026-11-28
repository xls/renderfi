//! Random Unicode text through the code editor's document: typing, pastes,
//! caret moves, finds, edits and selections from outside with byte offsets
//! at any place (past the end, inside a character). Nothing may panic, and
//! every selection stays on character boundaries. The text has combining
//! marks, joined emoji and right to left text (`rf_util::Rng::unicode`).

use rf_util::Rng;
use rf_widgets::code::{Doc, EditKind, FindOptions, Mono, Sel, TextEdit};

fn run(seed: u64) {
    let mut r = Rng::new(seed);
    let mut d = Doc::new(&r.unicode(12));
    if r.one_in(2) {
        d.set_grammar(rf_syntax::grammar("rust"));
    }
    let mut m = Mono { advance: 8.0 };
    for step in 0..100 {
        // any byte offset: an app or a late answer of a language server gives such
        let any = |r: &mut Rng, d: &Doc| r.below(d.len() + 4);
        match r.below(20) {
            0..=3 => d.type_text(&r.unicode(2)),
            4 => d.paste(&r.unicode(5)),
            5 => d.backspace(r.one_in(3)),
            6 => d.delete_forward(r.one_in(3)),
            7 => {
                let (a, b) = (any(&mut r, &d), any(&mut r, &d));
                d.select(a, b);
            }
            8 => {
                let (a, b) = (any(&mut r, &d), any(&mut r, &d));
                d.add_sel(Sel::new(a, b));
            }
            9 => {
                let sels = (0..r.below(4)).map(|_| Sel::new(any(&mut r, &d), any(&mut r, &d))).collect();
                d.set_sels(sels, r.below(4));
            }
            10 => {
                let edits = (0..r.below(4)).map(|_| TextEdit::new(any(&mut r, &d), any(&mut r, &d), r.unicode(2))).collect();
                d.apply(edits, None, EditKind::Other);
            }
            11 => {
                let i = any(&mut r, &d);
                let _ = (d.matching_bracket(i), d.word_at(i), d.pos_utf16(i), d.pos(i), d.snap(i));
            }
            12 => {
                d.select_next_match();
                d.select_all_matches();
            }
            13 => {
                let q = r.unicode(2);
                let _ = d.find(&q, FindOptions { regex: r.one_in(2), case_sensitive: r.one_in(2), whole_word: r.one_in(4) });
                d.find_next(r.one_in(2));
                d.replace_next(&r.unicode(1));
            }
            14 => {
                let extend = r.one_in(2);
                d.move_carets(extend, |d, s| (d.word_left(s.head), None));
                d.move_carets(extend, |d, s| (d.right_of(s.head), None));
                d.move_carets(extend, |d, s| d.vertical(s, 1, &mut Mono { advance: 8.0 }));
            }
            15 => {
                d.toggle_comment();
                d.indent_lines(r.one_in(2));
                d.move_lines(r.one_in(2));
            }
            16 => {
                d.undo();
            }
            17 => {
                d.redo();
            }
            18 => d.add_caret_vertical(1, &mut m),
            _ => {
                let _ = (d.copy_text(), d.sel_positions());
            }
        }
        let t = d.text();
        for s in &d.sels {
            assert!(s.end() <= t.len() && t.is_char_boundary(s.anchor) && t.is_char_boundary(s.head), "seed {seed} step {step}: the selection ({}, {}) is not on characters of {t:?}", s.anchor, s.head);
        }
    }
}

#[test]
fn random_unicode_never_panics_the_code_document() {
    let failed: Vec<u64> = (1..=1500u64).filter(|&seed| std::panic::catch_unwind(|| run(seed)).is_err()).collect();
    assert!(failed.is_empty(), "{} seeds panic, the first: {:?}", failed.len(), &failed[..failed.len().min(5)]);
}
