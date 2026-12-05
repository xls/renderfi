//! Byte spans (`ParseOptions::spans`) and the mode media feature.

use rf_markup::{MatchedRule, MediaEnv, Mode, ParseOptions, Span, StyleIndex, parse_document, parse_document_with, parse_media_query, parse_stylesheet, parse_stylesheet_with};

mod common;
use common::El;

const SPANS: ParseOptions = ParseOptions { spans: true, html: false, bindings: false, values: None, defer_flow: false };

fn text(src: &str, s: Span) -> &str {
    &src[s.range()]
}

#[test]
fn no_spans_unless_asked() {
    assert!(parse_document("<box a=\"1\"><style>.a { x: 1 }</style></box>").unwrap().spans.is_none());
    let doc = parse_document("<box><style>.a { x: 1 }</style></box>").unwrap();
    assert!(doc.stylesheets[0].spans.is_none());
    assert!(parse_stylesheet(".a { color: red }").unwrap().spans.is_none());
}

#[test]
fn rule_and_declaration_spans() {
    let src = "/* c */\n.a > text ,\n #b {\n  color : red ;\n  width: 10px !important;margin:0 }\n\n@media (min-width: 5px) {\n  box { --v: 1 2 ; }\n}\nbad { ;;; }\n";
    let (sheet, diags) = parse_stylesheet_with(src, SPANS);
    assert!(diags.is_empty(), "{diags:?}");
    let spans = sheet.spans.as_ref().unwrap();
    assert_eq!(spans.rules.len(), sheet.rules.len());
    let r0 = spans.rules[0];
    assert_eq!(text(src, r0.selectors), ".a > text ,\n #b");
    assert!(text(src, r0.rule).starts_with(".a > text") && text(src, r0.rule).ends_with("margin:0 }"));
    assert_eq!(text(src, r0.block), "\n  color : red ;\n  width: 10px !important;margin:0 ");
    let d: Vec<(&str, &str)> = spans.decls_of(0).iter().map(|d| (text(src, d.decl), text(src, d.value))).collect();
    assert_eq!(d, [("color : red ;", "red"), ("width: 10px !important;", "10px"), ("margin:0 ", "0")]);
    // inside @media, and a rule with no declarations
    assert_eq!(text(src, spans.rules[1].selectors), "box");
    assert_eq!(spans.decls_of(1).iter().map(|d| text(src, d.value)).collect::<Vec<_>>(), ["1 2"]);
    assert_eq!(text(src, spans.rules[2].rule), "bad { ;;; }");
    assert!(spans.decls_of(2).is_empty());
    // the spans say where the parsed values are
    for (i, rule) in sheet.rules.iter().enumerate() {
        for (decl, span) in rule.declarations.iter().zip(spans.decls_of(i)) {
            assert_eq!(decl.value, text(src, span.value));
            assert!(text(src, span.decl).starts_with(&decl.name));
        }
    }
}

#[test]
fn bad_rules_keep_the_spans_in_step() {
    let src = ".a { color: red }\n..bad { x: 1 }\n.b { 1x: 2; width: 3 }";
    let (sheet, diags) = parse_stylesheet_with(src, SPANS);
    assert!(!diags.is_empty());
    let spans = sheet.spans.as_ref().unwrap();
    assert_eq!((sheet.rules.len(), spans.rules.len()), (2, 2));
    assert_eq!(text(src, spans.rules[1].selectors), ".b");
    assert_eq!(text(src, spans.decls_of(1)[0].decl), "width: 3 ");
}

#[test]
fn element_and_attribute_spans() {
    let src = "<box id=\"root\" open>\n  <text class='t' v={a.b}>Hi &amp; you</text> tail\n  <input/>\n  <style>.t { color: red }</style>\n</box>";
    let doc = parse_document_with(src, SPANS).unwrap();
    let spans = doc.spans.as_ref().unwrap();
    assert_eq!(spans.nodes.len(), doc.nodes.len());
    let find = |tag: &str| doc.nodes.iter().position(|n| n.tag() == Some(tag)).unwrap();
    let root = find("box");
    assert_eq!(text(src, spans.nodes[root].node), src);
    assert_eq!(text(src, spans.nodes[root].open), "<box id=\"root\" open>");
    let a: Vec<(&str, &str)> = spans.attrs_of(root).iter().map(|a| (text(src, a.attr), text(src, a.value))).collect();
    assert_eq!(a, [("id=\"root\"", "root"), ("open", "")]);
    let t = find("text");
    assert_eq!(text(src, spans.nodes[t].node), "<text class='t' v={a.b}>Hi &amp; you</text>");
    let a: Vec<(&str, &str)> = spans.attrs_of(t).iter().map(|a| (text(src, a.attr), text(src, a.value))).collect();
    assert_eq!(a, [("class='t'", "t"), ("v={a.b}", "a.b")]);
    let input = find("input");
    assert_eq!(text(src, spans.nodes[input].node), "<input/>");
    assert_eq!(spans.nodes[input].node, spans.nodes[input].open);
    // text runs: from the first to the last char that is not white space
    let texts: Vec<&str> = doc.nodes.iter().enumerate().filter(|(_, n)| n.text().is_some_and(|t| !t.trim().is_empty())).map(|(i, _)| text(src, spans.nodes[i].node)).collect();
    assert_eq!(texts, ["Hi &amp; you", "tail"]);
    // a <style> block's rules are placed in the markup file
    let sheet = &doc.stylesheets[0];
    let s = sheet.spans.as_ref().unwrap();
    assert_eq!(text(src, s.rules[0].rule), ".t { color: red }");
    assert_eq!(text(src, s.decls_of(0)[0].value), "red");
}

#[test]
fn appended_sheets_keep_spans_and_files() {
    let (a, _) = parse_stylesheet_with(".a { x: 1 }", SPANS);
    let plain = parse_stylesheet(".p { y: 2 } .q { z: 3 }").unwrap();
    let (b, _) = parse_stylesheet_with(".b { w: 4; v: 5 }", SPANS);
    let mut all = rf_markup::Stylesheet::default();
    all.append(&a, Some("a.css"));
    all.append(&plain, None);
    all.append(&b, Some("b.css"));
    let spans = all.spans.as_ref().unwrap();
    assert_eq!((all.rules.len(), spans.rules.len()), (4, 4));
    assert_eq!([spans.file_of(0), spans.file_of(1), spans.file_of(2), spans.file_of(3)], [Some("a.css"), None, None, Some("b.css")]);
    assert_eq!(spans.decls_of(0).len(), 1);
    assert!(spans.decls_of(1).is_empty() && spans.decls_of(2).is_empty());
    assert_eq!(spans.decls_of(3).len(), 2);
    assert_eq!(&".b { w: 4; v: 5 }"[spans.decls_of(3)[1].value.range()], "5");
}

/// The one list of bounds of a condition.
fn leaf(src: &str) -> rf_markup::MediaQuery {
    match parse_media_query(src).unwrap() {
        rf_markup::Media::Query(q) => q,
        m => panic!("{src}: {m:?}"),
    }
}

fn never(src: &str) -> bool {
    parse_media_query(src).unwrap() == rf_markup::Media::Or(Vec::new())
}

#[test]
fn mode_media_feature() {
    let q = leaf("(renderfi-mode: editor)");
    assert_eq!(q.mode, Some(Mode::Editor));
    let q = leaf("screen and (min-width: 600px) and (renderfi-mode: Debug)");
    assert_eq!((q.min_width, q.mode), (Some(600.0), Some(Mode::Debug)));
    assert_eq!(q.to_string(), "(min-width: 600px) and (renderfi-mode: debug)");
    assert!(parse_media_query("(renderfi-mode: fast)").unwrap_err().message.contains("release, debug or editor"));
    assert!(never("(renderfi-mode: debug) and (renderfi-mode: release)"));
}

#[test]
fn index_keeps_only_the_rules_of_its_mode() {
    let css = "box { a: all }
        @media (renderfi-mode: release) { box { m: release } }
        @media (renderfi-mode: debug) { box { m: debug; d: yes } }
        @media (renderfi-mode: editor) { box { m: editor; e: yes } }
        @media (renderfi-mode: debug) and (min-width: 500px) { box { wide: yes } }";
    let sheets = [parse_stylesheet(css).unwrap()];
    let mut tree = common::Tree::new();
    let node = tree.add(None, "box", None, "");
    let el: El = tree.el(node);
    let values = |mode: Mode, width: f32| {
        let c = StyleIndex::for_mode(&sheets, mode).cascade(el, (width, 100.0), &[], &Default::default());
        c.declarations.iter().map(|(n, v)| format!("{n}={v}")).collect::<Vec<_>>().join(" ")
    };
    assert_eq!(values(Mode::Release, 800.0), "a=all m=release");
    assert_eq!(values(Mode::Debug, 100.0), "a=all d=yes m=debug");
    assert_eq!(values(Mode::Debug, 800.0), "a=all d=yes m=debug wide=yes");
    // the editor is also debug: both blocks hold, the later one wins
    assert_eq!(values(Mode::Editor, 100.0), "a=all d=yes e=yes m=editor");
    // `new` is the release index
    let c = StyleIndex::new(&sheets).cascade(el, (800.0, 100.0), &[], &Default::default());
    assert_eq!(c.declarations.len(), 2);
    // matched rules name their place in the sheets
    let m = StyleIndex::for_mode(&sheets, Mode::Debug).matched_rules(el, (100.0, 100.0));
    assert_eq!(m, [MatchedRule { sheet: 0, rule: 0 }, MatchedRule { sheet: 0, rule: 2 }]);
}

#[test]
fn reduced_motion_media_feature() {
    let q = leaf("(prefers-reduced-motion: reduce)");
    assert_eq!(q.reduced_motion, Some(true));
    let q = leaf("(min-width: 600px) and (prefers-reduced-motion: No-Preference)");
    assert_eq!((q.min_width, q.reduced_motion), (Some(600.0), Some(false)));
    assert_eq!(q.to_string(), "(min-width: 600px) and (prefers-reduced-motion: no-preference)");
    assert!(parse_media_query("(prefers-reduced-motion: less)").unwrap_err().message.contains("reduce or no-preference"));
    assert!(never("(prefers-reduced-motion: reduce) and (prefers-reduced-motion: no-preference)"));
    // it asks about the user, not about a container
    let (_, errors) = parse_stylesheet_with("@container (prefers-reduced-motion: reduce) { box { a: 1 } }", ParseOptions::default());
    assert!(!errors.is_empty());
}

#[test]
fn index_keeps_only_the_rules_of_its_motion_setting() {
    let css = "box { a: all }
        @media (prefers-reduced-motion: reduce) { box { m: reduce } }
        @media (prefers-reduced-motion: no-preference) { box { m: full } }";
    let sheets = [parse_stylesheet(css).unwrap()];
    let mut tree = common::Tree::new();
    let node = tree.add(None, "box", None, "");
    let el: El = tree.el(node);
    let values = |reduced_motion: bool| {
        let env = MediaEnv { mode: Mode::Release, reduced_motion, ..MediaEnv::default() };
        let c = StyleIndex::for_env(&sheets, env).cascade(el, (800.0, 100.0), &[], &Default::default());
        c.declarations.iter().map(|(n, v)| format!("{n}={v}")).collect::<Vec<_>>().join(" ")
    };
    assert_eq!(values(true), "a=all m=reduce");
    assert_eq!(values(false), "a=all m=full");
}
