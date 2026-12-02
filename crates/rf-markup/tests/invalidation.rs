//! Invalidation sets (what a change can restyle) and the ancestor filter.

mod common;

use common::Tree;
use rf_markup::{AncestorFilter, Change, Invalidation, Place, StyleIndex, Targets, parse_stylesheet, state};

fn index(css: &str) -> StyleIndex {
    StyleIndex::new(&[parse_stylesheet(css).unwrap()])
}

/// root > main.panel > (title.title, b1.btn[kind=primary], b2.btn)
fn tree() -> (Tree, [usize; 4]) {
    let mut t = Tree::new();
    let root = t.add(None, "window", Some("root"), "");
    let main = t.add(Some(root), "box", Some("main"), "panel");
    let title = t.add(Some(main), "text", None, "title");
    let b1 = t.add(Some(main), "button", None, "btn");
    t.set_attr(b1, "kind", "primary");
    (t, [root, main, title, b1])
}

fn inv(ix: &StyleIndex, t: &Tree, el: usize, change: Change) -> Invalidation {
    let mut out = Invalidation::default();
    ix.invalidation(t.el(el), change, &mut out);
    out
}

fn classes(t: &Option<Targets>) -> Vec<String> {
    let mut v: Vec<String> = t.as_ref().map(|t| t.classes.iter().cloned().collect()).unwrap_or_default();
    v.sort();
    v
}

#[test]
fn a_class_in_the_subject_restyles_the_element() {
    let (t, [_, main, ..]) = tree();
    let ix = index(".panel { color: red } .other .x { color: blue }");
    let i = inv(&ix, &t, main, Change::Class("panel"));
    assert_eq!(i, Invalidation { own: true, ..Invalidation::default() });
    // a class no rule uses restyles nothing
    assert!(inv(&ix, &t, main, Change::Class("nope")).is_empty());
}

#[test]
fn a_class_left_of_a_descendant_combinator_restyles_what_could_match_below() {
    let (t, [_, main, ..]) = tree();
    let ix = index(".panel .title { color: red } .panel .btn text { color: blue } .panel > .btn { padding: 1 }");
    let i = inv(&ix, &t, main, Change::Class("panel"));
    assert!(!i.own && !i.subtree);
    // the subjects: `.title` and `text` at any depth, `.btn` among the
    // children, and `svg` at any depth (`color` reaches the shapes of a
    // picture: `.title` may be one)
    let d = i.descendants.as_ref().unwrap();
    let mut tags: Vec<String> = d.tags.iter().cloned().collect();
    tags.sort();
    assert_eq!((classes(&i.descendants), tags, d.depth, d.any), (vec!["title".to_string()], vec!["svg".to_string(), "text".to_string()], u32::MAX, false));
    assert_eq!(classes(&i.children), vec!["btn".to_string()]);
    // `.btn` is in the middle of the second rule: below it, any `text`
    let i = inv(&ix, &t, main, Change::Class("btn"));
    assert!(i.descendants.as_ref().unwrap().tags.contains("text"));
    assert!(i.own, "`.panel > .btn` has it in the subject");
}

#[test]
fn child_combinators_limit_the_depth() {
    let (t, [_, main, ..]) = tree();
    let ix = index(".panel > box > .x { color: red }");
    let d = inv(&ix, &t, main, Change::Class("panel")).descendants.unwrap();
    assert_eq!((d.depth, d.classes.contains("x")), (2, true));
}

#[test]
fn ids_and_attributes() {
    let (t, [_, main, _, b1]) = tree();
    let ix = index("#main .title { color: red } [kind=primary] { color: blue } [open] text { color: green } box[kind] > * { padding: 1 }");
    assert_eq!(classes(&inv(&ix, &t, main, Change::Id("main")).descendants), vec!["title".to_string()]);
    assert!(inv(&ix, &t, b1, Change::Attr("kind")).own);
    assert!(inv(&ix, &t, main, Change::Attr("open")).descendants.unwrap().tags.contains("text"));
    // `*` in the subject: any child can match
    assert!(inv(&ix, &t, main, Change::Attr("kind")).children.unwrap().any);
    assert!(inv(&ix, &t, main, Change::Id("other")).is_empty());
}

#[test]
fn a_state_counts_only_where_the_rest_of_its_compound_matches() {
    let (t, [_, main, title, b1]) = tree();
    let ix = index(".btn:hover { color: red } .panel:active .title { color: blue } :focus > text { padding: 2 }");
    assert!(inv(&ix, &t, b1, Change::State(state::HOVER)).own);
    // the title has no `.btn`
    assert!(inv(&ix, &t, title, Change::State(state::HOVER)).is_empty());
    // another state
    assert!(inv(&ix, &t, b1, Change::State(state::CHECKED)).is_empty());
    let i = inv(&ix, &t, main, Change::State(state::ACTIVE));
    assert_eq!((i.own, classes(&i.descendants)), (false, vec!["title".to_string()]));
    // a compound that is only the state matches anything
    assert!(inv(&ix, &t, title, Change::State(state::FOCUS)).children.unwrap().tags.contains("text"));
    assert!(ix.reacts_to_state(t.el(b1), state::HOVER));
    assert!(!ix.reacts_to_state(t.el(title), state::HOVER));
}

#[test]
fn positions_restyle_the_children_that_became_first_or_last() {
    let (t, [_, main, ..]) = tree();
    assert!(inv(&index(".btn { color: red }"), &t, main, Change::Children).is_empty());
    let own = Invalidation { own: true, ..Invalidation::default() };
    // what a child at a place that changed restyles
    let at = |i: &Invalidation, place: Place, el: usize| -> Vec<Invalidation> { i.places.iter().flat_map(|p| p.iter()).filter(|r| r.place == place).flat_map(|r| r.fitting(t.el(el))).cloned().collect() };
    let (title, b1) = (main + 1, main + 2);
    let i = inv(&index(".btn:first-child { color: red }"), &t, main, Change::Children);
    assert_eq!(at(&i, Place::First, b1), vec![own.clone()], "the child itself");
    assert!(at(&i, Place::First, title).is_empty(), "a child without the class keeps its style");
    assert!(at(&i, Place::Last, b1).is_empty());
    let i = inv(&index(".title:last-child .btn { color: red } .btn:first-child { color: blue }"), &t, main, Change::Children);
    assert_eq!(at(&i, Place::First, b1), vec![own.clone()]);
    let last = at(&i, Place::Last, title);
    assert_eq!(last.len(), 1, "below a last child: the elements the rule reaches, not the subtree");
    assert_eq!((last[0].own, last[0].subtree, classes(&last[0].descendants)), (false, false, vec!["btn".to_string()]));
    // the compounds left of the place count: a child of another parent keeps its style
    let i = inv(&index(".other > .btn:first-child { color: red } .panel > .btn:last-child { color: red }"), &t, main, Change::Children);
    assert!(at(&i, Place::First, b1).is_empty(), "not below .other");
    assert_eq!(at(&i, Place::Last, b1), vec![own.clone()]);
    // `:nth-child()` counts from the start, `:nth-last-child()` from the end
    let i = inv(&index(".btn:nth-child(2n) { color: red } .title:nth-last-child(2) { color: red }"), &t, main, Change::Children);
    assert_eq!(at(&i, Place::FromStart, b1), vec![own.clone()]);
    assert!(at(&i, Place::FromStart, title).is_empty());
    assert_eq!(at(&i, Place::FromEnd, title), vec![own]);
}

#[test]
fn a_rule_for_before_restyles_the_element_and_its_generated_nodes() {
    let (t, [_, main, ..]) = tree();
    // the subject: the element, with its `::before`
    let i = inv(&index(".panel::before { content: 'x' }"), &t, main, Change::Class("panel"));
    assert_eq!(i, Invalidation { own: true, generated: true, ..Invalidation::default() });
    // above the subject: the elements below that can match, not the subtree
    let i = inv(&index(".open .btn::after { content: 'x' }"), &t, main, Change::Class("open"));
    assert_eq!((i.own, i.subtree, i.generated, classes(&i.descendants)), (false, false, true, vec!["btn".to_string()]));
    // a `:has()` left of it: the same at its subject
    let ix = index(".panel:has(.sheet) .btn::before { content: 'x' }");
    let at = &ix.has_rules()[0].at_subject;
    assert_eq!((at.subtree, at.generated, classes(&at.descendants)), (false, true, vec!["btn".to_string()]));
    // a hover on the element
    let i = inv(&index(".panel:hover::before { content: 'x' }"), &t, main, Change::State(state::HOVER));
    assert_eq!(i, Invalidation { own: true, generated: true, ..Invalidation::default() });
}

#[test]
fn what_is_not_followed_restyles_the_subtree() {
    let (t, [_, main, ..]) = tree();
    let i = inv(&index(".panel::part(thumb) { color: red }"), &t, main, Change::Class("panel"));
    assert!(i.subtree);
}

#[test]
fn merging_adds_what_each_restyles() {
    let mut a = Invalidation { own: true, ..Invalidation::default() };
    let mut t = Targets { depth: 1, ..Targets::default() };
    t.classes.insert("x".into());
    a.merge(&Invalidation { descendants: Some(t.clone()), ..Invalidation::default() });
    a.merge(&Invalidation { descendants: Some(Targets { any: true, depth: 3, ..Targets::default() }), generated: true, ..Invalidation::default() });
    let d = a.descendants.unwrap();
    assert!(a.own && a.generated && d.any && d.classes.is_empty() && d.depth == 3);
}

#[test]
fn targets_match_by_id_class_tag_or_attribute() {
    let (t, [_, main, title, b1]) = tree();
    let mut tg = Targets::default();
    tg.classes.insert("title".into());
    assert!(tg.matches(t.el(title)) && !tg.matches(t.el(b1)));
    let mut tg = Targets::default();
    tg.tags.insert("button".into());
    tg.ids.insert("main".into());
    assert!(tg.matches(t.el(b1)) && tg.matches(t.el(main)) && !tg.matches(t.el(title)));
    let mut tg = Targets::default();
    tg.attrs.insert("kind".into());
    assert!(tg.matches(t.el(b1)) && !tg.matches(t.el(title)));
}

// ---- the ancestor filter ------------------------------------------------------------

#[test]
fn the_filter_rejects_only_selectors_no_ancestor_can_match() {
    let (t, [root, main, title, _]) = tree();
    let ix = index(".panel .title { color: red } .side .title { color: blue } #root text { padding: 1 } window .title { margin: 1 } .title { width: 3 }");
    let mut f = AncestorFilter::new();
    f.push(t.el(root));
    f.push(t.el(main));
    assert_eq!(f.depth(), 2);
    let (mut with, mut without) = (Vec::new(), Vec::new());
    ix.matching_into(t.el(title), (800.0, 600.0), Some(&f), &mut with);
    ix.matching_into(t.el(title), (800.0, 600.0), None, &mut without);
    assert_eq!(with, without);
    assert_eq!(with.len(), 4, "all but `.side .title`");
    // with no ancestors pushed, only `.title` can be there
    f.clear();
    ix.matching_into(t.el(title), (800.0, 600.0), Some(&f), &mut with);
    assert_eq!(with.len(), 1);
    // an element whose classes are not listed: nothing is rejected below it
    let mut blind = Tree { expose_class_attr: false, ..Tree::new() };
    let r = blind.add(None, "window", None, "side");
    let x = blind.add(Some(r), "text", None, "title");
    f.push(blind.el(r));
    ix.matching_into(blind.el(x), (800.0, 600.0), Some(&f), &mut with);
    ix.matching_into(blind.el(x), (800.0, 600.0), None, &mut without);
    assert_eq!(with, without);
    f.pop();
    assert_eq!(f.depth(), 0);
}

/// Random trees and rules: matching with the filter finds what matching
/// without it finds.
#[test]
fn the_filter_never_changes_what_matches() {
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut below = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let names = ["a", "b", "c", "d", "e"];
    let tags = ["box", "text", "row"];
    for _ in 0..40 {
        let mut css = String::new();
        for _ in 0..60 {
            let part = |below: &mut dyn FnMut(usize) -> usize| match below(4) {
                0 => format!("#{}", names[below(5)]),
                1 => tags[below(3)].to_string(),
                _ => format!(".{}", names[below(5)]),
            };
            let sel = match below(3) {
                0 => format!("{} {}", part(&mut below), part(&mut below)),
                1 => format!("{} > {} {}", part(&mut below), part(&mut below), part(&mut below)),
                _ => part(&mut below),
            };
            css.push_str(&format!("{sel} {{ color: red }}\n"));
        }
        let ix = index(&css);
        let mut t = Tree::new();
        let mut parents = vec![None];
        for i in 0..60 {
            let parent = parents[below(parents.len())];
            let id = (below(6) == 0).then(|| names[below(5)]);
            let n = t.add(parent, tags[below(3)], id, &format!("{} {}", names[below(5)], names[below(5)]));
            parents.push(Some(n));
            let _ = i;
        }
        // walk down and compare at every element
        let mut f = AncestorFilter::new();
        fn walk(t: &Tree, ix: &StyleIndex, f: &mut AncestorFilter, n: usize) {
            let (mut with, mut without) = (Vec::new(), Vec::new());
            ix.matching_into(t.el(n), (800.0, 600.0), Some(f), &mut with);
            ix.matching_into(t.el(n), (800.0, 600.0), None, &mut without);
            assert_eq!(with, without);
            f.push(t.el(n));
            for &c in &t.nodes[n].children {
                walk(t, ix, f, c);
            }
            f.pop();
        }
        for &r in &t.roots.clone() {
            walk(&t, &ix, &mut f, r);
        }
        assert_eq!(f.depth(), 0);
    }
}

#[test]
fn has_rules_follow_the_combinators_and_the_rest_of_the_rule() {
    let (t, [_, main, title, _]) = tree();
    let ix = index("#hud:has(> .overlay:not(.hidden)) .crosshair { padding: 1 } .a:has(.deep) { padding: 2 }");
    let rule = |change| {
        let i = inv(&ix, &t, title, change);
        assert_eq!(i.has.len(), 1);
        &ix.has_rules()[i.has[0] as usize]
    };
    // `.overlay` in a `:has(> ...)`: the subject is the parent, and it
    // restyles the crosshairs below it, not itself or its whole subtree
    let h = rule(Change::Class("overlay"));
    assert_eq!((h.up, h.up_from_parent(), h.siblings, h.shallow), (1, 0, false, true));
    assert!(!h.at_subject.own && !h.at_subject.subtree);
    assert_eq!(classes(&h.at_subject.descendants), ["crosshair"]);
    // only an element with the class `overlay` can change what it says
    assert!(h.could_match("box", None, Some("big overlay")));
    assert!(!h.could_match("box", Some("overlay"), Some("toast")));
    assert!(!h.could_match("box", None, None));
    // (`.hidden` is in the same argument)
    assert_eq!(rule(Change::Class("hidden")), h);
    // a descendant combinator: any level up, the subject itself
    let h = rule(Change::Class("deep"));
    assert_eq!((h.up, h.up_from_parent(), h.shallow), (u32::MAX, u32::MAX, false));
    assert!(h.at_subject.own);
    assert!(h.could_match("text", None, Some("deep")) && !h.could_match("text", None, Some("overlay")));
    // a child list change does not name them: the engine asks each rule
    assert!(inv(&ix, &t, main, Change::Children).has.is_empty());
    assert_eq!(ix.has_rules().len(), 2);
}

#[test]
fn has_arguments_that_count_or_look_beside_fit_any_element() {
    let ix = index(".a:has(> .x:first-child) { color: red } .b:has(> .x + .y) { color: red } .c:has(~ button.z) { color: red } .d:has(> :is(.p, .q)) { color: red }");
    let fits: Vec<bool> = ix.has_rules().iter().map(|h| h.could_match("box", None, None)).collect();
    // a new first child, a node between `.x` and `.y`: they match nothing
    // and still change the result; `~` and the names do not care
    assert_eq!(fits, [true, true, false, true]);
    let z = &ix.has_rules()[2];
    assert!(z.siblings && z.shallow && z.up == 0);
    assert!(z.could_match("Button", None, Some("z")) && !z.could_match("box", None, Some("z")));
}

#[test]
fn an_attribute_in_a_has_argument_counts() {
    let ix = index(".a:has([data-box]) { color: red } .b:has(> .x[open]) { color: red }");
    let (data, open) = (&ix.has_rules()[0], &ix.has_rules()[1]);
    // what the attributes of the element are not known: it may fit
    assert!(data.could_match("box", None, None));
    // known: only an element with the attribute fits
    assert!(data.could_match_with("box", None, None, &|a| a == "data-box"));
    assert!(!data.could_match_with("box", None, Some("x"), &|_| false));
    assert!(open.could_match_with("box", None, Some("x"), &|a| a == "open"));
    assert!(!open.could_match_with("box", None, Some("x"), &|a| a == "data-box"));
    assert!(!open.could_match_with("box", None, Some("y"), &|a| a == "open"));
}

#[test]
fn a_child_list_change_reaches_the_siblings_after() {
    let (t, [_, main, ..]) = tree();
    let children = |css: &str| inv(&index(css), &t, main, Change::Children);
    // `+`: the one sibling after a new or a removed `.a`
    let i = children(".a + .btn { color: red } .x { color: blue }");
    let later = i.later.unwrap();
    assert_eq!(later.len(), 1);
    assert_eq!((later[0].next, later[0].reach, classes(&later[0].own), later[0].below.is_none()), (true, 1, vec!["btn".to_string()], true));
    let reach = |css: &str| children(css).later.unwrap().iter().map(|r| r.reach).max();
    assert_eq!(reach(".a + .b + .btn { color: red }"), Some(2));
    // `~`: every later sibling, and what the rest of the rule reaches below
    let i = children(".a ~ .b .c { color: red }");
    let later = i.later.unwrap();
    assert_eq!((later[0].next, later[0].reach, later[0].own.is_none(), classes(&later[0].below)), (false, u32::MAX, true, vec!["c".to_string()]));
    assert_eq!(later[0].below.as_ref().unwrap().depth, u32::MAX);
    // only a child that can be the element left of the `~` changes them
    let (title, b1) = (main + 1, main + 2);
    let later = children(".title ~ .btn { color: red }").later.unwrap();
    assert!(later[0].left_fits(t.el(title)) && !later[0].left_fits(t.el(b1)));
    assert!(later[0].left_could_be("text", None, Some("x title"), &|_| false));
    assert!(!later[0].left_could_be("text", None, Some("x"), &|_| true));
    // one rule for any next sibling, one for a class below a later
    // sibling: not every element below every later sibling
    let later = children(".a + * { color: red } .b ~ .c .d { color: red }").later.unwrap();
    assert_eq!(later.len(), 2);
    assert!(later.iter().all(|r| r.own.as_ref().is_none_or(|t| t.depth == 0) && r.below.as_ref().is_none_or(|t| !t.any)));
    // no sibling combinator: nothing (also for a `::before` rule)
    assert!(children(".a .b { color: red } .a > .b { color: red } .a::before { content: 'x' }").later.is_none());
}

/// A `:has()` in an `:is()`, `:where()` or `:not()` with no name next to
/// it is on the element of the compound around it: only the elements
/// that compound fits are its subjects. (With no subject of its own it
/// was on every element: a new `svg` anywhere restyled every node above
/// it, up to the root.)
#[test]
fn a_has_inside_is_takes_the_compound_around_it() {
    let (t, [root, main, title, b1]) = tree();
    let ix = index(".panel .btn:is(:has(svg), :has(.dot)) { color: red } .title:not(:has(> i)) { color: red } :is(.btn .x:has(b)) { color: red } :has(u) { color: red }");
    let subjects = |k: usize| [root, main, title, b1].map(|n| ix.has_rules()[k].is_subject(t.el(n)));
    // (`:has(svg)` and `:has(.dot)`: on `.btn`)
    assert_eq!(subjects(0), [false, false, false, true]);
    assert_eq!(subjects(1), [false, false, false, true]);
    // (`:not(:has(> i))`: on `.title`)
    assert_eq!(subjects(2), [false, false, true, false]);
    // (a compound with a name keeps it: `.x`)
    assert_eq!(subjects(3), [false; 4]);
    // (no compound around it: every element)
    assert_eq!(subjects(4), [true; 4]);
    assert_eq!(ix.has_rules().len(), 5);
}
