use rf_markup::{
    AttrMatch, Combinator, Compound, Declaration, Diagnostic, MediaQuery, Pos, PseudoClass, Stylesheet,
    parse_declarations, parse_selectors, parse_stylesheet, parse_stylesheet_partial,
};

fn sheet(src: &str) -> Stylesheet {
    parse_stylesheet(src).unwrap_or_else(|e| panic!("unexpected errors: {e:#?}"))
}

fn partial(src: &str) -> (Stylesheet, Vec<Diagnostic>) {
    let r = parse_stylesheet_partial(src);
    assert!(!r.1.is_empty(), "expected errors");
    r
}

fn decls(d: &[Declaration]) -> Vec<(&str, &str, bool)> {
    d.iter().map(|d| (d.name.as_str(), d.value.as_str(), d.important)).collect()
}

fn sel_err(src: &str) -> String {
    parse_selectors(src).expect_err("expected an error").message
}

fn pos(line: u32, col: u32) -> Pos {
    Pos { line, col }
}

// ---- rules & declarations ------------------------------------------------------

#[test]
fn basic_rules() {
    let s = sheet("box.a > text, #b { Color: red; WIDTH : 10px }\n.c{x:1}");
    assert_eq!(s.rules.len(), 2);
    let r = &s.rules[0];
    assert_eq!(r.selectors.len(), 2);
    assert_eq!(r.pos, pos(1, 1));
    assert_eq!(decls(&r.declarations), vec![("color", "red", false), ("width", "10px", false)]);
    assert_eq!(r.declarations[1].pos, pos(1, 32));
    assert_eq!(r.media, None);
    assert_eq!(s.rules[1].pos, pos(2, 1));
    assert_eq!(decls(&s.rules[1].declarations), vec![("x", "1", false)]);
}

#[test]
fn comments_everywhere() {
    let s = sheet("/* a */ .a /* b */ { /* c */ color /* d */ : /* e */ red /* f */ ; /* g */ }");
    assert_eq!(s.rules[0].selectors[0].parts[0].classes, vec!["a"]);
    assert_eq!(decls(&s.rules[0].declarations), vec![("color", "red", false)]);
}

#[test]
fn empty_rule_and_missing_semicolon_at_end() {
    let s = sheet(".a {} .b { x: 1; ; y: 2 }");
    assert!(s.rules[0].declarations.is_empty());
    assert_eq!(decls(&s.rules[1].declarations), vec![("x", "1", false), ("y", "2", false)]);
}

#[test]
fn important() {
    let s = sheet(".a { a: red !important; b: 1px solid ! IMPORTANT ; c: x!important }");
    assert_eq!(decls(&s.rules[0].declarations), vec![("a", "red", true), ("b", "1px solid", true), ("c", "x", true)]);
}

#[test]
fn strings_and_nested_brackets() {
    let s = sheet(r#".a { content: "a;}b" ; font: 'x\'y'; width: calc(100% - (2 * 3px)); grid: [a] 1fr [b] }"#);
    assert_eq!(
        decls(&s.rules[0].declarations),
        vec![
            ("content", "\"a;}b\"", false),
            ("font", r#"'x\'y'"#, false),
            ("width", "calc(100% - (2 * 3px))", false),
            ("grid", "[a] 1fr [b]", false),
        ]
    );
}

#[test]
fn custom_properties() {
    let s = sheet(":root { --Main-Color: #fff; --list: f(a;b) [c;d] {e;f}; --empty:; --bang: a!b; --i: 1 !important }");
    assert_eq!(
        decls(&s.rules[0].declarations),
        vec![
            ("--Main-Color", "#fff", false),
            ("--list", "f(a;b) [c;d] {e;f}", false),
            ("--empty", "", false),
            ("--bang", "a!b", false),
            ("--i", "1", true),
        ]
    );
}

#[test]
fn media_blocks() {
    let s = sheet(
        "@media (min-width: 600px) and (max-width: 1200.5px) { .a { x: 1 } .b { y: 2 } }\n\
         .c { z: 3 }\n\
         @MEDIA screen and (max-height: 400px) and (min-height: 0) { .d {} }\n\
         @media all { .e {} }",
    );
    assert_eq!(s.rules.len(), 5);
    let mq = MediaQuery { min_width: Some(600.0), max_width: Some(1200.5), ..MediaQuery::default() };
    assert_eq!(s.rules[0].media, Some(mq));
    assert_eq!(s.rules[1].media, Some(mq));
    assert_eq!(s.rules[2].media, None);
    assert_eq!(
        s.rules[3].media,
        Some(MediaQuery { max_height: Some(400.0), min_height: Some(0.0), ..MediaQuery::default() })
    );
    assert_eq!(s.rules[4].media, Some(MediaQuery::default()));
}

#[test]
fn media_matching_is_inclusive() {
    let mq = MediaQuery { min_width: Some(600.0), max_width: Some(1200.0), ..MediaQuery::default() };
    assert!(mq.matches((600.0, 1.0)));
    assert!(mq.matches((1200.0, 1.0)));
    assert!(!mq.matches((599.9, 1.0)));
    assert!(!mq.matches((1200.1, 1.0)));
    assert!(MediaQuery::default().matches((0.0, 0.0)));
}

#[test]
fn parse_declarations_inline() {
    let d = parse_declarations("width: 10; color: red !important;; --x: 1").unwrap();
    assert_eq!(decls(&d), vec![("width", "10", false), ("color", "red", true), ("--x", "1", false)]);
    assert_eq!(d[1].pos, pos(1, 12));
    assert!(parse_declarations("").unwrap().is_empty());
}

// ---- recovery & errors -----------------------------------------------------------

#[test]
fn recovery_per_declaration_and_rule() {
    let (s, e) = partial(".a { color: ; width: 10px; height 5px; top: 1px }\n.b + .c { x: 1 }\n.d { y: 2 }");
    assert_eq!(s.rules.len(), 2);
    assert_eq!(decls(&s.rules[0].declarations), vec![("width", "10px", false), ("top", "1px", false)]);
    assert_eq!(decls(&s.rules[1].declarations), vec![("y", "2", false)]);
    let msgs: Vec<String> = e.iter().map(|d| d.to_string()).collect();
    assert_eq!(
        msgs,
        vec![
            "1:6: missing value for 'color'; write 'color: <value>'",
            "1:35: expected ':' after property name 'height', found '5'",
            "2:4: the '+' (next-sibling) combinator is not supported; use a space (descendant) or '>' (child); the rule was skipped",
        ]
    );
}

#[test]
fn unknown_at_rules_are_skipped() {
    let (s, e) = partial("@charset x;\n@font-face { font-family: x; src: url(a) }\n.a { x: 1 }");
    assert_eq!(s.rules.len(), 1);
    assert_eq!(e.len(), 2);
    assert_eq!(e[0].pos, pos(1, 1));
    assert_eq!(e[0].message, "unsupported at-rule '@charset' was skipped; supported: @media, @keyframes, @import");
    assert_eq!(e[1].pos, pos(2, 1));
    assert!(e[1].message.starts_with("unsupported at-rule '@font-face' was skipped"));
}

#[test]
fn imports_are_recorded_in_order() {
    let (s, e) = partial("@import \"theme.css\";\n@import url(icons/a.css);\n@import url('b.css');\n.a { color: red }\n@import \"late.css\";\n@import nothing;");
    let hrefs: Vec<&str> = s.imports.iter().map(|i| i.href.as_str()).collect();
    assert_eq!(hrefs, ["theme.css", "icons/a.css", "b.css"]);
    assert_eq!(s.imports[1].pos, pos(2, 1));
    assert_eq!(s.rules.len(), 1);
    let msgs: Vec<String> = e.iter().map(|d| d.to_string()).collect();
    assert_eq!(msgs, ["5:1: @import must come before all rules; move it to the top", "6:1: @import needs a file: @import \"theme.css\"; or @import url(theme.css);"]);
}

#[test]
fn bad_media_queries_skip_the_block() {
    let (s, e) = partial(
        "@media (orientation: landscape) { .a {} }\n@media (min-width: 50em) { .b {} }\n@media print { .c {} } .d {}",
    );
    assert_eq!(s.rules.len(), 1);
    assert_eq!(e.len(), 3);
    assert_eq!(e[0].pos, pos(1, 8));
    assert!(e[0].message.starts_with("unsupported media feature '(orientation)'"), "{}", e[0].message);
    assert!(e[0].message.ends_with("; the @media block was skipped"));
    assert_eq!(e[1].pos, pos(2, 20));
    assert!(e[1].message.starts_with("'50em' is not a valid length for 'min-width'"));
    assert!(e[2].message.starts_with("unsupported media type or keyword 'print'"));

    let (_, e) = partial("@media (min-width: 1px), (max-width: 2px) {}");
    assert!(e[0].message.starts_with("comma-separated media queries are not supported"));
    let (_, e) = partial("@media (min-width: 1px) { @media (max-width: 2px) {} }");
    assert!(e[0].message.starts_with("nested @media is not supported"));
}

#[test]
fn bad_values() {
    let (s, e) = partial(".a { color: red !foo; x: \"open\n; y: 1; z: f(1)) }");
    assert_eq!(decls(&s.rules[0].declarations), vec![("y", "1", false)]);
    assert_eq!(e.len(), 3, "{e:#?}");
    assert_eq!(e[0].message, "unexpected '!'; only '!important' is allowed at the end of a value in 'color'");
    assert_eq!(e[1].message, "unclosed string; add \"");
    assert_eq!(e[1].pos, pos(1, 26));
    assert_eq!(e[2].message, "unexpected ')' without a matching opening bracket");
}

#[test]
fn structural_errors() {
    let (s, e) = partial(".a { color: red");
    assert_eq!(decls(&s.rules[0].declarations), vec![("color", "red", false)]);
    assert_eq!(e[0].message, "unclosed '{'; add '}'");
    assert_eq!(e[0].pos, pos(1, 4));

    let (s, e) = partial("} .a {}");
    assert_eq!(s.rules.len(), 1);
    assert_eq!(e[0].message, "unexpected '}' without a matching '{'");

    let (_, e) = partial(".a");
    assert_eq!(e[0].message, "expected '{' after selector '.a'");

    let (_, e) = partial("{ x: 1 }");
    assert_eq!(e[0].message, "expected a selector, found nothing; the rule was skipped");

    let (_, e) = partial(".a { 1x: 2 }");
    assert_eq!(e[0].message, "'1x' is not a valid property name");

    let (_, e) = partial("/* open");
    assert_eq!(e[0].message, "unclosed comment; add */");
}

#[test]
fn errors_inside_skipped_blocks_are_not_reported() {
    let (_, e) = partial(".a:nope { x: \"unclosed\n }");
    assert_eq!(e.len(), 1);
}

#[test]
fn error_count_is_capped() {
    let src = ".a { 1: 2 } ".repeat(80);
    assert_eq!(partial(&src).1.len(), 50);
}

// ---- selectors ----------------------------------------------------------------------

#[test]
fn selector_structure() {
    let s = parse_selectors("box.a > text, #b").unwrap();
    assert_eq!(s.len(), 2);
    assert_eq!(s[0].combinators, vec![Combinator::Child]);
    assert_eq!(s[0].parts[0], Compound { tag: Some("box".into()), classes: vec!["a".into()], ..Compound::default() });
    assert_eq!(s[0].parts[1].tag.as_deref(), Some("text"));
    assert_eq!(s[1].parts[0].id.as_deref(), Some("b"));

    let s = parse_selectors("  a  b>c >d  ").unwrap();
    assert_eq!(s[0].combinators, vec![Combinator::Descendant, Combinator::Child, Combinator::Child]);

    let s = parse_selectors("BOX#Main.Big[OPEN][kind=\"a b\"][n=x]:HOVER:first-child").unwrap();
    let c = &s[0].parts[0];
    assert_eq!(c.tag.as_deref(), Some("box"));
    assert_eq!(c.id.as_deref(), Some("Main"), "ids and classes keep their case");
    assert_eq!(c.classes, vec!["Big"]);
    assert_eq!(
        c.attrs,
        vec![
            AttrMatch::Exists("open".into()),
            AttrMatch::Equals("kind".into(), "a b".into()),
            AttrMatch::Equals("n".into(), "x".into()),
        ]
    );
    assert_eq!(c.pseudo, vec![PseudoClass::Hover, PseudoClass::FirstChild]);
}

#[test]
fn specificity() {
    let spec = |s: &str| parse_selectors(s).unwrap()[0].specificity;
    assert_eq!(spec("*"), (0, 0, 0));
    assert_eq!(spec("box"), (0, 0, 1));
    assert_eq!(spec(".a"), (0, 1, 0));
    assert_eq!(spec("*.a"), (0, 1, 0));
    assert_eq!(spec("#x"), (1, 0, 0));
    assert_eq!(spec("[a=b]"), (0, 1, 0));
    assert_eq!(spec(":root"), (0, 1, 0));
    assert_eq!(spec("box.a#x:hover[open]"), (1, 3, 1));
    assert_eq!(spec("a b > c.d"), (0, 1, 3));
    assert_eq!(spec("#a #b .c .d e"), (2, 2, 1));
    assert_eq!(spec("* > *"), (0, 0, 0));
}

#[test]
fn selector_display_round_trips() {
    for src in ["*", "box.a > text", "a b", "#x.y[open][k=\"v\"]:hover:last-child", ":root", "*.a"] {
        let s = &parse_selectors(src).unwrap()[0];
        let printed = s.to_string();
        assert_eq!(&parse_selectors(&printed).unwrap()[0], s, "{src} -> {printed}");
    }
    assert_eq!(parse_selectors("a>b").unwrap()[0].to_string(), "a > b");
    assert_eq!(parse_selectors("*.a").unwrap()[0].to_string(), ".a");
}

#[test]
fn unsupported_selectors() {
    assert!(sel_err("a ~ b").starts_with("the '~' (subsequent-sibling) combinator is not supported"));
    assert!(sel_err("a+b").starts_with("the '+' (next-sibling) combinator is not supported"));
    assert!(sel_err("a::before").starts_with("pseudo-elements like '::before' are not supported"));
    assert!(sel_err("a:after").starts_with("pseudo-elements like ':after' are not supported"));
    assert!(sel_err("a:not(.b)").starts_with("the pseudo-class ':not()' is not supported; supported: :hover"));
    assert!(sel_err(":nth-child(2)").starts_with("the pseudo-class ':nth-child()' is not supported"));
    assert!(sel_err(":visited").starts_with("unsupported pseudo-class ':visited'"));
    assert_eq!(sel_err("[a^=b]"), "the '^=' attribute operator is not supported; use [attr] or [attr=value]");
    assert!(sel_err("[a=b i]").starts_with("expected ']'"));
    assert_eq!(sel_err("a >"), "expected a selector after '>'");
    assert_eq!(sel_err("> a"), "a selector cannot start with '>'");
    assert_eq!(sel_err("a,"), "expected a selector, found nothing");
    assert_eq!(sel_err(""), "expected a selector, found nothing");
    assert_eq!(sel_err("#a#b"), "a compound selector can have only one #id");
    assert_eq!(sel_err("a\\:b"), "unexpected '\\' in selector");
    assert_eq!(sel_err(".a*"), "'*' must come first in a compound selector");
    assert_eq!(sel_err("[a"), "unclosed '['; add ']'");
}

#[test]
fn selector_error_positions() {
    let e = parse_selectors("a,\n  b ~ c").unwrap_err();
    assert_eq!(e.pos, pos(2, 5));
}

#[test]
fn keyframes_blocks() {
    let s = rf_markup::parse_stylesheet("@keyframes pulse { from { opacity: 1 } 50%, 75% { opacity: 0.4 } to { opacity: 1; color: red } } .a { color: blue }").unwrap();
    assert_eq!(s.rules.len(), 1);
    assert_eq!(s.keyframes.len(), 1);
    let k = &s.keyframes[0];
    assert_eq!(k.name, "pulse");
    let offsets: Vec<f32> = k.frames.iter().map(|f| f.0).collect();
    assert_eq!(offsets, [0.0, 0.5, 0.75, 1.0]);
    assert_eq!(k.frames[3].1.len(), 2);
    let e = rf_markup::parse_stylesheet("@keyframes x { half { opacity: 1 } }").unwrap_err();
    assert!(e[0].message.contains("from, to or a percentage"), "{e:?}");
}

#[test]
fn media_window_material() {
    use rf_markup::{Material, MaterialQuery, parse_media_query};
    let s = sheet(
        "@media (window-material: blur) { .a { x: 1 } }\n\
         @media (min-width: 10px) and (window-material: ANY) { .b {} }\n\
         @media (window-material: none) { .c {} }",
    );
    let media = |i: usize| s.rules[i].media.unwrap();
    assert_eq!(media(0).material, Some(MaterialQuery::Is(Material::Blur)));
    assert_eq!((media(1).material, media(1).min_width), (Some(MaterialQuery::Any), Some(10.0)));
    assert_eq!(media(2).material, Some(MaterialQuery::Is(Material::None)));
    assert_eq!(media(0).to_string(), "(window-material: blur)");
    assert_eq!(media(1).to_string(), "(min-width: 10px) and (window-material: any)");
    let e = parse_media_query("(window-material: glass)").unwrap_err();
    assert!(e.message.contains("is not a window material"), "{}", e.message);
    assert!(parse_media_query("(window-material: blur) and (window-material: mica)").is_err());
}
