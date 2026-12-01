//! Scoped styles of components: `:host`, `::part()`, and rules that see
//! only their own scope.

mod common;

use common::Tree;
use rf_markup::{StyleIndex, Vars, matches, matches_in_scope, parse_document, parse_selectors, parse_stylesheet};

/// The scope of the `card` component in these tests.
const CARD: u32 = 7;

/// page.panel
///   card.big (a component: scope CARD)
///     box.title     (inside the card)
///     box.body      (inside the card)
///       text.note   (the page's child, put in the card's slot)
///     text.sub [part=subtitle] (inside the card)
///   text.note       (the page's own)
struct Page {
    t: Tree,
    page: usize,
    card: usize,
    title: usize,
    slotted: usize,
    sub: usize,
    note: usize,
}

fn page() -> Page {
    let mut t = Tree::new();
    let page = t.add(None, "page", None, "panel");
    let card = t.add(Some(page), "card", None, "big");
    t.nodes[card].type_scope = CARD;
    let title = t.add(Some(card), "box", None, "title");
    let body = t.add(Some(card), "box", None, "body");
    let slotted = t.add(Some(body), "text", None, "note");
    let sub = t.add(Some(card), "text", None, "sub");
    t.set_attr(sub, "part", "subtitle");
    for i in [title, body, sub] {
        t.nodes[i].host = Some(card);
    }
    let note = t.add(Some(page), "text", None, "note");
    Page { t, page, card, title, slotted, sub, note }
}

fn m(sel: &str, t: &Tree, i: usize, scope: u32) -> bool {
    parse_selectors(sel).unwrap().iter().any(|s| matches_in_scope(s, t.el(i), scope))
}

#[test]
fn document_rules_do_not_see_inside_components() {
    let p = page();
    assert!(m(".panel .note", &p.t, p.note, 0));
    // the slotted text is the page's: its parent, for the page, is the card
    assert!(m(".panel .note", &p.t, p.slotted, 0));
    assert!(m("card > .note", &p.t, p.slotted, 0));
    assert!(!m(".body > .note", &p.t, p.slotted, 0));
    // the card's inside is not the page's
    assert!(!m(".title", &p.t, p.title, 0));
    assert!(!m("text", &p.t, p.sub, 0));
    assert!(m("card.big", &p.t, p.card, 0));
    // :host means nothing in a document sheet
    assert!(!m(":host", &p.t, p.card, 0));
}

#[test]
fn scoped_rules_see_only_their_component() {
    let p = page();
    assert!(m(".title", &p.t, p.title, CARD));
    assert!(m(":host > .title", &p.t, p.title, CARD));
    assert!(m(":host(.big) .title", &p.t, p.title, CARD));
    assert!(!m(":host(.small) .title", &p.t, p.title, CARD));
    // the page and the slotted children are outside
    assert!(!m(".note", &p.t, p.note, CARD));
    assert!(!m(".note", &p.t, p.slotted, CARD));
    assert!(!m("box", &p.t, p.card, CARD));
    // nothing above the component node exists for its rules
    assert!(!m(".panel .title", &p.t, p.title, CARD));
    assert!(!m(".panel :host", &p.t, p.card, CARD));
    assert!(m(":host", &p.t, p.card, CARD));
    assert!(m(":host(card)", &p.t, p.card, CARD));
    assert!(!m(":host", &p.t, p.card, CARD + 1));
}

#[test]
fn parts_are_styled_from_outside() {
    let p = page();
    assert!(m("card::part(subtitle)", &p.t, p.sub, 0));
    assert!(m(".panel card.big::part(subtitle)", &p.t, p.sub, 0));
    assert!(m("::part(subtitle)", &p.t, p.sub, 0));
    assert!(!m("card::part(title)", &p.t, p.sub, 0));
    assert!(!m("box::part(subtitle)", &p.t, p.sub, 0));
    // from inside the card, the part is a plain node
    assert!(!m("::part(subtitle)", &p.t, p.sub, CARD));
    assert!(!m("::part(subtitle)", &p.t, p.title, 0));
}

#[test]
fn unscoped_matching_finds_everything() {
    let p = page();
    let any = |sel: &str, i: usize| parse_selectors(sel).unwrap().iter().any(|s| matches(s, p.t.el(i)));
    assert!(any(".panel .title", p.title));
    assert!(any(".body > .note", p.slotted));
    assert!(any(":host", p.card));
    assert!(!any(":host", p.page));
    assert!(any("card::part(subtitle)", p.sub));
}

#[test]
fn host_and_part_parse_and_print() {
    let s = parse_selectors(":host(.big:hover) > .title, card::part(subtitle)").unwrap();
    assert!(s[0].parts[0].host);
    assert_eq!(s[0].parts[0].classes, ["big"]);
    assert_eq!(s[0].specificity, (0, 4, 0));
    assert_eq!(s[1].parts[0].part.as_deref(), Some("subtitle"));
    assert_eq!(s[1].specificity, (0, 0, 2));
    assert_eq!(s[0].to_string(), ".big:hover:host > .title");
    assert_eq!(parse_selectors(&s[0].to_string()).unwrap()[0], s[0]);
    assert_eq!(s[1].to_string(), "card::part(subtitle)");
    for bad in ["card::part(subtitle) text", "::part(a).x", "::spelling-error", "card::part(a)::before", ":host(:host)", "::part()"] {
        assert!(parse_selectors(bad).is_err(), "{bad}");
    }
}

/// Outside rules win over `:host` rules, `::part` wins over the inside's own rules.
#[test]
fn cascade_layers_put_the_outside_first() {
    let p = page();
    let doc = parse_stylesheet("card { padding: 1 } card::part(subtitle) { color: red }").unwrap();
    let mut scoped = parse_stylesheet(":host(.big) { padding: 9; margin: 3 } .sub.sub.sub { color: blue }").unwrap();
    scoped.scope = CARD;
    let ix = StyleIndex::new(&[doc, scoped]);
    let get = |i: usize, name: &str| {
        let c = ix.cascade(p.t.el(i), (800.0, 600.0), &[], &Vars::new());
        c.declarations.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
    };
    assert_eq!(get(p.card, "padding").as_deref(), Some("1"));
    assert_eq!(get(p.card, "margin").as_deref(), Some("3"));
    assert_eq!(get(p.sub, "color").as_deref(), Some("red"));
    assert_eq!(get(p.note, "color"), None);
}

#[test]
fn scoped_style_and_component_links_parse() {
    let d = parse_document(
        r#"<box>
             <link rel="component" href="ui/card.rfml"/>
             <link rel="component" href="https://x.org/w/badge.rfml?v=2" name="Pill"/>
             <component name="row" scoped><style scoped>:host { gap: 4 }</style><text/></component>
             <style>.a { width: 1 }</style>
           </box>"#,
    )
    .unwrap();
    assert_eq!(d.component_links.len(), 2);
    assert_eq!(d.component_links[0].component_name(), "card");
    assert_eq!(d.component_links[1].component_name(), "pill");
    assert_eq!(d.component_links[1].href, "https://x.org/w/badge.rfml?v=2");
    assert_eq!(d.stylesheets.len(), 2);
    let comp = d.nodes.iter().position(|n| n.tag() == Some("component")).unwrap();
    assert_eq!(d.scoped, [(0, comp)]);
    let e = parse_document("<box><style scoped>.a{}</style></box>").unwrap_err();
    assert!(e[0].message.contains("inside a <component>"), "{e:?}");
}
