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
    // a `:has()` in a compound with combinators to its left (it is looked
    // at last): the same answers
    assert_eq!(hits(&t, &n, "list :has(.leaf)"), "c");
    assert_eq!(hits(&t, &n, "side :has(.leaf)"), "");
    assert_eq!(hits(&t, &n, "list > item:not(:has(.leaf))"), "a b d");
    assert_eq!(hits(&t, &n, "list > :is(item:has(> .leaf), note)"), "note c");
    assert_eq!(hits(&t, &n, ".a ~ item:has(.leaf)"), "c");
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
fn form_and_top_layer_states() {
    let (mut t, n) = tree();
    t.nodes[n[1]].state = state::REQUIRED | state::IN_RANGE | state::USER_VALID | state::VALID;
    t.nodes[n[2]].state = state::OPTIONAL | state::OUT_OF_RANGE | state::INDETERMINATE | state::DEFAULT;
    t.nodes[n[4]].state = state::MODAL;
    t.nodes[n[5]].state = state::POPOVER_OPEN;
    t.nodes[n[0]].state = state::FULLSCREEN;
    assert_eq!(hits(&t, &n, ":required"), "a");
    assert_eq!(hits(&t, &n, ":optional"), "b");
    assert_eq!(hits(&t, &n, ":in-range"), "a");
    assert_eq!(hits(&t, &n, ":out-of-range"), "b");
    assert_eq!(hits(&t, &n, ":indeterminate"), "b");
    assert_eq!(hits(&t, &n, ":default"), "b");
    assert_eq!(hits(&t, &n, ":user-valid"), "a");
    assert_eq!(hits(&t, &n, ":valid:user-valid"), "a");
    assert_eq!(hits(&t, &n, ":modal"), "c");
    assert_eq!(hits(&t, &n, ":popover-open"), "d");
    assert_eq!(hits(&t, &n, ":fullscreen item"), "a b c d");
    assert_eq!(hits(&t, &n, "item:not(:required, :optional)"), "c d");
    // a change of one of these states restyles the element
    let ix = StyleIndex::new(&[parse_stylesheet(":required { x: 1 } .c:modal + item { x: 2 }").unwrap()]);
    assert!(ix.reacts_to_state(t.el(n[1]), state::REQUIRED));
    assert!(!ix.reacts_to_state(t.el(n[1]), state::OPTIONAL));
    assert!(ix.is_sibling_state_source(t.el(n[4])));
    assert_eq!(ix.state_bits() & (state::REQUIRED | state::MODAL), state::REQUIRED | state::MODAL);
}

#[test]
fn backdrop() {
    // a backdrop around a dialog, as rf-widgets makes it
    let mut t = Tree::new();
    let root = t.add(None, "box", None, "");
    let back = t.add(Some(root), "backdrop", None, "");
    let dialog = t.add(Some(back), "dialog", None, "open");
    let other = t.add(Some(root), "backdrop", None, "");
    let n = vec![root, back, dialog, other];
    assert_eq!(hits(&t, &n, "dialog::backdrop"), "backdrop");
    assert_eq!(hits(&t, &n, ".open::backdrop"), "backdrop");
    assert_eq!(hits(&t, &n, "::backdrop"), "backdrop");
    assert_eq!(hits(&t, &n, "dialog.closing::backdrop"), "");
    assert_eq!(parse_selectors("dialog.open::backdrop").unwrap()[0].to_string(), "dialog.open::backdrop");
    assert_eq!(parse_selectors("dialog::backdrop").unwrap()[0].specificity, (0, 0, 2));
    // a change of the dialog restyles its backdrop (the parent)
    let ix = StyleIndex::new(&[parse_stylesheet("dialog.closing::backdrop { x: 1 }").unwrap()]);
    let mut inv = rf_markup::Invalidation::default();
    ix.invalidation(t.el(dialog), rf_markup::Change::Class("closing"), &mut inv);
    assert!(inv.parent && !inv.own);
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
        ":required:optional:indeterminate:in-range:out-of-range:default:user-valid:popover-open:modal:fullscreen",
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
    assert_eq!(err(":is(:host)"), ":host, ::part(), ::before and ::after cannot be used inside :is()");
    assert_eq!(err(":not(a::before)"), ":host, ::part(), ::before and ::after cannot be used inside :not()");
    assert_eq!(err("a::before b"), "::before and ::after must be the end of a selector");
    assert_eq!(err("a::after.x"), "::before and ::after must be the end of a selector");
    assert_eq!(err("[a^b]"), "expected '=' after '^' in the attribute selector");
    assert_eq!(err("[a=b x]"), "expected ']' to close the attribute selector (or the flag 'i' or 's')");
    assert_eq!(err("a + "), "expected a selector after the combinator");
    assert!(err(":nth-col(1)").starts_with("the pseudo-class ':nth-col()' is not supported"));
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

#[test]
fn before_and_after() {
    use rf_markup::{Generated, content_text};
    // parsing, printing, specificity (one more type selector)
    let s = parse_selectors("item.a::before, note:after, .x:hover::AFTER").unwrap();
    assert_eq!((s[0].parts[0].generated, s[1].parts[0].generated, s[2].parts[0].generated), (Some(Generated::Before), Some(Generated::After), Some(Generated::After)));
    assert_eq!(s.iter().map(|x| x.to_string()).collect::<Vec<_>>(), ["item.a::before", "note::after", ".x:hover::after"]);
    assert_eq!(parse_selectors(&s[0].to_string()).unwrap()[0], s[0]);
    assert_eq!((s[0].specificity, s[1].specificity), ((0, 1, 2), (0, 0, 2)));
    // the rule fits the generated node below the element, not the element
    let (mut t, n) = tree();
    let g = t.add(Some(n[1]), "pseudo-before", None, "");
    let other = t.add(Some(n[2]), "pseudo-before", None, "");
    let after = t.add(Some(n[1]), "pseudo-after", None, "");
    let fits = |sel: &str, i: usize| rf_markup::matches(&parse_selectors(sel).unwrap()[0], t.el(i));
    assert!(fits("item.a::before", g) && !fits("item.a::before", n[1]) && !fits("item.a::before", other) && !fits("item.a::before", after));
    assert!(fits("list > .a::after", after) && !fits("side .a::after", after));
    // the cascade of the generated node, and the content the element asks for
    let ix = StyleIndex::new(&[parse_stylesheet(
        "item::before { content: 'x'; v: low } .a::before { content: attr(lang) '-' var(--w); v: high } .b::before { content: none } note::after { v: only }
         .c::before { content: 'no' !important } item.c::before { content: 'yes' }",
    )
    .unwrap()]);
    assert!(ix.has_generated() && !StyleIndex::new(&[parse_stylesheet("item { v: 1 }").unwrap()]).has_generated());
    // (a reset of a web page: no rule here says that there is a node, so no element is asked)
    assert!(!StyleIndex::new(&[parse_stylesheet("*, *::before, item::after { v: 1 }").unwrap()]).has_generated(), "rules without content make no node");
    let cascaded = ix.cascade(t.el(g), (0.0, 0.0), &[], &Vars::new());
    assert_eq!(cascaded.declarations.iter().find(|d| d.0 == "v").unwrap().1, "high");
    assert!(ix.cascade(t.el(n[1]), (0.0, 0.0), &[], &Vars::new()).declarations.is_empty(), "the element itself takes nothing");
    let vars: Vars = [("--w".to_string(), "'w'".to_string())].into_iter().collect();
    let content = |i: usize, which| ix.generated_content(t.el(n[i]), which, (0.0, 0.0), &vars);
    assert_eq!(content(1, Generated::Before).as_deref(), Some("attr(lang) '-' 'w'"));
    assert_eq!(content(2, Generated::Before).as_deref(), Some("none"));
    assert_eq!(content(4, Generated::Before).as_deref(), Some("'no'"), "an important one wins");
    assert_eq!(content(5, Generated::Before).as_deref(), Some("'x'"));
    assert_eq!(content(3, Generated::After), None, "a rule without content");
    assert_eq!(content(6, Generated::Before), None);
    assert_eq!(ix.generated_attrs(), ["lang"]);
    // reading a content value
    let attr = |name: &str| (name == "lang").then(|| "en".to_string());
    assert_eq!(content_text("attr(lang) '-' 'w'", &attr).as_deref(), Some("en-w"));
    assert_eq!(content_text(r#""\201C a\"b \41 B\A9""#, &attr).as_deref(), Some("\u{201C}a\"b AB\u{A9}"), "the space after a hex escape ends it");
    assert_eq!(content_text("attr(title, 'none set') attr(title)", &attr).as_deref(), Some("none set"));
    assert_eq!(content_text("\"\"", &attr).as_deref(), Some(""));
    for nothing in ["none", "normal", "NONE", "", "counter(item)", "url(a.png)", "open-quote", "'unclosed"] {
        assert_eq!(content_text(nothing, &attr), None, "{nothing}");
    }
}

/// A `::before` and an `::after` node are no elements for selectors that
/// do not name them: not children, not siblings, not content.
///
/// ```text
/// page
///   box.s
///     ::before  img.pic  h.t  ::after
///   box.e
///     ::before
/// ```
#[test]
fn before_and_after_are_no_elements() {
    let mut t = Tree::new();
    let page = t.add(None, "page", None, "");
    let s = t.add(Some(page), "box", None, "s");
    let before = t.add(Some(s), "pseudo-before", None, "");
    let pic = t.add(Some(s), "img", None, "pic");
    let h = t.add(Some(s), "h", None, "t");
    let after = t.add(Some(s), "pseudo-after", None, "");
    let e = t.add(Some(page), "box", None, "e");
    let e_before = t.add(Some(e), "pseudo-before", None, "");
    let all = [s, before, pic, h, after, e, e_before];
    let name = |i: usize| match t.nodes[i].tag.as_str() {
        "pseudo-before" => "before".to_string(),
        "pseudo-after" => "after".to_string(),
        _ => t.nodes[i].classes[0].clone(),
    };
    let hits = |sel: &str| {
        let sels = parse_selectors(sel).unwrap_or_else(|e| panic!("{sel}: {e}"));
        all.iter().filter(|&&i| sels.iter().any(|x| rf_markup::matches(x, t.el(i)))).map(|&i| name(i)).collect::<Vec<_>>().join(" ")
    };
    // the port's rule: element children only
    assert_eq!(hits(".s > :not(.pic)"), "t");
    assert_eq!(hits("*"), "s pic t e");
    assert_eq!(hits(".s > *"), "pic t");
    assert_eq!(hits(".s *"), "pic t");
    assert_eq!(hits(":is(.s > *)"), "pic t");
    assert_eq!(hits(":where(.s *)"), "pic t");
    // counting siblings: the img is the first child, the h the last
    assert_eq!(hits(":first-child"), "s pic");
    assert_eq!(hits(":last-child"), "t e");
    assert_eq!(hits(":nth-child(2)"), "t e");
    assert_eq!(hits(":nth-last-child(2)"), "s pic");
    assert_eq!(hits(":first-of-type"), "s pic t");
    assert_eq!(hits("* + *"), "t e");
    assert_eq!(hits(".t ~ *, .t + *"), "");
    // content: a box with only a ::before in it is empty
    assert_eq!(hits(":empty"), "pic t e");
    assert_eq!(hits(".e:empty"), "e");
    assert_eq!(hits(":has(> *)"), "s");
    assert_eq!(hits(":has(> .t:last-child)"), "s");
    assert_eq!(hits(":has(.pic + .t)"), "s");
    // a selector that names the pseudo-element still matches it
    assert_eq!(hits(".s::before, .s::after"), "before after");
    assert_eq!(hits(":not(.pic)::before"), "before before");
    assert_eq!(hits(".e:empty::before"), "before");
}

#[test]
fn escapes_in_names() {
    let one = |src: &str| parse_selectors(src).unwrap_or_else(|e| panic!("{src}: {e}")).remove(0);
    let s = one(r"mylib\:card");
    assert_eq!(s.parts[0].tag.as_deref(), Some("mylib:card"));
    assert_eq!(s.to_string(), r"mylib\:card", "printed with the escape, so it reads back");
    assert_eq!(one(r"mylib\3A card").parts[0].tag.as_deref(), Some("mylib:card"));
    assert_eq!(one(r"mylib\00003acard").parts[0].tag.as_deref(), Some("mylib:card"), "six hex digits end the code");
    let s = one(r".w-1\/2.a\.b #x\ y");
    assert_eq!(s.parts[0].classes, ["w-1/2", "a.b"]);
    assert_eq!(s.parts[1].id.as_deref(), Some("x y"));
    assert_eq!(one(&s.to_string()), s);
    assert_eq!(one(r".\31 0").parts[0].classes, ["10"], "a class that starts with a digit");
    assert!(parse_selectors("a\\").is_err());
}

#[test]
fn dir_lang_links_and_target() {
    use rf_markup::matches;
    let mut t = Tree::new();
    let root = t.add(None, "box", None, "");
    t.set_attr(root, "lang", "en-US");
    let rtl = t.add(Some(root), "box", None, "");
    t.set_attr(rtl, "dir", "rtl");
    t.set_attr(rtl, "lang", "fr");
    let inner = t.add(Some(rtl), "text", None, "");
    let link = t.add(Some(root), "a", None, "");
    t.set_attr(link, "href", "#x");
    let plain = t.add(Some(root), "a", None, "");
    let sel = |s: &str| parse_selectors(s).unwrap().remove(0);
    assert!(matches(&sel(":dir(rtl)"), t.el(inner)) && !matches(&sel(":dir(rtl)"), t.el(link)));
    assert!(matches(&sel(":dir(ltr)"), t.el(link)));
    assert!(matches(&sel(":lang(en)"), t.el(link)) && matches(&sel(":lang(de, EN-us)"), t.el(link)));
    assert!(matches(&sel(":lang(fr)"), t.el(inner)) && !matches(&sel(":lang(e)"), t.el(link)));
    assert!(matches(&sel("a:link"), t.el(link)) && matches(&sel(":any-link"), t.el(link)) && !matches(&sel(":link"), t.el(plain)));
    assert!(!matches(&sel(":visited"), t.el(link)));
    t.nodes[plain].state = state::TARGET;
    assert!(matches(&sel(":target"), t.el(plain)) && !matches(&sel(":target"), t.el(link)));
    assert_eq!(sel("a:any-link:lang(en):dir(rtl)").to_string(), "a:any-link:lang(en):dir(rtl)");
    assert!(parse_selectors(":dir(up)").is_err());
}

#[test]
fn placeholder_selection_and_marker() {
    let s = parse_stylesheet("input::placeholder { color: #888; font-style: italic } ::selection { background: #4a8cff80; color: white } li::marker { color: red }").unwrap();
    let d = |i: usize| s.rules[i].declarations.iter().map(|d| format!("{}={}", d.name, d.value)).collect::<Vec<_>>().join(" ");
    // (::placeholder is a part of the text, as ::first-line: the engine asks for its rules)
    assert_eq!(s.rules[0].selectors[0].to_string(), "input::placeholder");
    assert_eq!(d(0), "color=#888 font-style=italic");
    assert_eq!(d(1), "selection-background-color=#4a8cff80 selection-color=white");
    assert_eq!(s.rules[2].selectors[0].to_string(), "li::marker");
    let (_, e) = rf_markup::parse_stylesheet_partial("::placeholder { width: 10px } .a, .b::selection { color: red }");
    assert_eq!(e.len(), 2, "{e:?}");
}

#[test]
fn placeholder_takes_the_text_properties() {
    // what a ::first-line rule takes, and opacity and text-align, as in Chromium
    let (s, e) = rf_markup::parse_stylesheet_partial(
        ".code::placeholder { text-transform: none; letter-spacing: normal; word-spacing: 2px; font: italic bold 12px serif; line-height: 2;
           text-decoration: underline; text-shadow: 1px 1px red; color: gray; opacity: 0.5; background: blue; text-align: right; vertical-align: top }
         input::-webkit-input-placeholder { color: red }",
    );
    assert!(e.is_empty(), "{e:?}");
    assert_eq!(s.rules[0].selectors[0].to_string(), ".code::placeholder");
    assert_eq!(s.rules[1].selectors[0].to_string(), "input::placeholder", "Chromium's old name");
    let names: Vec<&str> = s.rules[0].declarations.iter().map(|d| d.name.as_str()).collect();
    for n in ["text-transform", "letter-spacing", "word-spacing", "font-style", "font-weight", "font-size", "line-height", "text-decoration-line", "text-shadow", "color", "opacity", "background-color", "text-align", "vertical-align"] {
        assert!(names.contains(&n), "{n}: {names:?}");
    }
    // the box properties do nothing (with a warning)
    let (_, e) = rf_markup::parse_stylesheet_partial("::placeholder { padding: 2px; width: 10px }");
    assert_eq!(e.len(), 2, "{e:?}");
    assert!(e[0].message.contains("does nothing in a ::placeholder rule"), "{e:?}");
}

#[test]
fn pseudo_classes_after_pseudo_elements() {
    use rf_markup::{Generated, PseudoClass};
    // View Transitions 1: :only-child after the parts of a transition,
    // which are nodes (an old picture with no new one)
    for (src, printed) in [
        ("::view-transition-old(root):only-child", "view-transition-old[view-transition-name=\"root\"]:only-child"),
        ("::view-transition-new(*):only-child", "view-transition-new:only-child"),
        ("::view-transition-group(card):only-child", "view-transition-group[view-transition-name=\"card\"]:only-child"),
        ("::view-transition-image-pair(card):not(:only-child)", "view-transition-image-pair[view-transition-name=\"card\"]:not(:only-child)"),
    ] {
        let s = parse_selectors(src).unwrap_or_else(|e| panic!("{src}: {e:?}"));
        assert_eq!(s[0].to_string(), printed, "{src}");
    }
    let s = parse_selectors(".dark::view-transition-old(root):only-child").unwrap();
    assert!(s[0].parts[0].pseudo.contains(&PseudoClass::OnlyChild));
    // what Chromium does not take either is an error
    for bad in ["::view-transition-old(root):hover", "::view-transition-old(root):first-child", "::view-transition-old(root):only-child.x"] {
        assert!(parse_selectors(bad).is_err(), "{bad}");
    }
    // the states of the scroll bar parts that Chromium knows: renderfi's
    // bars cannot tell them apart, so their rules take nothing, quietly
    for src in [".c::-webkit-scrollbar-thumb:horizontal", "::-webkit-scrollbar-track:hover", "::-webkit-scrollbar:vertical", "::-webkit-scrollbar-button:vertical:start:decrement", "::-webkit-scrollbar-thumb:window-inactive"] {
        let s = parse_selectors(src).unwrap_or_else(|e| panic!("{src}: {e:?}"));
        assert_eq!(s[0].parts.last().unwrap().generated, Some(Generated::ScrollbarOther), "{src}");
        let (sheet, e) = rf_markup::parse_stylesheet_partial(&format!("{src} {{ background: red; width: 3px }}"));
        assert!(e.is_empty() && sheet.rules.iter().all(|r| r.declarations.is_empty()), "{src}: {e:?}");
    }
    assert!(parse_selectors("::-webkit-scrollbar-thumb:checked").is_err());
    // user action pseudo-classes after ::file-selector-button and ::details-content
    let s = parse_selectors("input::file-selector-button:hover").unwrap();
    assert_eq!(s[0].to_string(), "file-input:hover");
    let s = parse_selectors("details::details-content:focus-within").unwrap();
    assert!(s[0].parts[0].pseudo.contains(&PseudoClass::FocusWithin));
    assert!(parse_selectors("input::file-selector-button:checked").is_err());
}

#[test]
fn webkit_scrollbar_parts_become_scroll_bar_values() {
    let s = parse_stylesheet(
        ".a::-webkit-scrollbar { display: none } .b::-webkit-scrollbar { width: 6px; height: 9px; background: #111 }
         .c::-webkit-scrollbar-thumb { background: #888; border-radius: 4px 4px; border: 2px solid transparent }
         .c::-webkit-scrollbar-thumb:hover { background: #999 } .c::-webkit-scrollbar-thumb:active { background-color: #aaa }
         .c::-webkit-scrollbar-track { background-color: #222 } ::-webkit-scrollbar-corner { background: #333 }",
    )
    .unwrap();
    let d = |i: usize| s.rules[i].declarations.iter().map(|d| format!("{}={}", d.name, d.value)).collect::<Vec<_>>().join(" ");
    assert_eq!(s.rules[0].selectors[0].to_string(), ".a");
    assert_eq!(d(0), "scrollbar-width=none");
    assert_eq!(d(1), "--rf-scrollbar-size=6px --rf-scrollbar-hover-size=6px --rf-scrollbar-track-color=#111");
    assert_eq!(d(2), "--rf-scrollbar-color=#888 --rf-scrollbar-radius=4px");
    assert_eq!(d(3), "--rf-scrollbar-hover-color=#999");
    assert_eq!(d(4), "--rf-scrollbar-active-color=#aaa");
    assert_eq!(d(5), "--rf-scrollbar-track-color=#222");
    assert_eq!(d(6), "");
    // the selectors print and parse back; unknown states are errors
    let sel = parse_selectors(".c:hover::-webkit-scrollbar-thumb:active").unwrap();
    assert_eq!(sel[0].to_string(), ".c:hover::-webkit-scrollbar-thumb:active");
    assert!(parse_selectors(".c::-webkit-scrollbar-thumb:nope").is_err());
    let (_, e) = rf_markup::parse_stylesheet_partial(".a::-webkit-scrollbar, .b { width: 2px } .c::-webkit-scrollbar { color: red }");
    // (a list with another selector is an error, a property the part does not take a warning)
    assert_eq!(e.len(), 2, "{e:?}");
}

#[test]
fn first_line_and_first_letter() {
    use rf_markup::Generated;
    // parsing (also the old form with one colon), printing, specificity
    let s = parse_selectors("item.a::first-line, item:first-letter, .x:hover::FIRST-LINE").unwrap();
    assert_eq!((s[0].parts[0].generated, s[1].parts[0].generated, s[2].parts[0].generated), (Some(Generated::FirstLine), Some(Generated::FirstLetter), Some(Generated::FirstLine)));
    assert_eq!(s.iter().map(|x| x.to_string()).collect::<Vec<_>>(), ["item.a::first-line", "item::first-letter", ".x:hover::first-line"]);
    assert_eq!(parse_selectors(&s[0].to_string()).unwrap()[0], s[0]);
    assert_eq!(s[0].specificity, (0, 1, 2));
    assert!(parse_selectors("p::first-line .b").is_err() && parse_selectors("p::first-line.b").is_err());
    // no node takes the rules: the engine asks for them per element
    let (t, n) = tree();
    let ix = StyleIndex::new(&[parse_stylesheet(
        "item::first-line { color: red; word-spacing: 1px } .a::first-line { word-spacing: 2px } item:first-letter { color: blue } item { w: 1 }
         .c::first-line { color: green !important } item.c::first-line { color: gray }",
    )
    .unwrap()]);
    assert!(ix.has_text_pseudo() && !StyleIndex::new(&[parse_stylesheet("item::before { content: 'x' }").unwrap()]).has_text_pseudo());
    let own = ix.cascade(t.el(n[1]), (0.0, 0.0), &[], &Vars::new());
    assert_eq!(own.declarations.iter().map(|d| d.0.as_str()).collect::<Vec<_>>(), ["w"], "the element itself takes its own rules only");
    let won = |i: usize, which| {
        let mut m = Vec::new();
        ix.text_pseudo_matched(t.el(n[i]), which, (0.0, 0.0), &mut m);
        let mut out = Vec::new();
        ix.cascade_matched(&m, &[], &Vars::new(), &mut out);
        let mut list: Vec<String> = out.iter().map(|(k, v, _)| format!("{k}={v}")).collect();
        list.sort();
        list.join(" ")
    };
    assert_eq!(won(1, Generated::FirstLine), "color=red word-spacing=2px");
    assert_eq!(won(1, Generated::FirstLetter), "color=blue");
    assert_eq!(won(4, Generated::FirstLine), "color=green word-spacing=1px", "an important one wins");
    assert_eq!(won(6, Generated::FirstLine), "", "no rule fits");
}

#[test]
fn first_line_takes_text_properties() {
    let (s, e) = rf_markup::parse_stylesheet_partial(
        ".a::first-line { color: red; font: bold 20px sans; background: yellow; width: 10px; text-decoration: underline }
         .a::first-letter { font-size: 2em; padding: 4px }",
    );
    let d = |i: usize| s.rules[i].declarations.iter().map(|d| d.name.clone()).collect::<Vec<_>>();
    for name in ["color", "font-size", "font-weight", "background-color", "text-decoration-line"] {
        assert!(d(0).iter().any(|n| n == name), "{name}: {:?}", d(0));
    }
    assert!(!d(0).iter().any(|n| n == "width" || n == "background-image"), "{:?}", d(0));
    assert!(d(1).iter().any(|n| n == "font-size") && !d(1).iter().any(|n| n.starts_with("padding")));
    let msgs: Vec<String> = e.iter().map(|d| d.message.clone()).collect();
    assert_eq!(msgs.len(), 2, "{msgs:?}");
    assert!(msgs[0].starts_with("'width' does nothing in a ::first-line rule"), "{msgs:?}");
    assert!(msgs[1].starts_with("'padding' does nothing in a ::first-letter rule"), "{msgs:?}");
    // a rule that mixes them with other selectors keeps all
    let s = parse_stylesheet(".a::first-line, .b { width: 10px }").unwrap();
    assert_eq!(s.rules[0].declarations.len(), 1);
}

/// `:state(name)` reads the words of the `states` attribute; `:open` is a
/// form state bit; `::details-content` and `::file-selector-button` make
/// no node.
#[test]
fn state_open_and_element_parts() {
    let one = |src: &str| parse_selectors(src).unwrap_or_else(|e| panic!("{src}: {e}")).remove(0);
    let s = one("card:state(checked)");
    assert_eq!(s.parts[0].pseudo, [rf_markup::PseudoClass::State("checked".into())]);
    assert_eq!(s.specificity, (0, 1, 1));
    assert_eq!(s.to_string(), "card:state(checked)");
    assert!(parse_selectors(":state()").is_err() && parse_selectors(":state(1x)").is_err());
    let open = one("details:open");
    assert_eq!(open.parts[0].pseudo, [rf_markup::PseudoClass::Form(rf_markup::state::OPEN)]);
    assert_eq!(open.to_string(), "details:open");
    let dc = one("details[open]::details-content");
    assert_eq!(dc.parts.len(), 1);
    assert_eq!(dc.specificity, (0, 1, 1), "the details' own specificity");
    let fb = one("input[type=file]::file-selector-button");
    assert_eq!(fb.to_string(), "file-input");
    assert_eq!(one(".x::file-selector-button").to_string(), "file-input.x");
    assert!(parse_selectors("details::details-content.x").is_err());
}

/// The volatile rules that can match an element: of each such rule, the
/// part that needs no look at siblings or children says no for most
/// elements, and those are not asked the whole rule.
#[test]
fn the_candidates_of_volatile_rules() {
    let (t, n) = tree();
    let ix = StyleIndex::new(&[parse_stylesheet(
        "item { v: base }
        list:has(.b) > :not([lang]) { v: child }
        :root:has(item) { v: root }
        list:has(note) :is(.a, .d) { v: is }
        .a + .b ~ item { v: after }
        side:has(item) { v: side }
        item:nth-child(2n) { v: even }
        :is(item:has(+ note), .zzz) { v: both }",
    )
    .unwrap()]);
    let vp = (0.0, 0.0);
    let mut counts = Vec::new();
    for &i in &n {
        let el = t.el(i);
        let (mut all, mut some, mut candidates) = (Vec::new(), Vec::new(), Vec::new());
        ix.matching_into(el, vp, None, &mut all);
        ix.matching_stable_into(el, vp, None, &mut some);
        ix.volatile_candidates(el, None, &mut candidates);
        ix.add_candidates(el, vp, None, &candidates, &mut some);
        assert_eq!(all, some, "node {i}: the rules with the candidates are all the rules");
        counts.push(candidates.len());
    }
    // list: the root rule. (The last rule is filed under `item` and
    // `.zzz`, the names of its `:is()`: it is asked of no other element.)
    // item.a: child, is, even, both. item.b: child, even, both (not
    // `after`: nothing of `.a + .b ~` is known from above, so `item` is
    // asked). note: child. item.c (it has `lang`): after, even, both.
    // item.d: child, is, after, even, both. side (a root too): the root
    // rule and its own rule.
    assert_eq!(counts, [1, 5, 4, 1, 3, 5, 2]);
}
