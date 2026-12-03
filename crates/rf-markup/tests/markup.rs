use rf_markup::{AttrValue, Diagnostic, Document, NodeKind, Pos, parse_document};

fn parse(src: &str) -> Document {
    match parse_document(src) {
        Ok(d) => d,
        Err(e) => panic!("unexpected errors: {e:#?}"),
    }
}

fn errors(src: &str) -> Vec<Diagnostic> {
    match parse_document(src) {
        Ok(d) => panic!("expected errors, got {d:#?}"),
        Err(e) => e,
    }
}

fn pos(line: u32, col: u32) -> Pos {
    Pos { line, col }
}

/// Texts of the children of node `i`.
fn texts(doc: &Document, i: usize) -> Vec<&str> {
    doc.nodes[i].children.iter().filter_map(|&c| doc.nodes[c].text()).collect()
}

fn root_texts(doc: &Document) -> Vec<&str> {
    doc.roots.iter().filter_map(|&c| doc.nodes[c].text()).collect()
}

fn one_error(src: &str) -> Diagnostic {
    let e = errors(src);
    assert_eq!(e.len(), 1, "{e:#?}");
    e.into_iter().next().unwrap()
}

// ---- structure ----------------------------------------------------------------

#[test]
fn nested_elements_and_arena_order() {
    let doc = parse("<box id=\"root\" class=\"a b\"><text>Hi</text><box><x/></box></box>");
    assert_eq!(doc.roots, vec![0]);
    assert_eq!(doc.nodes[0].tag(), Some("box"));
    assert_eq!(doc.nodes[0].attr("id"), Some(&AttrValue::String("root".into())));
    assert_eq!(doc.nodes[0].attr("class"), Some(&AttrValue::String("a b".into())));
    assert_eq!(doc.element_children(0).collect::<Vec<_>>(), vec![1, 3]);
    assert_eq!(doc.nodes[1].tag(), Some("text"));
    assert_eq!(texts(&doc, 1), vec!["Hi"]);
    assert_eq!(doc.nodes[4].tag(), Some("x"));
    assert_eq!(doc.nodes[4].parent, Some(3));
    for (i, n) in doc.nodes.iter().enumerate() {
        if let Some(p) = n.parent {
            assert!(p < i, "parents come before children");
            assert!(doc.nodes[p].children.contains(&i));
        }
    }
}

#[test]
fn several_roots_and_self_closing() {
    let doc = parse("<a/><b />text<c></c>");
    assert_eq!(doc.roots.len(), 4);
    assert_eq!(root_texts(&doc), vec!["text"]);
    assert!(doc.nodes.iter().all(|n| n.parent.is_none()));
}

#[test]
fn attribute_forms() {
    let doc = parse(r#"<x a="1" b='two words' flag c={ {k: "}"} } d={scene.nodes} e="" />"#);
    let NodeKind::Element { attrs, .. } = &doc.nodes[0].kind else { panic!() };
    let v: Vec<(&str, &AttrValue)> = attrs.iter().map(|a| (a.name.as_str(), &a.value)).collect();
    assert_eq!(
        v,
        vec![
            ("a", &AttrValue::String("1".into())),
            ("b", &AttrValue::String("two words".into())),
            ("flag", &AttrValue::Flag),
            ("c", &AttrValue::Binding(r#" {k: "}"} "#.into())),
            ("d", &AttrValue::Binding("scene.nodes".into())),
            ("e", &AttrValue::String(String::new())),
        ]
    );
    assert_eq!(attrs[0].pos, pos(1, 4));
    assert_eq!(attrs[2].pos, pos(1, 24));
}

#[test]
fn binding_with_quotes_and_nested_braces() {
    let doc = parse("<x on-click={f('}', \"{\", `}`, {a: {b: 1}})}/>");
    assert_eq!(doc.nodes[0].attr("on-click"), Some(&AttrValue::Binding("f('}', \"{\", `}`, {a: {b: 1}})".into())));
}

#[test]
fn names_are_lowercased() {
    let doc = parse("<BOX On-Click=\"x\" data_A-1></box>");
    assert_eq!(doc.nodes[0].tag(), Some("box"));
    assert!(doc.nodes[0].attr("on-click").is_some());
    assert!(doc.nodes[0].attr("data_a-1").is_some());
}

#[test]
fn entities_in_text_and_attributes() {
    let doc =
        parse("<t a=\"x &amp; &quot;y&quot; &#x41;\">&amp;&lt;&gt;&quot;&apos;&nbsp;&#65;&#x42;&#X43;&#128512;</t>");
    assert_eq!(texts(&doc, 0), vec!["&<>\"'\u{a0}ABC\u{1F600}"]);
    assert_eq!(doc.nodes[0].attr("a"), Some(&AttrValue::String("x & \"y\" A".into())));
}

#[test]
fn attribute_values_keep_whitespace() {
    let doc = parse("<t a=\"  x\n  y \"/>");
    assert_eq!(doc.nodes[0].attr("a"), Some(&AttrValue::String("  x\n  y ".into())));
}

#[test]
fn comments_are_ignored() {
    let doc = parse("<!-- head --><a><!-- <b> not a tag --></a><!---->");
    assert_eq!(doc.nodes.len(), 1);
    assert!(doc.nodes[0].children.is_empty());
}

#[test]
fn text_with_greater_than_is_fine() {
    let doc = parse("<t>a > b</t>");
    assert_eq!(texts(&doc, 0), vec!["a > b"]);
}

#[test]
fn unicode_text_and_columns() {
    let doc = parse("<t>héllo</t>\n<é/>".replace("<é/>", "<u/>").as_str());
    assert_eq!(texts(&doc, 0), vec!["héllo"]);
    // Columns count characters, not bytes.
    let e = one_error("<t>é <</t>");
    assert_eq!(e.pos, pos(1, 6));
}

// ---- whitespace ------------------------------------------------------------------

#[test]
fn whitespace_runs_collapse_and_edges_trim() {
    let doc = parse("<p>\n   Hello   \t\n  world  </p>");
    assert_eq!(texts(&doc, 0), vec!["Hello world"]);
}

#[test]
fn whitespace_next_to_inline_elements_is_kept() {
    let doc = parse("<p>Hi <b>you</b> there</p>");
    assert_eq!(texts(&doc, 0), vec!["Hi ", " there"]);
    let doc = parse("<p>a<b>x</b>b</p>");
    assert_eq!(texts(&doc, 0), vec!["a", "b"]);
    // Middle text keeps both spaces.
    let doc = parse("<p><i/>  and  <i/></p>");
    assert_eq!(texts(&doc, 0), vec![" and "]);
}

/// In HTML the spaces collapse along the flow of the text, as in CSS: a
/// space at the start of an inline element stays when the text before
/// ends with a word (litty's `<span>Here is</span><b> …&nbsp;more</b>`),
/// goes after another space and at the start or end of a line.
#[test]
fn html_spaces_collapse_along_the_flow() {
    let html = |src: &str| parse(&format!(r#"<link rel="preset" href="html">{src}"#));
    // the text of the first text in element `i` (by document order)
    let text = |doc: &Document, tag: &str| -> String {
        let i = doc.nodes.iter().position(|n| matches!(&n.kind, NodeKind::Element { tag: t, .. } if t == tag)).unwrap();
        texts(doc, i).concat()
    };
    let doc = html("<p><span>Here is</span><b> …&nbsp;more</b></p>");
    assert_eq!(text(&doc, "b"), " …\u{a0}more", "after a word the space stays");
    let doc = html("<p><span>Here is </span><b> more</b></p>");
    assert_eq!((text(&doc, "span"), text(&doc, "b")), ("Here is ".into(), "more".into()), "after a space it goes");
    let doc = html("<p> <b> more </b> </p>");
    assert_eq!(text(&doc, "b"), "more", "at the start and the end of a line it goes");
    let doc = html("<p><b>a</b> <i>b</i></p>");
    assert_eq!(texts(&doc, doc.nodes.iter().position(|n| matches!(&n.kind, NodeKind::Element { tag, .. } if tag == "p")).unwrap()), vec![" "], "one space between two elements");
    let doc = html("<p><b>a </b> <i> b</i></p>");
    assert_eq!((text(&doc, "b"), text(&doc, "i")), ("a ".into(), "b".into()), "one space, in the first");
    let doc = html("<p>one <br> two</p>");
    let p = doc.nodes.iter().position(|n| matches!(&n.kind, NodeKind::Element { tag, .. } if tag == "p")).unwrap();
    assert_eq!(texts(&doc, p), vec!["one", "two"], "a line break ends and starts a line");
    let doc = html("<div><p>x </p> <span> y</span></div>");
    assert_eq!(text(&doc, "span"), "y", "after a block a line starts");
    let doc = html("<p>&nbsp; <b>&nbsp;x</b></p>");
    assert_eq!(text(&doc, "b"), "\u{a0}x", "a no-break space never collapses");
    let doc = html("<pre>  a   b\n  c </pre>");
    assert_eq!(text(&doc, "pre"), "  a   b\n  c ", "a pre keeps its spaces");
    let doc = html("<pre>\nx  <b> y </b>\n</pre>");
    assert_eq!(text(&doc, "pre"), "x  \n", "the line break right after <pre> goes");
    assert_eq!(text(&doc, "b"), " y ");
    // a run of white space with a line break is one line break (the engine
    // shows it as a space unless white-space keeps line breaks)
    let doc = html("<h1>Season 7\n   Episode 22</h1>");
    assert_eq!(text(&doc, "h1"), "Season 7\nEpisode 22");
    let doc = html("<h1>a  \n  b</h1>");
    assert_eq!(text(&doc, "h1"), "a\nb");
    // an empty span may be an inline-block: the spaces around it stay (the
    // page collapses them when it is no box), at the ends of a line too
    let doc = html("<div><span class=\"b\"></span> <span class=\"b\"></span>\n <span></span></div>");
    let div = doc.nodes.iter().position(|n| matches!(&n.kind, NodeKind::Element { tag, .. } if tag == "div")).unwrap();
    assert_eq!(texts(&doc, div), vec![" ", " "], "a space between empty spans");
    let doc = html("<div> <span></span> </div>");
    let div = doc.nodes.iter().position(|n| matches!(&n.kind, NodeKind::Element { tag, .. } if tag == "div")).unwrap();
    assert!(texts(&doc, div).is_empty(), "no space at the ends of a line");
    let doc = html("<p>a <text></text> b</p>");
    let p = doc.nodes.iter().position(|n| matches!(&n.kind, NodeKind::Element { tag, .. } if tag == "p")).unwrap();
    assert_eq!(texts(&doc, p), vec!["a ", "b"], "an empty <text> is no box");
}

#[test]
fn whitespace_only_text_is_dropped_except_between_elements() {
    let doc = parse("<p>\n  <b>x</b>\n  <b> </b>\n</p>\n");
    // p, b, "x", " " (between the two b), b
    assert_eq!(doc.nodes.len(), 5);
    assert_eq!(doc.nodes[0].children, vec![1, 3, 4]);
    assert_eq!(doc.nodes[3].kind, NodeKind::Text(" ".into()));
    assert!(doc.nodes[4].children.is_empty(), "whitespace inside an empty element is dropped");
    assert_eq!(doc.roots, vec![0]);
}

#[test]
fn comments_and_style_do_not_split_text() {
    let doc = parse("<p>a <!-- c --> b</p>");
    assert_eq!(texts(&doc, 0), vec!["a b"]);
    let doc = parse("<p>a<style>.x{}</style>b</p>");
    assert_eq!(texts(&doc, 0), vec!["ab"]);
}

#[test]
fn entity_spaces_are_not_collapsed_or_trimmed() {
    let doc = parse("<p> &nbsp;x&nbsp; &#32;</p>");
    assert_eq!(texts(&doc, 0), vec!["\u{a0}x\u{a0} \u{20}"]);
}

#[test]
fn top_level_text_is_trimmed() {
    let doc = parse("  hello  world  ");
    assert_eq!(root_texts(&doc), vec!["hello world"]);
}

#[test]
fn text_position_is_first_visible_char() {
    let doc = parse("<p>\n    Hello</p>");
    assert_eq!(doc.nodes[1].pos, pos(2, 5));
    assert_eq!(doc.nodes[0].pos, pos(1, 1));
}

#[test]
fn crlf_counts_as_one_line() {
    let doc = parse("<a>\r\n\r\n  <b/></a>");
    assert_eq!(doc.nodes[1].pos, pos(3, 3));
}

#[test]
fn textarea_content_keeps_its_spaces_and_line_breaks() {
    // like HTML: the first line break after the tag is dropped, the rest is kept
    let doc = parse("<box><textarea id=\"t\">\n  first line\r\n\n\tsecond &amp; <b>not a tag</b>  \n</textarea><text>x  y</text></box>");
    assert_eq!(texts(&doc, 1), vec!["  first line\n\n\tsecond & <b>not a tag</b>  \n"]);
    assert_eq!(texts(&doc, 3), vec!["x y"], "other text still collapses");
    assert_eq!(doc.nodes[2].pos, pos(2, 1), "the text starts on the line after the tag");
    // only spaces are kept too; an empty textarea has no text
    let doc = parse("<textarea>   </textarea><textarea></textarea><TEXTAREA>a</TextArea>");
    assert_eq!(texts(&doc, 0), vec!["   "]);
    assert!(doc.nodes[2].children.is_empty());
    assert_eq!(texts(&doc, 3), vec!["a"]);
    let e = one_error("<textarea>abc");
    assert!(e.message.contains("unclosed <textarea>"), "{}", e.message);
}

// ---- style -----------------------------------------------------------------------

#[test]
fn style_elements_become_stylesheets() {
    let doc = parse("<box>\n  <style>\n    .a > text { color: red }\n  </style>\n  <text/>\n</box>\n<style/>");
    assert_eq!(doc.nodes.len(), 2, "style is not a node");
    assert_eq!(doc.stylesheets.len(), 2);
    let rule = &doc.stylesheets[0].rules[0];
    assert_eq!(rule.pos, pos(3, 5));
    assert_eq!(rule.declarations[0].name, "color");
    assert_eq!(rule.declarations[0].pos, pos(3, 17));
    assert!(doc.stylesheets[1].rules.is_empty());
}

#[test]
fn style_raw_text_may_contain_angle_brackets() {
    let doc = parse("<style>a > b { x: \"<c>\" }</STYLE >");
    assert_eq!(doc.stylesheets[0].rules[0].declarations[0].value, "\"<c>\"");
}

#[test]
fn css_errors_in_style_have_document_positions() {
    let e = one_error("<style>\n.a { color }\n</style>");
    assert_eq!(e.pos, pos(2, 12));
    assert_eq!(e.message, "expected ':' after property name 'color', found '}'");
}

#[test]
fn style_attribute_is_validated() {
    let e = one_error("<box style=\"width: ; height: 4\"/>");
    assert!(e.message.starts_with("in style attribute: missing value for 'width'"), "{}", e.message);
    assert_eq!(e.pos, pos(1, 13));
}

// ---- errors ------------------------------------------------------------------------

#[test]
fn mismatched_close_tag() {
    let e = one_error("<a>\n  <box>\n  </text>\n  </box>\n</a>");
    assert_eq!(e.pos, pos(3, 3));
    assert_eq!(e.message, "expected </box> (opened at 2:3), found </text>");
}

#[test]
fn mismatched_close_tag_closes_up_to_the_match() {
    let e = errors("<a><b><c></a><d/>");
    assert_eq!(e.len(), 2, "{e:#?}");
    assert_eq!(e[0].message, "expected </c> (opened at 1:7), found </a>");
    assert_eq!(e[0].pos, pos(1, 10));
    assert_eq!(e[1].message, "unclosed <b> opened at 1:4; add </b>");
    assert_eq!(e[1].pos, pos(1, 4));
}

#[test]
fn unclosed_element_at_end() {
    let e = errors("<box>\n  <text>hi");
    assert_eq!(e.len(), 2);
    assert_eq!(e[0].pos, pos(1, 1));
    assert_eq!(e[0].message, "unclosed <box> opened at 1:1; add </box> (or write <box/> if it has no children)");
    assert_eq!(e[1].pos, pos(2, 3));
}

#[test]
fn no_void_elements() {
    let e = one_error("<p>a<br>b</p>");
    // </p> does not match <br>, so it reports the mismatch first.
    assert_eq!(e.message, "expected </br> (opened at 1:5), found </p>");
    let e = one_error("<br>");
    assert!(e.message.contains("write <br/>"), "{}", e.message);
}

#[test]
fn stray_close_tag() {
    let e = one_error("<a></a></b>");
    assert_eq!(e.message, "unexpected </b>: no element is open; remove it");
    assert_eq!(e.pos, pos(1, 8));
}

#[test]
fn script_sections_are_kept_not_run() {
    let doc = parse("<box>a <script type=\"Text/AngelScript\">if (a < b) { x(\"</box>\") }</script> b</box>");
    assert_eq!(doc.scripts.len(), 1);
    let s = &doc.scripts[0];
    assert_eq!(s.mime, "text/angelscript");
    assert_eq!(s.text, "if (a < b) { x(\"</box>\") }");
    assert_eq!((s.tag_pos, s.pos), (pos(1, 8), pos(1, 40)));
    assert_eq!(s.src, None);
    assert_eq!(s.component, None);
    // no node, and the text around it is one run
    assert_eq!(doc.nodes.len(), 2);
    assert_eq!(doc.nodes[1].text(), Some("a b"));
}

#[test]
fn script_text_keeps_its_lines_and_position() {
    let src = "<box>\n  <script type=\"text/x\">\n    void inc() {}\n  </script>\n</box>";
    let doc = parse(src);
    let s = &doc.scripts[0];
    assert_eq!(s.text, "\n    void inc() {}\n  ");
    // the text starts right after the '>' of the tag: line 1 of the script
    // is the rest of line 2 of the file
    assert_eq!(s.pos, pos(2, 25));
    assert_eq!(&src[s.span.range()], s.text);
}

#[test]
fn script_src_and_components() {
    let doc = parse("<component name=\"counter\" scoped><script type=\"text/x\" src=\"counter.as\"/><text>0</text></component><script type=\"text/y\" src='main.y'></script><box/>");
    assert_eq!(doc.scripts.len(), 2);
    assert_eq!(doc.scripts[0].src.as_deref(), Some("counter.as"));
    assert_eq!(doc.scripts[0].text, "");
    let comp = doc.scripts[0].component.expect("inside the component");
    assert_eq!(doc.nodes[comp].tag(), Some("component"));
    assert_eq!((doc.scripts[1].mime.as_str(), doc.scripts[1].src.as_deref(), doc.scripts[1].component), ("text/y", Some("main.y"), None));
}

#[test]
fn script_without_type_has_an_empty_type() {
    // (the engine says what to do about it: it knows the hosts)
    let doc = parse("<box><script>let a = 1</script></box>");
    assert_eq!(doc.scripts[0].mime, "");
}

#[test]
fn script_defer_and_async() {
    let doc = parse("<box><script type=\"text/x\">a</script><script type=\"text/x\" defer>b</script><script type=\"text/x\" async defer>c</script></box>");
    let timing: Vec<rf_markup::ScriptTiming> = doc.scripts.iter().map(|s| s.timing).collect();
    assert_eq!(timing, [rf_markup::ScriptTiming::Now, rf_markup::ScriptTiming::Defer, rf_markup::ScriptTiming::Async], "async wins over defer, as on the web");
}

#[test]
fn script_errors() {
    let e = one_error("<box><script type=\"text/x\" nomodule>x</script></box>");
    assert_eq!(e.message, "unknown attribute 'nomodule' in <script>; it takes type, src, defer and async");
    let e = one_error("<box><script type=\"text/x\" src=\"a.x\">code</script></box>");
    assert_eq!(e.message, "a <script> with src takes its text from the file: remove the text inside it, or remove src");
    assert_eq!(e.pos, pos(1, 6));
    let e = errors("<box><script type=\"text/x\">never closed</box>");
    assert!(e[0].message.starts_with("unclosed <script>"), "{}", e[0].message);
    // an HTML page: the other attributes of <script> are not errors
    let doc = parse("<link rel=\"preset\" href=\"html\"><div><script async src=\"app.js\"></script></div>");
    assert_eq!((doc.scripts[0].mime.as_str(), doc.scripts[0].src.as_deref()), ("", Some("app.js")));
}

#[test]
fn entity_errors() {
    let e = one_error("<t>&foo;</t>");
    assert_eq!(e.pos, pos(1, 4));
    assert!(e.message.starts_with("unknown entity '&foo;'; supported: &amp;"), "{}", e.message);
    let e = one_error("<t>a & b</t>");
    assert_eq!(e.message, "a bare '&' is not allowed; write &amp; for a literal '&'");
    assert_eq!(e.pos, pos(1, 6));
    let e = one_error("<t>&#xD800;</t>");
    assert_eq!(e.message, "'&#xD800;' is not a valid character reference");
    let e = one_error("<t>&#0;</t>");
    assert_eq!(e.message, "'&#0;' is not a valid character reference");
}

#[test]
fn stray_less_than() {
    let e = one_error("<t>a < b</t>");
    assert_eq!(e.message, "'<' must start a tag like <box>; write &lt; for a literal '<'");
    assert_eq!(e.pos, pos(1, 6));
}

#[test]
fn attribute_errors() {
    let e = one_error("<x a=1/>");
    assert_eq!(e.message, "attribute values must be quoted; write a=\"1\"");
    assert_eq!(e.pos, pos(1, 6));

    let e = one_error("<x a=\"1\" a=\"2\"/>");
    assert_eq!(e.message, "duplicate attribute 'a' in <x>; keep only one");
    assert_eq!(e.pos, pos(1, 10));

    let e = one_error("<x a=\"1\"b=\"2\"/>");
    assert_eq!(e.message, "missing space before attribute in <x>");
    assert_eq!(e.pos, pos(1, 9));

    let e = one_error("<x a={ }/>");
    assert_eq!(e.message, "empty binding in 'a'; write a={expression}");

    let e = one_error("<x a=/>");
    assert_eq!(e.message, "missing value after 'a='; write a=\"...\"");

    // (one colon between two parts is a name: `xlink:href`; a colon at the end is not)
    assert!(!errors("<x a:=\"1\"/>").is_empty());
}

#[test]
fn unterminated_constructs() {
    let e = one_error("<x a=\"1/>");
    assert_eq!(e.message, "unclosed \" in attribute 'a' of <x>; add \"");
    assert_eq!(e.pos, pos(1, 6));

    let e = one_error("<x a={f({}/>");
    assert_eq!(e.message, "unclosed binding in 'a'; add '}'");

    let e = one_error("<x a");
    assert_eq!(e.message, "unclosed tag <x: the input ended before '>'");

    let e = one_error("<a/><!-- never closed");
    assert_eq!(e.message, "unclosed comment; add -->");
    assert_eq!(e.pos, pos(1, 5));

    let e = one_error("<style>.a{}");
    assert_eq!(e.message, "unclosed <style> opened at 1:1; add </style>");
}

#[test]
fn declarations_and_bad_close_tags() {
    let e = one_error("<!ENTITY x><a/>");
    assert!(e.message.starts_with("'<!' declarations"));
    // (the doctype of HTML is skipped: pasted pages start with it)
    assert_eq!(rf_markup::parse_document("<!DOCTYPE html><a/>").unwrap().roots.len(), 1);
    let e = one_error("<a></a x>");
    assert_eq!(e.message, "expected '>' to end </a>; closing tags take no attributes");
    // The bad close tag is skipped, so <a> stays open.
    let e = errors("<a></ a>");
    assert_eq!(e[0].message, "expected a tag name after '</'");
    assert_eq!(e.len(), 2);
}

#[test]
fn reports_several_errors() {
    let e = errors("<a b=1 c=2>\n&x;");
    let msgs: Vec<&str> = e.iter().map(|d| d.message.as_str()).collect();
    assert_eq!(msgs.len(), 4, "{msgs:#?}");
    assert_eq!(e[0].pos, pos(1, 6));
    assert_eq!(e[1].pos, pos(1, 10));
    assert_eq!(e[2].pos, pos(2, 1));
    assert!(msgs[3].starts_with("unclosed <a>"));
}

#[test]
fn error_count_is_capped_at_50() {
    let src = "</x>".repeat(80);
    assert_eq!(errors(&src).len(), 50);
}

#[test]
fn diagnostic_display() {
    let e = one_error("\n  </b>");
    assert_eq!(e.to_string(), "2:3: unexpected </b>: no element is open; remove it");
}

#[test]
fn links_become_stylesheets_in_document_order() {
    let d = parse(r#"<box><style>a { x: 1 }</style><link rel="stylesheet" href="app.css" on-load="ok"/><link rel="stylesheet" href="b.css"></link><style>b { x: 2 }</style></box>"#);
    assert_eq!(d.stylesheets.len(), 4);
    assert_eq!(d.stylesheets[0].rules.len(), 1);
    assert_eq!(d.stylesheets[1].imports[0].href, "app.css");
    assert_eq!(d.stylesheets[1].imports[0].on_load.as_deref(), Some("ok"));
    assert_eq!(d.stylesheets[2].imports[0].href, "b.css");
    assert_eq!(d.stylesheets[3].rules.len(), 1);
    // links are not nodes
    assert_eq!(d.nodes.len(), 1);
}

#[test]
fn bad_links_are_reported() {
    let e = rf_markup::parse_document(r#"<box><link href="a.css"/><link rel="stylesheet"/><link rel="stylesheet" href="x" media="all"/></box>"#).unwrap_err();
    let msgs: Vec<String> = e.iter().map(|d| d.to_string()).collect();
    assert_eq!(
        msgs,
        [
            "1:6: <link> needs rel=\"stylesheet\", rel=\"component\" or rel=\"preset\" (other links are not supported)",
            "1:26: <link> needs href=\"file.css\"",
            "1:82: unknown attribute 'media' in <link>; it takes rel, href, on-load and on-error",
        ]
    );
}

#[test]
fn file_of_maps_node_ranges() {
    let mut d = parse("<box><text>a</text></box>");
    assert_eq!(d.file_of(1), None);
    d.files = vec![(0, String::new()), (1, "panel.rfml".into())];
    assert_eq!(d.file_of(0), None);
    assert_eq!(d.file_of(1), Some("panel.rfml"));
    assert_eq!(d.file_of(7), Some("panel.rfml"));
}

#[test]
fn names_with_a_package() {
    let d = parse(r#"<mylib:card x:y="1"><mylib:item/></mylib:card>"#);
    assert_eq!(d.nodes[0].tag(), Some("mylib:card"));
    assert!(d.nodes[0].attr("x:y").is_some());
    assert_eq!(d.nodes[1].tag(), Some("mylib:item"));
    // a colon at the end is no part of the name
    assert!(parse_document("<mylib:/>").is_err());
}

/// An HTML page: a link that is not a stylesheet and an attribute a link
/// does not take are left out with a warning; the end tag of a void
/// element (`<img></img>`, `</br>`) is skipped, as in a browser.
#[test]
fn html_pages_are_kind_to_links_and_void_end_tags() {
    let d = parse(r#"<link rel="preset" href="html"><div><link rel="icon" href="a.ico"><link rel="stylesheet" href="b.css" crossorigin><img src="x"></img>a<br></br>b</div>"#);
    let w: Vec<String> = d.warnings.iter().map(|d| d.to_string()).collect();
    assert_eq!(w.len(), 2, "{w:?}");
    assert!(w[0].contains("<link rel=\"icon\"> is left out"), "{w:?}");
    assert!(w[1].contains("unknown attribute 'crossorigin' in <link>") && w[1].ends_with("it is left out"), "{w:?}");
    assert_eq!(d.stylesheets.len(), 1);
    // without the preset the same end tag is an error
    assert!(rf_markup::parse_document("<box><image src=\"x\"/></image></box>").is_err());
}
