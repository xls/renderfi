mod common;

use common::Tree;
use rf_markup::{
    Cascaded, Declaration, StyleIndex, Vars, matches, parse_declarations, parse_document, parse_selectors,
    parse_stylesheet, state,
};

fn m(sel: &str, tree: &Tree, i: usize) -> bool {
    let s = parse_selectors(sel).unwrap();
    s.iter().any(|s| matches(s, tree.el(i)))
}

/// window#root
///   box#main.panel.dark [open] [kind=side]
///     text.title
///     button.btn [kind=primary]       (hover)
///     button.btn.danger                (disabled | checked)
///   box.side                           (focus | active)
struct Fixture {
    t: Tree,
    root: usize,
    main: usize,
    title: usize,
    b1: usize,
    b2: usize,
    side: usize,
}

fn fixture() -> Fixture {
    let mut t = Tree::new();
    let root = t.add(None, "window", Some("root"), "");
    let main = t.add(Some(root), "box", Some("main"), "panel dark");
    t.set_attr(main, "open", "");
    t.set_attr(main, "kind", "side");
    let title = t.add(Some(main), "text", None, "title");
    let b1 = t.add(Some(main), "button", None, "btn");
    t.set_attr(b1, "kind", "primary");
    t.nodes[b1].state = state::HOVER;
    let b2 = t.add(Some(main), "button", None, "btn danger");
    t.nodes[b2].state = state::DISABLED | state::CHECKED;
    let side = t.add(Some(root), "box", None, "side");
    t.nodes[side].state = state::FOCUS | state::ACTIVE | state::DROP_TARGET;
    Fixture { t, root, main, title, b1, b2, side }
}

// ---- matching -------------------------------------------------------------------------

#[test]
fn simple_selectors() {
    let f = fixture();
    let t = &f.t;
    assert!(m("button", t, f.b1));
    assert!(!m("box", t, f.b1));
    assert!(m("*", t, f.b1));
    assert!(m("#main", t, f.main));
    assert!(!m("#main", t, f.side));
    assert!(m(".panel", t, f.main));
    assert!(m(".panel.dark", t, f.main));
    assert!(!m(".panel.light", t, f.main));
    assert!(m("box.side", t, f.side));
    assert!(m("[open]", t, f.main));
    assert!(!m("[open]", t, f.side));
    assert!(m("[kind=primary]", t, f.b1));
    assert!(m("[kind=\"primary\"]", t, f.b1));
    assert!(!m("[kind=Primary]", t, f.b1), "attribute values are case-sensitive");
    assert!(!m("[kind=primary]", t, f.main));
    assert!(m("[id=main]", t, f.main), "[id] reads Element::id");
    assert!(m("BUTTON", t, f.b1), "type selectors ignore case");
}

#[test]
fn pseudo_classes() {
    let f = fixture();
    let t = &f.t;
    assert!(m(":hover", t, f.b1));
    assert!(!m(":hover", t, f.b2));
    assert!(m(":disabled", t, f.b2));
    assert!(m(":checked", t, f.b2));
    assert!(m(":disabled:checked", t, f.b2));
    assert!(!m(":disabled:hover", t, f.b2));
    assert!(m(":focus", t, f.side));
    assert!(m(":active", t, f.side));
    assert!(!m(":active", t, f.b1));
    assert!(m(".side:drop-target", t, f.side));
    assert!(!m(":drop-target", t, f.b1));
    assert!(m("box:focus:drop-target", t, f.side));
    assert!(m(":first-child", t, f.title));
    assert!(!m(":first-child", t, f.b1));
    assert!(m(":last-child", t, f.b2));
    assert!(!m(":last-child", t, f.b1));
    assert!(m(":first-child", t, f.main));
    assert!(m(":last-child", t, f.side));
    assert!(m(":root", t, f.root));
    assert!(!m(":root", t, f.main));
    assert!(m(":root > #main", t, f.main));
}

#[test]
fn combinators() {
    let f = fixture();
    let t = &f.t;
    assert!(m(".panel > .btn", t, f.b1));
    assert!(m("window .btn", t, f.b1));
    assert!(!m("window > .btn", t, f.b1));
    assert!(m("window > box > button:hover", t, f.b1));
    assert!(m("#root .dark text.title", t, f.title));
    assert!(!m(".side .btn", t, f.b1));
    assert!(!m("text .btn", t, f.b1), "a sibling is not an ancestor");
    assert!(m(".nope, .btn", t, f.b1), "any selector in a list");
}

#[test]
fn descendant_backtracking() {
    // a > b > b > x > c : `a > b c` must try the outer b after the inner b fails.
    let mut t = Tree::new();
    let a = t.add(None, "a", None, "");
    let b1 = t.add(Some(a), "b", None, "");
    let b2 = t.add(Some(b1), "b", None, "");
    let x = t.add(Some(b2), "x", None, "");
    let c = t.add(Some(x), "c", None, "");
    assert!(m("a > b c", &t, c));
    assert!(m("a > b > b c", &t, c));
    assert!(m("b > b > x > c", &t, c));
    assert!(!m("a > b > x c", &t, c));
    assert!(!m("a > x c", &t, c));
    assert!(m("a b b x c", &t, c));
    assert!(!m("a b b b c", &t, c));
}

// ---- cascade ----------------------------------------------------------------------------

fn index(css: &[&str]) -> StyleIndex {
    let sheets: Vec<_> = css.iter().map(|s| parse_stylesheet(s).unwrap()).collect();
    StyleIndex::new(&sheets)
}

fn get<'a>(c: &'a Cascaded, name: &str) -> Option<&'a str> {
    c.declarations.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

fn cascade(ix: &StyleIndex, t: &Tree, i: usize, inline: &str, parent: &Vars) -> Cascaded {
    let inline: Vec<Declaration> = parse_declarations(inline).unwrap();
    ix.cascade(t.el(i), (1024.0, 768.0), &inline, parent)
}

fn color(css: &[&str], inline: &str) -> String {
    let f = fixture();
    let ix = index(css);
    let c = cascade(&ix, &f.t, f.main, inline, &Vars::new());
    get(&c, "color").unwrap_or("<none>").to_string()
}

/// A node written as `<input type="date">` and made as a `date-picker`
/// (its alias is `input`): the type selector `input` matches it with the
/// same specificity, `:nth-of-type()` counts it among the inputs, and in a
/// sheet that names types only (a skin) `input` does not match it.
#[test]
fn a_type_selector_matches_the_html_name() {
    let mut t = Tree::new();
    let form = t.add(None, "form", None, "");
    let text = t.add(Some(form), "input", None, "");
    let date = t.add(Some(form), "date-picker", None, "");
    t.nodes[date].alias = Some("input".into());
    t.set_attr(date, "type", "date");
    let skin = "input { color: red } date-picker { background-color: blue }";
    let page = "input { border-color: green } form input[type=date] { width: 9px } input:nth-of-type(2) { height: 2px } date-picker { opacity: 0.1 } input { opacity: 0.3 }";
    let sheets: Vec<_> = [skin, page].iter().map(|s| parse_stylesheet(s).unwrap()).collect();
    let mut ix = StyleIndex::new(&sheets);
    ix.set_types_only(&[0]);
    let c = cascade(&ix, &t, date, "", &Vars::new());
    assert_eq!([get(&c, "color"), get(&c, "background-color"), get(&c, "border-color")], [None, Some("blue"), Some("green")]);
    assert_eq!([get(&c, "width"), get(&c, "height")], [Some("9px"), Some("2px")]);
    // (0,0,1) both: the later rule wins
    assert_eq!(get(&c, "opacity"), Some("0.3"));
    let c = cascade(&ix, &t, text, "", &Vars::new());
    assert_eq!([get(&c, "color"), get(&c, "border-color"), get(&c, "height")], [Some("red"), Some("green"), None]);
}

#[test]
fn specificity_beats_order() {
    assert_eq!(color(&[".panel { color: red } box { color: blue }"], ""), "red");
    assert_eq!(color(&["#main { color: red } .panel.dark.x, .panel { color: blue }"], ""), "red");
    assert_eq!(color(&["box.panel { color: red } .panel { color: blue }"], ""), "red");
    assert_eq!(color(&["window > box { color: red } box { color: blue }"], ""), "red");
}

#[test]
fn source_order_breaks_ties() {
    assert_eq!(color(&[".panel { color: red } .dark { color: blue }"], ""), "blue");
    assert_eq!(color(&[".dark { color: blue } .panel { color: red }"], ""), "red");
    assert_eq!(color(&[".dark { color: blue }", ".panel { color: red }"], ""), "red", "later sheet wins");
    assert_eq!(color(&[".panel { color: red; color: green }"], ""), "green");
}

#[test]
fn rule_with_several_matching_selectors_uses_the_strongest() {
    // `.x, #main` matches through #main (1,0,0), which beats `.panel.dark`.
    assert_eq!(color(&[".panel, #main { color: red } .panel.dark { color: blue }"], ""), "red");
}

#[test]
fn important_and_inline_ordering() {
    // normal rules < inline < important rules < important inline
    assert_eq!(color(&["#main { color: red }"], "color: blue"), "blue");
    assert_eq!(color(&[".panel { color: red !important } #main { color: green }"], ""), "red");
    assert_eq!(color(&[".panel { color: red !important }"], "color: blue"), "red");
    assert_eq!(color(&[".panel { color: red !important }"], "color: blue !important"), "blue");
    assert_eq!(
        color(&["#main { color: red !important } .panel { color: green !important }"], ""),
        "red",
        "specificity among important rules"
    );
    assert_eq!(color(&[".panel { color: red !important; color: green }"], ""), "red");
}

#[test]
fn media_is_evaluated_per_call() {
    let f = fixture();
    let ix = index(&[".panel { gap: 4px } @media (max-width: 600px) { .panel { gap: 2px } }"]);
    let v = Vars::new();
    let wide = ix.cascade(f.t.el(f.main), (800.0, 600.0), &[], &v);
    let narrow = ix.cascade(f.t.el(f.main), (600.0, 600.0), &[], &v);
    assert_eq!(get(&wide, "gap"), Some("4px"));
    assert_eq!(get(&narrow, "gap"), Some("2px"));
}

#[test]
fn output_is_sorted_and_excludes_custom_properties() {
    let f = fixture();
    let ix = index(&["box { z: 1; --v: 2; a: 3 } .panel { m: 4 }"]);
    let c = cascade(&ix, &f.t, f.main, "b: 5", &Vars::new());
    let names: Vec<&str> = c.declarations.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, vec!["a", "b", "m", "z"]);
    assert_eq!(c.vars.get("--v").map(String::as_str), Some("2"));
}

#[test]
fn class_lookup_without_class_attribute() {
    // With attr("class") hidden, the index falls back to has_class.
    let css = [".panel { a: 1 } .dark.panel { b: 2 } .nope { c: 3 } #main.dark { d: 4 }"];
    let ix = index(&css);
    let mut f = fixture();
    let with = cascade(&ix, &f.t, f.main, "", &Vars::new());
    f.t.expose_class_attr = false;
    let without = cascade(&ix, &f.t, f.main, "", &Vars::new());
    assert_eq!(with, without);
    assert_eq!(with.declarations.len(), 3);
}

#[test]
fn duplicate_classes_are_harmless() {
    let mut t = Tree::new();
    let e = t.add(None, "box", None, "a a");
    let ix = index(&[".a { x: 1 }"]);
    let c = cascade(&ix, &t, e, "", &Vars::new());
    assert_eq!(c.declarations, vec![("x".to_string(), "1".to_string())]);
}

#[test]
fn hover_state_changes_the_result() {
    let mut f = fixture();
    let ix = index(&[".btn { bg: gray } .btn:hover { bg: blue }"]);
    assert_eq!(get(&cascade(&ix, &f.t, f.b1, "", &Vars::new()), "bg"), Some("blue"));
    f.t.nodes[f.b1].state = 0;
    assert_eq!(get(&cascade(&ix, &f.t, f.b1, "", &Vars::new()), "bg"), Some("gray"));
}

// ---- var() ------------------------------------------------------------------------------

/// Cascade root, then main (child of root) with the root's vars.
fn main_after_root(css: &str, main_inline: &str) -> Cascaded {
    let f = fixture();
    let ix = index(&[css]);
    let root = cascade(&ix, &f.t, f.root, "", &Vars::new());
    cascade(&ix, &f.t, f.main, main_inline, &root.vars)
}

#[test]
fn var_basic_and_inherited() {
    let c = main_after_root(
        ":root { --fg: red; --pad: 4px } box { color: var(--fg); padding: var(--pad) var( --pad )}",
        "",
    );
    assert_eq!(get(&c, "color"), Some("red"));
    assert_eq!(get(&c, "padding"), Some("4px 4px"));
    assert_eq!(c.vars.get("--fg").map(String::as_str), Some("red"), "vars are inherited");
}

#[test]
fn var_child_override() {
    let c = main_after_root(":root { --fg: red } #main { --fg: blue; color: var(--fg) }", "");
    assert_eq!(get(&c, "color"), Some("blue"));
    let c = main_after_root(":root { --fg: red } box { color: var(--fg) }", "--fg: green");
    assert_eq!(get(&c, "color"), Some("green"), "inline custom properties");
}

#[test]
fn var_fallbacks() {
    let c = main_after_root(
        "box { a: var(--missing, blue); b: var(--m1, var(--m2, green)); c: var(--m, 1px 2px); d: x var(--m,) y; e: var(--m, f(a, b)) }",
        "",
    );
    assert_eq!(get(&c, "a"), Some("blue"));
    assert_eq!(get(&c, "b"), Some("green"));
    assert_eq!(get(&c, "c"), Some("1px 2px"));
    assert_eq!(get(&c, "d"), Some("x  y"));
    assert_eq!(get(&c, "e"), Some("f(a, b)"));
}

#[test]
fn var_missing_without_fallback_drops_the_declaration() {
    // Invalid at computed-value time: the property is unset; the lower rule does not come back.
    let c = main_after_root("box { color: red } #main { color: var(--nope); width: var(--m1, var(--m2)) }", "");
    assert_eq!(get(&c, "color"), None);
    assert_eq!(get(&c, "width"), None);
}

#[test]
fn var_inside_custom_properties() {
    let c = main_after_root(
        ":root { --base: 4px } box { --pad: calc(var(--base) * 2); --two: var(--pad) var(--pad); p: var(--two) }",
        "",
    );
    assert_eq!(c.vars.get("--pad").map(String::as_str), Some("calc(4px * 2)"));
    assert_eq!(get(&c, "p"), Some("calc(4px * 2) calc(4px * 2)"));
}

#[test]
fn var_cycles() {
    let c = main_after_root(
        ":root { --a: parent } box { --a: var(--b); --b: var(--a); color: var(--a, red); width: var(--b) }",
        "",
    );
    assert_eq!(get(&c, "color"), Some("red"));
    assert_eq!(get(&c, "width"), None);
    assert!(!c.vars.contains_key("--a"), "a cycle hides the parent's value too");
    assert!(!c.vars.contains_key("--b"));

    // Self reference refers to this element's own --x, so it is a cycle.
    let c = main_after_root(":root { --x: 1 } box { --x: var(--x); w: var(--x, 2) }", "");
    assert_eq!(get(&c, "w"), Some("2"));

    // Fallbacks do not break a cycle (CSS Variables §2.3).
    let c = main_after_root("box { --a: var(--b, 1); --b: var(--a, 2); --c: var(--a, 3); w: var(--a, ok) }", "");
    assert_eq!(get(&c, "w"), Some("ok"));
    assert!(!c.vars.contains_key("--a"));
    assert_eq!(c.vars.get("--c").map(String::as_str), Some("3"), "--c uses --a but is not in the cycle");
}

#[test]
fn var_exponential_growth_is_cut_off() {
    let mut css = String::from("box { --v0: xxxxxxxxxxxxxxxx; ");
    for i in 1..40 {
        css.push_str(&format!("--v{i}: var(--v{0}) var(--v{0}); ", i - 1));
    }
    css.push_str("w: var(--v39, small) }");
    let c = main_after_root(&css, "");
    assert_eq!(get(&c, "w"), Some("small"));
}

#[test]
fn var_in_strings_is_not_substituted() {
    let c = main_after_root(":root { --x: 1 } box { content: \"var(--x)\"; a: myvar(--x); b: VAR(--x) }", "");
    assert_eq!(get(&c, "content"), Some("\"var(--x)\""));
    assert_eq!(get(&c, "a"), Some("myvar(--x)"));
    assert_eq!(get(&c, "b"), Some("1"), "function names ignore case");
}

#[test]
fn var_malformed() {
    // The CSS parser rejects an unclosed '(', so build the declaration by hand.
    let f = fixture();
    let ix = index(&[""]);
    let decl = Declaration { name: "a".into(), value: "var(--x".into(), important: false, pos: Default::default() };
    let c = ix.cascade(f.t.el(f.main), (1.0, 1.0), &[decl], &Vars::new());
    assert_eq!(get(&c, "a"), None);
    let c = main_after_root("box { b: var(x, 1) }", "");
    assert_eq!(get(&c, "b"), None, "the name must start with --");
}

// ---- a realistic example -----------------------------------------------------------------

const TOOLBAR: &str = r#"
<style>
  :root { --accent: #4a8cff; --bg: #1d1f23; --fg: #ddd }
  toolbar { display: flex; gap: 4px; background: var(--bg) }
  toolbar > button { padding: 4px 8px; color: var(--fg); background: transparent }
  toolbar > button:hover { background: var(--accent) }
  button.primary { color: white; font-weight: bold }
  button[disabled] { opacity: 0.5 }
  button[disabled]:hover { background: transparent }
  @media (max-width: 600px) { toolbar { gap: 2px } toolbar > button { padding: 2px } }
</style>
<toolbar id="main">
  <button class="primary" on-click="save">Save</button>
  <button on-click={actions.open} style="--fg: #fff">Open</button>
  <button disabled>Quit</button>
</toolbar>
"#;

#[test]
fn toolbar_example() {
    let doc = parse_document(TOOLBAR).unwrap();
    let ix = StyleIndex::new(&doc.stylesheets);
    let (mut t, map) = Tree::from_doc(&doc);
    let toolbar = map[doc.roots[0]].unwrap();
    let buttons: Vec<usize> = doc.element_children(doc.roots[0]).map(|i| map[i].unwrap()).collect();
    assert_eq!(buttons.len(), 3);
    t.nodes[buttons[0]].state = state::HOVER;

    let vp = (800.0, 600.0);
    let tb = ix.cascade(t.el(toolbar), vp, &[], &Vars::new());
    let d = |c: &Cascaded| c.declarations.iter().map(|(n, v)| format!("{n}: {v}")).collect::<Vec<_>>().join("; ");
    // a shorthand shows as its single properties, also one with var()
    assert_eq!(d(&tb), "background-color: #1d1f23; background-gradient-to: none; background-image: none; display: flex; gap: 4px");

    let save = ix.cascade(t.el(buttons[0]), vp, &[], &tb.vars);
    // (the `background: var(--accent)` of the hover rule wins over the
    // parts of the weaker `background: transparent`)
    assert_eq!(d(&save), "background-color: #4a8cff; background-gradient-to: none; background-image: none; color: white; font-weight: bold; padding: 4px 8px");

    let open_inline = parse_declarations("--fg: #fff").unwrap();
    let open = ix.cascade(t.el(buttons[1]), vp, &open_inline, &tb.vars);
    assert_eq!(d(&open), "background-color: transparent; background-gradient-to: none; background-image: none; color: #fff; padding: 4px 8px");

    t.nodes[buttons[2]].state = state::HOVER;
    let quit = ix.cascade(t.el(buttons[2]), vp, &[], &tb.vars);
    // (the parts of the weaker `background: var(--accent)` lose)
    assert_eq!(d(&quit), "background-color: transparent; background-gradient-to: none; background-image: none; color: #ddd; opacity: 0.5; padding: 4px 8px");

    let narrow = (500.0, 600.0);
    let tb = ix.cascade(t.el(toolbar), narrow, &[], &Vars::new());
    assert_eq!(get(&tb, "gap"), Some("2px"));
    let quit = ix.cascade(t.el(buttons[2]), narrow, &[], &tb.vars);
    assert_eq!(get(&quit, "padding"), Some("2px"));
}

// ---- bench ------------------------------------------------------------------------------

#[test]
#[ignore]
fn bench_cascade_500_rules() {
    use std::fmt::Write;
    use rf_util::time::Instant;

    let tags = ["box", "text", "button", "list", "item", "row", "icon", "panel"];
    let mut css = String::from(":root { --accent: #4a8cff; --pad: 4px }\n");
    for i in 0..499 {
        let sel = match i % 10 {
            0..=3 => format!(".c{}", i % 120),
            4 => format!(".p{} .c{}", i % 30, i % 120),
            5 => format!("{} > .c{}:hover", tags[i % tags.len()], i % 120),
            6 => format!("#id{}", i % 60),
            7 => tags[i % tags.len()].to_string(),
            8 => format!("{} {}", tags[(i + 1) % tags.len()], tags[i % tags.len()]),
            _ => format!("[data-k{}]", i % 20),
        };
        writeln!(css, "{sel} {{ prop{}: var(--pad, 1px) {i}; other{}: {i} }}", i % 25, i % 7).unwrap();
    }
    let ix = index(&[&css]);

    let mut t = Tree::new();
    let mut parent = t.add(None, "window", Some("root"), "p1 p2");
    for d in 0..6 {
        parent = t.add(Some(parent), tags[d % tags.len()], None, &format!("p{d} c{}", d * 7));
    }
    let el = t.add(Some(parent), "button", Some("id7"), "c3 c17 c42 btn");
    t.set_attr(el, "data-k3", "");
    t.nodes[el].state = state::HOVER;

    let root = ix.cascade(t.el(0), (1024.0, 768.0), &[], &Vars::new());
    let inline = parse_declarations("width: 10px").unwrap();
    let n = 200_000;
    let mut total = 0;
    let start = Instant::now();
    for _ in 0..n {
        let c = ix.cascade(t.el(el), (1024.0, 768.0), &inline, &root.vars);
        total += c.declarations.len();
    }
    let per = start.elapsed() / n;
    let sample = ix.cascade(t.el(el), (1024.0, 768.0), &inline, &root.vars);
    println!(
        "cascade with {} rules: {per:?} per element ({} declarations, checksum {total})",
        parse_stylesheet(&css).unwrap().rules.len(),
        sample.declarations.len()
    );
}

// ---- CSS-wide keywords, revert-layer, all, !important --------------------------------------

#[test]
fn revert_layer_goes_back_one_layer() {
    let one = |css: &str, inline: &str| {
        let f = fixture();
        let c = cascade(&index(&[css]), &f.t, f.main, inline, &Vars::new());
        get(&c, "color").map(str::to_string)
    };
    // the layer before
    assert_eq!(one("@layer a, b; @layer a { .panel { color: red } } @layer b { .panel { color: revert-layer } }", "").as_deref(), Some("red"));
    // from no layer to the last layer
    assert_eq!(one("@layer a { .panel { color: red } } #main { color: revert-layer }", "").as_deref(), Some("red"));
    // in the same layer a rule before does not count
    assert_eq!(one("@layer a { .panel { color: red } #main { color: revert-layer } }", "").as_deref(), Some("revert"));
    // no layer left: revert
    assert_eq!(one("#main { color: revert-layer }", "").as_deref(), Some("revert"));
    // twice: back two layers
    assert_eq!(one("@layer a, b, c; @layer a { .panel { color: red } } @layer b { .panel { color: revert-layer } } @layer c { #main { color: revert-layer } }", "").as_deref(), Some("red"));
    // !important layers count the other way round: a wins, and its revert-layer goes back to b
    assert_eq!(one("@layer a, b; @layer a { .panel { color: red !important } } @layer b { .panel { color: blue !important } }", "").as_deref(), Some("red"));
    assert_eq!(one("@layer a, b; @layer a { .panel { color: revert-layer !important } } @layer b { .panel { color: blue !important } }", "").as_deref(), Some("blue"));
    // the style attribute is a step of its own above the rules
    assert_eq!(one("@layer a { .panel { color: red } } #main { color: green }", "color: revert-layer").as_deref(), Some("green"));
}

#[test]
fn shorthands_pass_revert_layer_to_their_longhands() {
    let f = fixture();
    let ix = index(&["@layer a { .panel { flex: 2 } } .panel { flex: revert-layer }"]);
    let c = cascade(&ix, &f.t, f.main, "", &Vars::new());
    assert_eq!(get(&c, "flex-grow"), Some("2"));
    let ix = index(&[".panel { flex: REVERT }"]);
    let c = cascade(&ix, &f.t, f.main, "", &Vars::new());
    assert_eq!(get(&c, "flex-grow"), Some("REVERT"), "keywords in any case");
}

#[test]
fn important_in_keyframes_is_dropped() {
    let sheet = parse_stylesheet("@keyframes k { from { width: 1px !important; height: 2px } to { width: 3px } }").unwrap();
    let frames = &sheet.keyframes[0].frames;
    assert_eq!(frames[0].1.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["height"]);
    assert_eq!(frames[1].1.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["width"]);
}

#[test]
fn all_sets_every_property_before_it() {
    let f = fixture();
    let ix = index(&[".panel { color: red; gap: 2px; direction: rtl; --x: 1 } #main { all: unset; padding: 3px }"]);
    let c = cascade(&ix, &f.t, f.main, "", &Vars::new());
    // `all` comes first: the declarations after it win over it
    assert_eq!(c.declarations.first().map(|(n, v)| (n.as_str(), v.as_str())), Some(("all", "unset")));
    assert_eq!(get(&c, "color"), None);
    assert_eq!(get(&c, "gap"), None);
    assert_eq!(get(&c, "padding"), Some("3px"));
    // direction and the custom properties stay
    assert_eq!(get(&c, "direction"), Some("rtl"));
    assert_eq!(c.vars.get("--x").map(String::as_str), Some("1"));
    // an !important declaration wins over a normal all
    let ix = index(&[".panel { color: red !important } #main { all: initial }"]);
    let c = cascade(&ix, &f.t, f.main, "", &Vars::new());
    assert_eq!(get(&c, "color"), Some("red"));
    assert_eq!(c.important, ["color"]);
    // all: revert-layer goes back to the layer before
    let ix = index(&["@layer a { .panel { all: initial } } #main { all: revert-layer }"]);
    let c = cascade(&ix, &f.t, f.main, "", &Vars::new());
    assert_eq!(get(&c, "all"), Some("initial"));
}

#[test]
fn important_winners_come_last_and_are_named() {
    let f = fixture();
    let ix = index(&[".panel { width: 70px !important; color: red } #main { width: 5px; gap: 1px }"]);
    let c = cascade(&ix, &f.t, f.main, "width: 10px", &Vars::new());
    assert_eq!(c.declarations.last().map(|(n, v)| (n.as_str(), v.as_str())), Some(("width", "70px")));
    assert_eq!(c.important, ["width"]);
}

#[test]
fn css_wide_keywords_on_custom_properties() {
    let f = fixture();
    let css = "@property --len { syntax: '<length>'; inherits: false; initial-value: 3px }
        :root { --a: 1px; --b: 2px; --len: 9px }
        #main { --a: initial; --b: inherit; --c: unset; --len: initial; width: var(--a, 7px); height: var(--nope, inherit) }";
    let ix = index(&[css]);
    let root = cascade(&ix, &f.t, f.root, "", &Vars::new());
    let mut parent = root.vars.clone();
    parent.insert("--c".into(), "4px".into());
    let c = cascade(&ix, &f.t, f.main, "", &parent);
    // initial: the guaranteed-invalid value, so the fallback is used
    assert_eq!(c.vars.get("--a"), None);
    assert_eq!(get(&c, "width"), Some("7px"));
    assert_eq!(c.vars.get("--b").map(String::as_str), Some("2px"));
    assert_eq!(c.vars.get("--c").map(String::as_str), Some("4px"), "unset inherits");
    assert_eq!(c.vars.get("--len").map(String::as_str), Some("3px"), "a registered property: its initial value");
    // a keyword from a var() fallback is the keyword
    assert_eq!(get(&c, "height"), Some("inherit"));
}

/// A rule that needs a name no element of the document has is not tested,
/// and the result is the same.
#[test]
fn rules_that_need_a_name_no_element_has_are_left_out() {
    let css = r#"
        .btn { a: 1 }
        .absent .btn { b: 1 }
        #nobody > button { c: 1 }
        box[open] .btn { d: 1 }
        box[closed] .btn { e: 1 }
        .panel:has(.title) .btn { f: 1 }
        .panel:has(.ghost) .btn { g: 1 }
        :is(.panel) > :where(.btn) { h: 1 }
        :is(.nowhere) > button { i: 1 }
        .btn:not(.ghost) { j: 1 }
        grid button { k: 1 }
        .side ~ .absent, button { l: 1 }
        :is(.absent, .panel) button { m: 1 }
    "#;
    let ix = StyleIndex::new(&[parse_stylesheet(css).unwrap()]);
    let names = |t: &Tree, i: usize| -> Vec<String> {
        let mut v: Vec<String> = ix.cascade(t.el(i), (0.0, 0.0), &[], &Vars::new()).declarations.into_iter().map(|d| d.0).collect();
        v.sort();
        v
    };
    let plain = fixture();
    let mut knows = fixture();
    knows.t.knows_names = true;
    for i in 0..plain.t.nodes.len() {
        assert_eq!(names(&plain.t, i), names(&knows.t, i), "element {i}");
    }
    assert_eq!(names(&knows.t, knows.b1), ["a", "d", "f", "h", "j", "l", "m"]);
    // the rules that can match nothing here are marked (2), once for the
    // document: later elements ask for no name again
    let dead = knows.t.rule_states.borrow().iter().filter(|s| **s == 2).count();
    // (`.side ~ .absent` is found by the class `absent`: never looked at)
    assert_eq!(dead, 6, "b, c, e, g, i and k");
    let asked = knows.t.names_asked.get();
    names(&knows.t, knows.b2);
    // (one question: the argument of the `:has()` that is matched)
    assert_eq!(knows.t.names_asked.get(), asked + 1, "the states of the rules are kept");
}
