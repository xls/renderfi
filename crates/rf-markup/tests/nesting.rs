//! CSS nesting: `&`, nested rules and nested at-rules.

use rf_markup::{Media, MediaQuery, Stylesheet, parse_stylesheet, parse_stylesheet_partial};

fn sheet(src: &str) -> Stylesheet {
    parse_stylesheet(src).unwrap_or_else(|e| panic!("unexpected errors: {e:#?}"))
}

/// Each rule as `selectors { name: value; ... }`, with the specificity.
fn rules(s: &Stylesheet) -> Vec<String> {
    s.rules
        .iter()
        .map(|r| {
            let sels: Vec<String> = r.selectors.iter().map(|s| format!("{s} {:?}", s.specificity)).collect();
            let decls: Vec<String> = r.declarations.iter().map(|d| format!("{}: {}", d.name, d.value)).collect();
            format!("{} {{ {} }}", sels.join(", "), decls.join("; "))
        })
        .collect()
}

#[test]
fn ampersand_and_implicit_descendant() {
    let s = sheet(".a { color: red; &:hover { color: blue } .b { x: 1 } > .c { x: 2 } & + & { x: 3 } }");
    assert_eq!(
        rules(&s),
        [
            ".a (0, 1, 0) { color: red }",
            ".a:hover (0, 2, 0) { color: blue }",
            ".a .b (0, 2, 0) { x: 1 }",
            ".a > .c (0, 2, 0) { x: 2 }",
            ".a + .a (0, 2, 0) { x: 3 }",
        ]
    );
}

#[test]
fn nested_rules_with_a_type_selector_and_deeper_nesting() {
    let s = sheet("nav { ul { li { a { x: 1 } } } }");
    assert_eq!(rules(&s), ["nav (0, 0, 1) {  }", "nav ul (0, 0, 2) {  }", "nav ul li (0, 0, 3) {  }", "nav ul li a (0, 0, 4) { x: 1 }"]);
}

#[test]
fn parent_lists_count_as_is() {
    // `&` is `:is(.a, #b)`: the specificity of the most specific one
    let s = sheet(".a, #b { .c { x: 1 } }");
    assert_eq!(rules(&s)[1], ".a .c (1, 1, 0), #b .c (1, 1, 0) { x: 1 }");
    // an `&` not at the start of a complex parent stays :is()
    let s = sheet(".p .q { .x & { x: 1 } }");
    assert_eq!(rules(&s)[1], ".x :is(.p .q) (0, 3, 0) { x: 1 }");
    // a parent of one compound is written in place
    let s = sheet("button:hover { .x & { x: 1 } }");
    assert_eq!(rules(&s)[1], ".x button:hover (0, 2, 1) { x: 1 }");
    let s = sheet(".a, .b { .x & { x: 1 } }");
    assert_eq!(rules(&s)[1], ".x :is(.a, .b) (0, 2, 0) { x: 1 }");
}

#[test]
fn declarations_after_nested_rules_keep_their_order() {
    let s = sheet(".a { color: red; .b { x: 1 } color: blue }");
    assert_eq!(rules(&s), [".a (0, 1, 0) { color: red }", ".a .b (0, 2, 0) { x: 1 }", ".a (0, 1, 0) { color: blue }"]);
}

#[test]
fn nested_media_supports_and_layer() {
    let s = sheet(".a { color: red; @media (min-width: 600px) { color: blue; .b { x: 1 } } @supports (display: grid) { display: grid } @layer base { y: 2 } }");
    let r = rules(&s);
    assert_eq!(r, [".a (0, 1, 0) { color: red }", ".a (0, 1, 0) { color: blue }", ".a .b (0, 2, 0) { x: 1 }", ".a (0, 1, 0) { display: grid }", ".a (0, 1, 0) { y: 2 }"]);
    assert_eq!(s.rules[1].media, Some(Media::Query(MediaQuery { min_width: Some(600.0), ..MediaQuery::default() })));
    assert_eq!(s.rules[2].media, s.rules[1].media);
    assert!(s.rules[3].at.as_ref().unwrap().supports.is_some());
    assert_eq!(s.rules[4].at.as_ref().unwrap().layer.as_deref(), Some("base"));
    assert!(s.layers.iter().any(|l| l == "base"));
}

#[test]
fn media_inside_media() {
    let s = sheet("@media (min-width: 100px) { @media (max-width: 200px) { .a { x: 1 } } }");
    assert_eq!(s.rules[0].media, Some(Media::Query(MediaQuery { min_width: Some(100.0), max_width: Some(200.0), ..MediaQuery::default() })));
}

#[test]
fn custom_property_with_braces_is_a_declaration() {
    let s = sheet(".a { --x: { a: b }; color: red }");
    assert_eq!(rules(&s), [".a (0, 1, 0) { --x: { a: b }; color: red }"]);
}

#[test]
fn errors() {
    let (s, e) = parse_stylesheet_partial(".a { & %x { x: 1 } color: red }");
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(e[0].message.ends_with("the rule was skipped"), "{}", e[0].message);
    assert_eq!(rules(&s), [".a (0, 1, 0) {  }", ".a (0, 1, 0) { color: red }"]);
    // `&` outside of a rule
    let (_, e) = parse_stylesheet_partial("& .a { x: 1 }");
    assert_eq!(e.len(), 1);
}

#[test]
fn scope_rules() {
    let s = sheet("@scope (.card) { padding: 4px; .title { x: 1 } :scope > .foot { y: 2 } }");
    assert_eq!(rules(&s), [".card (0, 1, 0) { padding: 4px }", ".card .title (0, 2, 0) { x: 1 }", ".card > .foot (0, 2, 0) { y: 2 }"]);
    // the lower limit: a condition on the last compound, no specificity
    let s = sheet("@scope (.card) to (.body) { .t { x: 1 } }");
    assert_eq!(rules(&s), [".card .t (0, 2, 0) { x: 1 }"]);
    assert!(matches!(s.rules[0].selectors[0].parts[1].pseudo.last(), Some(rf_markup::PseudoClass::InScope(_))));
    let (_, e) = parse_stylesheet_partial("@scope (.card) to .body { .t { x: 1 } }");
    assert!(e[0].message.contains("lower limit of @scope needs a selector"), "{}", e[0].message);
    let (_, e) = parse_stylesheet_partial("@scope { .t { x: 1 } }");
    assert!(e[0].message.contains("@scope needs a selector"));
}
