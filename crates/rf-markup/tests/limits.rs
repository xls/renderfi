//! Hostile input: deep nesting, parse limits, and selectors that made the
//! matcher try every way to spread their parts over the ancestors.

mod common;

use common::Tree;
use rf_markup::{Combinator, MAX_DEPTH, ParseLimits, ParseOptions, Selector, parse_document, parse_selectors};

fn parse_document_with(src: &str, limits: &ParseLimits) -> Result<rf_markup::Document, Vec<rf_markup::Diagnostic>> {
    rf_markup::parse_document_limited(src, ParseOptions::default(), limits)
}
use rf_util::time::Instant;

fn nested(n: usize) -> String {
    format!("{}{}", "<box>".repeat(n), "</box>".repeat(n))
}

#[test]
fn nesting_has_a_hard_limit() {
    assert!(parse_document(&nested(MAX_DEPTH)).is_ok());
    let e = parse_document(&nested(MAX_DEPTH + 1)).unwrap_err();
    assert!(e.last().unwrap().message.contains("nested more than 256 deep"), "{e:?}");
    // a megabyte of open tags ends at the limit, not after a million nodes
    let t = Instant::now();
    let e = parse_document(&"<box>".repeat(200_000)).unwrap_err();
    assert!(e.iter().any(|d| d.message.contains("nested more than")));
    assert!(t.elapsed().as_millis() < 500, "the parse stops at the limit");
}

#[test]
fn limits_stop_the_parse() {
    let limits = ParseLimits { nodes: 10, depth: 4, style_bytes: 20 };
    assert!(parse_document_with("<box><text>a</text><text>b</text></box>", &limits).is_ok());
    let e = parse_document_with(&nested(5), &limits).unwrap_err();
    assert!(e[0].message.contains("nested more than 4 deep"), "{e:?}");
    let many = format!("<box>{}</box>", "<text>x</text>".repeat(1000));
    let e = parse_document_with(&many, &limits).unwrap_err();
    assert_eq!(e.len(), 1, "one error, then the parse ends: {e:?}");
    assert!(e[0].message.contains("more than 10 nodes"));
    let e = parse_document_with("<box><style>a { width: 1 }</style><style>b { width: 2 }</style></box>", &limits).unwrap_err();
    assert!(e[0].message.contains("more than 20 bytes of CSS"), "{e:?}");
    // a limit above the hard one does not lift it
    let e = parse_document_with(&nested(MAX_DEPTH + 1), &ParseLimits { depth: 100_000, ..ParseLimits::default() }).unwrap_err();
    assert!(e[0].message.contains("nested more than 256 deep"));
    // the limit is reported even after 50 other errors
    let bad = format!("{}{}", "<box bad=x/>".repeat(60), "<text/>".repeat(20));
    let e = parse_document_with(&bad, &limits).unwrap_err();
    assert!(e.last().unwrap().message.contains("more than 10 nodes"), "{:?}", e.last());
}

/// The matcher as it was: every ancestor is tried at every descendant
/// combinator. Slow, but plainly right.
fn slow_match(sel: &Selector, idx: usize, tree: &Tree, el: usize) -> bool {
    let one = Selector { parts: vec![sel.parts[idx].clone()], combinators: vec![], specificity: (0, 0, 0) };
    if !rf_markup::matches(&one, tree.el(el)) {
        return false;
    }
    if idx == 0 {
        return true;
    }
    let parent = tree.nodes[el].parent;
    match sel.combinators[idx - 1] {
        Combinator::Child => parent.is_some_and(|p| slow_match(sel, idx - 1, tree, p)),
        Combinator::Descendant => {
            let mut cur = parent;
            while let Some(a) = cur {
                if slow_match(sel, idx - 1, tree, a) {
                    return true;
                }
                cur = tree.nodes[a].parent;
            }
            false
        }
        // (the test makes selectors with spaces and '>' only)
        Combinator::NextSibling | Combinator::SubsequentSibling => false,
    }
}

/// A small random number source (xorshift), so the test is the same every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

#[test]
fn fast_matching_agrees_with_full_backtracking() {
    let mut rng = Rng(0x9E3779B97F4A7C15);
    let tags = ["a", "b", "c"];
    let classes = ["", "x", "y", "x y"];
    for _ in 0..300 {
        // a random tree: mostly chains, so descendant selectors have room
        let mut tree = Tree::new();
        let root = tree.add(None, tags[rng.next(3)], None, classes[rng.next(4)]);
        let mut all = vec![root];
        for _ in 0..rng.next(14) + 2 {
            let parent = if rng.next(4) == 0 { all[rng.next(all.len())] } else { *all.last().unwrap() };
            all.push(tree.add(Some(parent), tags[rng.next(3)], None, classes[rng.next(4)]));
        }
        for _ in 0..20 {
            let mut text = String::new();
            for i in 0..rng.next(5) + 1 {
                if i > 0 {
                    text.push_str(if rng.next(3) == 0 { " > " } else { " " });
                }
                text.push_str(match rng.next(6) {
                    0 => "*",
                    1 => ".x",
                    2 => ".y",
                    n => tags[n - 3],
                });
            }
            let sel = &parse_selectors(&text).unwrap()[0];
            for &el in &all {
                let want = slow_match(sel, sel.parts.len() - 1, &tree, el);
                assert_eq!(rf_markup::matches(sel, tree.el(el)), want, "selector '{text}' at node {el}");
            }
        }
    }
}

#[test]
fn long_descendant_selectors_are_fast() {
    // 60 nodes deep; the leftmost part never matches
    let mut tree = Tree::new();
    let mut last = tree.add(None, "box", None, "");
    for _ in 0..60 {
        last = tree.add(Some(last), "box", None, "");
    }
    let leaf = tree.add(Some(last), "text", None, "");
    let sel = &parse_selectors(&format!(".nope {} text", "box ".repeat(20))).unwrap()[0];
    let t = Instant::now();
    for _ in 0..1000 {
        assert!(!rf_markup::matches(sel, tree.el(leaf)));
    }
    assert!(t.elapsed().as_millis() < 500, "took {:?}: the matcher tries every spread again", t.elapsed());
    // and one that matches, with child combinators mixed in
    let sel = &parse_selectors("box > box box > box box text").unwrap()[0];
    assert!(rf_markup::matches(sel, tree.el(leaf)));
}
