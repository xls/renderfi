//! The web's selectors: `+`, `~`, `:not()`, `:is()`, `:where()`, `:has()`,
//! `:nth-child()` and friends, attribute operators.

mod common;

use common::Tree;
use rf_markup::{Reach, StyleIndex, Vars, parse_selectors, parse_stylesheet, state};

/// ```text
/// list
///   item.a  item.b#two  note  item.c[lang=en-US]  item.d
/// side (no children)
/// ```
fn tree() -> (Tree, Vec<usize>) {
    let mut t = Tree::new();
    let list = t.add(None, "list", None, "");
    let a = t.add(Some(list), "item", None, "a");
    let b = t.add(Some(list), "item", Some("two"), "b");
    let note = t.add(Some(list), "note", None, "");
    let c = t.add(Some(list), "item", None, "c");
    let d = t.add(Some(list), "item", None, "d");
    let side = t.add(None, "side", None, "");
    t.set_attr(c, "lang", "en-US");
    t.set_attr(c, "title", "Hello big World");
    (t, vec![list, a, b, note, c, d, side])
}

/// The names of the nodes `selector` matches, in tree order.
fn hits(t: &Tree, nodes: &[usize], selector: &str) -> String {
    let sels = parse_selectors(selector).unwrap_or_else(|e| panic!("{selector}: {e}"));
    let name = |i: usize| {
        let n = &t.nodes[i];
        n.classes.first().cloned().unwrap_or_else(|| n.tag.clone())
    };
    nodes.iter().filter(|&&i| sels.iter().any(|s| rf_markup::matches(s, t.el(i)))).map(|&i| name(i)).collect::<Vec<_>>().join(" ")
}

#[test]
fn sibling_combinators() {
    let (t, n) = tree();
    assert_eq!(hits(&t, &n, ".a + item"), "b");
    assert_eq!(hits(&t, &n, ".a + note"), "");
    assert_eq!(hits(&t, &n, ".a ~ item"), "b c d");
    assert_eq!(hits(&t, &n, "note ~ *"), "c d");
    assert_eq!(hits(&t, &n, "list > .b + note + .c"), "c");
    assert_eq!(hits(&t, &n, ".a+.b~.d"), "d");
    assert_eq!(hits(&t, &n, "list + side"), "side");
}

#[test]
fn not_is_where() {
    let (t, n) = tree();
    assert_eq!(hits(&t, &n, "item:not(.a)"), "b c d");
    assert_eq!(hits(&t, &n, "item:not(.a, .b)"), "c d");
    assert_eq!(hits(&t, &n, ":is(.a, .c, side)"), "a c side");
    assert_eq!(hits(&t, &n, "list :where(note, #two)"), "b note");
    assert_eq!(hits(&t, &n, "item:not(note + item)"), "a b d");
    assert_eq!(hits(&t, &n, ":is(list > .a) + item"), "b");
    assert_eq!(hits(&t, &n, "item:not(:is(.a, .b)):not(.d)"), "c");
}

#[test]
fn has() {
    let (t, n) = tree();
    assert_eq!(hits(&t, &n, ":has(.c)"), "list");
    assert_eq!(hits(&t, &n, ":has(> note)"), "list");
    assert_eq!(hits(&t, &n, "item:has(+ note)"), "b");
    assert_eq!(hits(&t, &n, "item:has(~ note)"), "a b");
    assert_eq!(hits(&t, &n, "list:has(.a + .b, .nothing)"), "list");
    assert_eq!(hits(&t, &n, "list:has(> .b + note ~ .d)"), "list");
    assert_eq!(hits(&t, &n, "list:has(side)"), "");
    assert_eq!(hits(&t, &n, ":not(:has(*))"), "a b note c d side");
    // deeper: a child of an item
    let (mut t, mut n) = tree();
    let deep = t.add(Some(n[4]), "leaf", None, "leaf");
    n.push(deep);
    assert_eq!(hits(&t, &n, ":has(.leaf)"), "list c");
    assert_eq!(hits(&t, &n, ":has(> .leaf)"), "c");
    assert_eq!(hits(&t, &n, "list:has(item .leaf)"), "list");
}

#[test]
fn structure() {
    let (t, n) = tree();
    assert_eq!(hits(&t, &n, "list > :nth-child(2)"), "b");
    assert_eq!(hits(&t, &n, "list > :nth-child(odd)"), "a note d");
    assert_eq!(hits(&t, &n, "list > :nth-child(even)"), "b c");
    assert_eq!(hits(&t, &n, "list > :nth-child(2n + 1)"), "a note d");
    assert_eq!(hits(&t, &n, "list > :nth-child(-n+2)"), "a b");
    assert_eq!(hits(&t, &n, "list > :nth-child(n+4)"), "c d");
    assert_eq!(hits(&t, &n, "list > :nth-last-child(1)"), "d");
    assert_eq!(hits(&t, &n, "list > :nth-last-child(2n)"), "b c");
    assert_eq!(hits(&t, &n, "item:nth-of-type(3)"), "c");
    assert_eq!(hits(&t, &n, "item:nth-last-of-type(1)"), "d");
    assert_eq!(hits(&t, &n, "list > :nth-child(2 of item:not(.a))"), "c");
    assert_eq!(hits(&t, &n, "list > :nth-last-child(1 of .a, .b)"), "b");
    assert_eq!(hits(&t, &n, "list > :first-of-type"), "a note");
    assert_eq!(hits(&t, &n, "list > :last-of-type"), "note d");
    assert_eq!(hits(&t, &n, ":only-of-type"), "list note side");
    assert_eq!(hits(&t, &n, ":only-child"), "");
    assert_eq!(hits(&t, &n, ":empty"), "a b note c d side");
    assert_eq!(hits(&t, &n, ":root"), "list side");
}

#[test]
fn attribute_operators() {
    let (t, n) = tree();
    assert_eq!(hits(&t, &n, "[lang^=en]"), "c");
    assert_eq!(hits(&t, &n, "[lang$=US]"), "c");
    assert_eq!(hits(&t, &n, "[lang$=us]"), "");
    assert_eq!(hits(&t, &n, "[lang$=us i]"), "c");
    assert_eq!(hits(&t, &n, "[lang*='n-U']"), "c");
    assert_eq!(hits(&t, &n, "[lang|=en]"), "c");
    assert_eq!(hits(&t, &n, "[lang|=e]"), "");
    assert_eq!(hits(&t, &n, "[title~=big]"), "c");
    assert_eq!(hits(&t, &n, "[title~=bi]"), "");
    assert_eq!(hits(&t, &n, "[title~=BIG i]"), "c");
    assert_eq!(hits(&t, &n, "[lang=EN-us I]"), "c");
    assert_eq!(hits(&t, &n, "[lang=en-US s]"), "c");
    assert_eq!(hits(&t, &n, "[lang^='']"), "");
    assert_eq!(hits(&t, &n, "[class~=b]"), "b");
}

#[test]
fn states() {
    let (mut t, n) = tree();
    t.nodes[n[1]].state = state::FOCUS_WITHIN | state::DISABLED;
    t.nodes[n[2]].state = state::FOCUS_VISIBLE | state::PLACEHOLDER_SHOWN;
    assert_eq!(hits(&t, &n, ":focus-within"), "a");
    assert_eq!(hits(&t, &n, ":focus-visible"), "b");
    assert_eq!(hits(&t, &n, ":placeholder-shown"), "b");
    assert_eq!(hits(&t, &n, "item:enabled"), "b c d");
    assert_eq!(hits(&t, &n, "item:disabled + item"), "b");
}

#[test]
fn specificity() {
    let spec = |s: &str| parse_selectors(s).unwrap()[0].specificity;
    assert_eq!(spec(":where(#a .b) c"), (0, 0, 1));
    assert_eq!(spec(":is(#a, .b) c"), (1, 0, 1));
    assert_eq!(spec("c:not(.a, .b.c)"), (0, 2, 1));
    assert_eq!(spec("c:has(> #x .y)"), (1, 1, 1));
    assert_eq!(spec(":nth-child(2)"), (0, 1, 0));
    assert_eq!(spec(":nth-child(2 of .a#b)"), (1, 2, 0));
    assert_eq!(spec("a + b ~ c"), (0, 0, 3));
    assert_eq!(spec("[a^=b i]:empty"), (0, 2, 0));
}

#[test]
fn printing_round_trips() {
    for s in [
        "a + b ~ c > d e",
        ":not(.a, b > c)",
        ":is(.a, #b):where(c)",
        "a:has(> b, + c, ~ d, e f)",
        ":nth-child(2n+1)",
        ":nth-last-child(0n+3 of .a, .b)",
        ":nth-of-type(-1n+2):nth-last-of-type(2n+0)",
        "[a^=\"b\"][c$=\"d\" i][e*=\"f\"][g~=\"h\"][i|=\"j\"][k=\"l\" i]",
        ":focus-within:focus-visible:placeholder-shown:enabled:only-child:first-of-type:last-of-type:only-of-type:empty",
    ] {
        let parsed = parse_selectors(s).unwrap_or_else(|e| panic!("{s}: {e}"));
        let text = parsed[0].to_string();
        assert_eq!(text, s);
        assert_eq!(parse_selectors(&text).unwrap(), parsed, "{s}");
    }
    assert_eq!(parse_selectors(":nth-child(odd)").unwrap()[0].to_string(), ":nth-child(2n+1)");
}

#[test]
fn errors() {
    let err = |s: &str| parse_selectors(s).unwrap_err().message;
    assert_eq!(err(":not(.a"), "unclosed '(' of :not(; add ')'");
    assert_eq!(err(":is()"), "expected a selector, found nothing");
    assert_eq!(err(":not(> a)"), "a selector cannot start with '>'");
    assert_eq!(err(":nth-child(x)"), "':nth-child(x)' is not understood; write a number, odd, even or a form like 2n+1");
    assert_eq!(err(":nth-child(2n+)"), "':nth-child(2n+)' is not understood; write a number, odd, even or a form like 2n+1");
    assert_eq!(err(":nth-of-type(2 of .a)"), ":nth-of-type() takes no 'of' selector");
    assert_eq!(err(":is(:host)"), ":host and ::part() cannot be used inside :is()");
    assert_eq!(err("[a^b]"), "expected '=' after '^' in the attribute selector");
    assert_eq!(err("[a=b x]"), "expected ']' to close the attribute selector (or the flag 'i' or 's')");
    assert_eq!(err("a + "), "expected a selector after the combinator");
    assert!(err(":lang(en)").starts_with("the pseudo-class ':lang()' is not supported"));
}

#[test]
fn the_index_knows_how_far_selectors_reach() {
    let reach = |css: &str| StyleIndex::new(&[parse_stylesheet(css).unwrap()]).reach();
    assert_eq!(reach(".a .b > c:hover:first-child:not(.d):is(e, f) { x: 1 }"), Reach::default());
    assert_eq!(reach(".a + .b { x: 1 }"), Reach { siblings: true, ..Reach::default() });
    assert_eq!(reach(":not(.a ~ .b) { x: 1 }"), Reach { siblings: true, ..Reach::default() });
    assert_eq!(reach(":nth-child(2) { x: 1 }"), Reach::default());
    assert_eq!(reach(":nth-child(2 of .a) { x: 1 }"), Reach { nth_of: true, ..Reach::default() });
    assert_eq!(reach("a:has(b) { x: 1 }"), Reach { has: true, ..Reach::default() });
    assert_eq!(reach("a:has(+ b) { x: 1 }"), Reach { has: true, has_siblings: true, ..Reach::default() });
    assert_eq!(reach("a:has(b ~ c) { x: 1 }"), Reach { has: true, has_siblings: true, siblings: true, ..Reach::default() });
    assert_eq!(reach("input:placeholder-shown { x: 1 }"), Reach { placeholder: true, ..Reach::default() });
}

#[test]
fn state_changes_reach_through_the_new_selectors() {
    let (t, n) = tree();
    let ix = |css: &str| StyleIndex::new(&[parse_stylesheet(css).unwrap()]);
    // a state inside :has(): the node below reacts, the node with :has() is the subject
    let i = ix("list:has(.c:hover) { x: 1 }");
    assert!(i.reacts_to_state(t.el(n[4]), state::HOVER));
    assert!(!i.reacts_to_state(t.el(n[1]), state::HOVER));
    assert!(i.is_has_subject(t.el(n[0])));
    assert!(!i.is_has_subject(t.el(n[6])));
    // a state inside :not() and :is() is about the same element
    let i = ix(".a:not(:hover) { x: 1 } note:is(.x, :focus) { x: 1 }");
    assert!(i.reacts_to_state(t.el(n[1]), state::HOVER));
    assert!(!i.reacts_to_state(t.el(n[2]), state::HOVER));
    assert!(i.reacts_to_state(t.el(n[3]), state::FOCUS));
    // :enabled follows the disabled state
    assert!(ix("item:enabled { x: 1 }").reacts_to_state(t.el(n[1]), state::DISABLED));
    // a state left of a sibling combinator
    let i = ix(".a:hover + .b { x: 1 } .c:hover > .d { x: 1 }");
    assert!(i.is_sibling_state_source(t.el(n[1])));
    assert!(!i.is_sibling_state_source(t.el(n[4])));
}

#[test]
fn cascade_with_the_new_selectors() {
    let (t, n) = tree();
    let ix = StyleIndex::new(&[parse_stylesheet(
        "item { v: base } :where(list) item { v: where } item:nth-child(2n) { v: even } item:not(.zzz):has(+ note) { v: has }",
    )
    .unwrap()]);
    let v = |i: usize| ix.cascade(t.el(n[i]), (0.0, 0.0), &[], &Vars::new()).declarations[0].1.clone();
    assert_eq!(v(1), "where", "the later rule of the same specificity");
    assert_eq!(v(2), "has", "the most specific");
    assert_eq!(v(4), "even");
}
