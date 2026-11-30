//! The tool side of the engine (inspect.rs): modes, source positions,
//! matched styles, live style edits, highlight and picking.

use crate::assets::tests::ui_with;
use crate::{DeclState, EditChange, Highlight, Mode, StyleTarget, Ui, Value};

fn ui_in(mode: Mode) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_mode(mode);
    ui
}

fn width(ui: &Ui, id: &str) -> f32 {
    ui.layout(ui.find(id).unwrap()).unwrap().rect.width
}

fn set(value: &str) -> EditChange {
    EditChange::Set { value: value.into(), important: false }
}

#[test]
fn mode_queries_and_media() {
    for (mode, debug, editor, w) in [(Mode::Release, false, false, 10.0), (Mode::Debug, true, false, 20.0), (Mode::Editor, true, true, 30.0)] {
        let mut ui = ui_in(mode);
        assert_eq!((ui.mode(), ui.is_debug(), ui.is_editor()), (mode, debug, editor));
        let root = ui
            .load_markup(
                r#"<box><style>
                #a { width: 10; height: 10 }
                @media (renderfi-mode: debug) { #a { width: 20 } }
                @media (renderfi-mode: editor) { #a { width: 30 } }
                @media (renderfi-mode: release) { #a { height: 5 } }
                </style><box id="a"/></box>"#,
            )
            .unwrap();
        ui.set_root(root).unwrap();
        ui.update(200.0, 200.0);
        assert_eq!(width(&ui, "a"), w, "{mode:?}");
    }
    // a new mode restyles at once
    let mut ui = ui_in(Mode::Release);
    let root = ui.load_markup(r#"<box><style>#a { width: 10; height: 10 } @media (renderfi-mode: editor) { #a { width: 30 } }</style><box id="a"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(width(&ui, "a"), 10.0);
    ui.set_mode(Mode::Editor);
    ui.update(200.0, 200.0);
    assert_eq!(width(&ui, "a"), 30.0);
}

#[test]
fn mode_only_elements_are_not_made_in_other_modes() {
    let markup = r#"<box id="root">
        <box id="always"/>
        <box id="dbg" debug-only><text id="inside">debug tools</text></box>
        <box id="ed" editor-only/>
        <box id="off" editor-only="false"/>
        <text>a <b id="bold" debug-only>b</b> c</text>
    </box>"#;
    let count = |mode: Mode| {
        let mut ui = ui_in(mode);
        let root = ui.load_markup(markup).unwrap();
        ui.set_root(root).unwrap();
        let has = |id: &str| ui.find(id).is_some();
        (ui.context().tree().len(), has("dbg"), has("inside"), has("ed"), has("off"), has("bold"))
    };
    let (release, dbg, inside, ed, off, bold) = count(Mode::Release);
    assert_eq!((dbg, inside, ed, off, bold), (false, false, false, true, false));
    let (debug, dbg, inside, ed, _, bold) = count(Mode::Debug);
    assert_eq!((dbg, inside, ed, bold), (true, true, false, true));
    let (editor, _, _, ed, _, _) = count(Mode::Editor);
    assert!(ed);
    // nothing is made for them: the trees differ by exactly those nodes
    // (dbg + its text, and the bold span: 3; then the editor box)
    assert_eq!((debug - release, editor - debug), (3, 1));
    // a root that is left out is an error that says why
    let mut ui = ui_in(Mode::Release);
    let err = ui.load_markup("<box editor-only/>").unwrap_err();
    assert!(err[0].message.contains("editor-only"), "{err:?}");
    // a widget made in a repeat follows the mode too
    let mut ui = ui_in(Mode::Release);
    let root = ui.load_markup(r#"<box><repeat each={rows}><box class="row"><text class="dbg" debug-only>x</text></box></repeat></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.set_list("rows", vec![crate::Row::new("1"), crate::Row::new("2")]);
    ui.update(100.0, 100.0);
    assert_eq!((ui.find_by_class("row").len(), ui.find_by_class("dbg").len()), (2, 0));
}

const MAIN: &str = "<box id=\"root\">\n  <link rel=\"stylesheet\" href=\"theme.css\"/>\n  <style>\n    #title { font-size: 20 }\n  </style>\n  <text id=\"title\" class=\"big\">Hello</text>\n  <include src=\"part.rfml\"/>\n</box>";
const PART: &str = "<box id=\"part\" class=\"panel\">\n  <text id=\"inner\">In the part</text>\n</box>";
const THEME: &str = "/* the theme */\n.panel { padding: 4; color: #ff0000 }\n.big {\n  color: #00ff00;\n  width: 50;\n}\n";

fn files() -> [(&'static str, &'static [u8]); 3] {
    [("main.rfml", MAIN.as_bytes()), ("part.rfml", PART.as_bytes()), ("theme.css", THEME.as_bytes())]
}

#[test]
fn source_positions_name_files_lines_and_bytes() {
    let mut ui = ui_with(&files());
    ui.set_mode(Mode::Debug);
    assert!(ui.source_positions());
    let root = ui.load_markup_file("main.rfml").unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);

    let title = ui.find("title").unwrap();
    let src = ui.node_source(title).unwrap();
    assert_eq!((src.file.as_deref(), src.line, src.column), (Some("main.rfml"), 6, 3));
    let span = src.span.unwrap();
    assert_eq!(&MAIN[span.node.range()], "<text id=\"title\" class=\"big\">Hello</text>");
    assert_eq!(&MAIN[span.open.range()], "<text id=\"title\" class=\"big\">");
    let (name, pos, attr) = &src.attrs[1];
    assert_eq!((name.as_str(), pos.line, &MAIN[attr.unwrap().value.range()]), ("class", 6, "big"));
    // a node of an included file knows its own file
    let inner = ui.node_source(ui.find("inner").unwrap()).unwrap();
    assert_eq!((inner.file.as_deref(), inner.line), (Some("part.rfml"), 2));
    assert_eq!(&PART[inner.span.unwrap().node.range()], "<text id=\"inner\">In the part</text>");

    // rules: the file of an imported sheet, the markup file of a <style> block
    let styles = ui.matched_styles(title);
    let places: Vec<(Option<&str>, u32, &str)> = styles.rules.iter().map(|r| (r.file.as_deref(), r.line, r.selectors.as_str())).collect();
    assert_eq!(places, [(Some("theme.css"), 3, ".big"), (Some("main.rfml"), 4, "#title")]);
    let big = &styles.rules[0];
    assert_eq!(&THEME[big.span.unwrap().selectors.range()], ".big");
    let color = &big.declarations[0];
    assert_eq!((color.name.as_str(), color.line, &THEME[color.span.unwrap().value.range()]), ("color", 4, "#00ff00"));
    assert_eq!(&THEME[color.span.unwrap().decl.range()], "color: #00ff00;");
    let size = &styles.rules[1].declarations[0];
    assert_eq!(&MAIN[size.span.unwrap().value.range()], "20");
    // inherited from the part's panel: the color (padding does not inherit)
    let styles = ui.matched_styles(ui.find("inner").unwrap());
    let (from, rules) = &styles.inherited[0];
    assert_eq!(*from, ui.find("part").unwrap());
    assert_eq!(rules[0].declarations.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["color"]);
}

#[test]
fn release_mode_keeps_no_positions() {
    let mut ui = ui_with(&files());
    ui.set_mode(Mode::Release);
    assert!(!ui.source_positions());
    let root = ui.load_markup_file("main.rfml").unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let title = ui.find("title").unwrap();
    assert_eq!(ui.node_source(title), None);
    assert!(ui.tools_are_empty());
    let styles = ui.matched_styles(title);
    assert!(styles.rules.iter().all(|r| r.file.is_none() && r.span.is_none() && r.declarations.iter().all(|d| d.span.is_none())));
    // the lines are still known (they always were)
    assert_eq!(styles.rules[0].line, 3);
    // ... unless asked for
    ui.set_source_positions(true);
    let again = ui.load_markup_file("main.rfml").unwrap();
    assert_eq!(ui.node_source(again).unwrap().file.as_deref(), Some("main.rfml"));
}

/// A sheet given as text with the name of its file (`include_str!`): its
/// rules say that file and the file's own lines, with source positions or
/// without. The parsed sheet is still shared by the same text. The name
/// goes when the sheet is given again without one, or removed, and it is
/// not a file tools could write.
#[test]
fn a_sheet_given_as_text_can_name_its_file() {
    let css = "\n\n.named { color: #123456 }\n\n#n { font-size: 14 }\n";
    let rules = |ui: &Ui| -> Vec<(String, Option<String>, u32, Option<u32>)> {
        let rules = ui.matched_styles(ui.find("n").unwrap()).rules;
        rules.iter().map(|r| (r.sheet.clone(), r.file.clone(), r.line, r.file_rule)).collect()
    };
    let named = |file: Option<&str>, k| ("built-in".to_string(), file.map(str::to_string), [3, 5][k], file.map(|_| k as u32));
    let mut sheets = Vec::new();
    for mode in [Mode::Debug, Mode::Release] {
        let mut ui = ui_in(mode);
        ui.set_stylesheet_from("built-in", Some("theme.css"), css).unwrap();
        let root = ui.load_markup(r#"<text id="n" class="named">x</text>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.update(200.0, 100.0);
        assert_eq!(rules(&ui), [named(Some("theme.css"), 0), named(Some("theme.css"), 1)], "{mode:?}");
        assert!(ui.stylesheet_files().is_empty(), "a name only");
        sheets.push(ui.stylesheets().next().unwrap().1.clone());
        // given again without a file: the sheet's name is all there is
        ui.set_stylesheet("built-in", css).unwrap();
        ui.update(200.0, 100.0);
        assert_eq!(rules(&ui), [named(None, 0), named(None, 1)]);
        ui.set_stylesheet_from("built-in", Some("theme.css"), css).unwrap();
        ui.remove_stylesheet("built-in");
        ui.set_stylesheet("built-in", css).unwrap();
        ui.update(200.0, 100.0);
        assert_eq!(rules(&ui)[0].1, None, "removed: the name went with the sheet");
    }
    let mut other = ui_in(Mode::Release);
    other.set_stylesheet_from("x", Some("other.css"), css).unwrap();
    assert!(std::sync::Arc::ptr_eq(&sheets[1], other.stylesheets().next().unwrap().1), "the same text: one parsed sheet");
}

fn color(ui: &Ui, id: &str) -> u32 {
    match ui.computed(ui.find(id).unwrap(), "color") {
        Some(Value::Color(c)) => c,
        other => panic!("{other:?}"),
    }
}

#[test]
fn matched_styles_say_what_wins() {
    let mut ui = ui_in(Mode::Debug);
    let root = ui
        .load_markup(
            r#"<box id="root"><style>
            text { color: #111111; font-size: 10 }
            .a { color: #222222 !important; font-size: 12 }
            #t { color: #333333; font-size: 14; font-size: 16 }
            </style><text id="t" class="a" style="width: 40">x</text></box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 100.0);
    let t = ui.find("t").unwrap();
    let styles = ui.matched_styles(t);
    let show = |r: &crate::StyleRule| r.declarations.iter().map(|d| format!("{}:{}{}", d.name, d.value, if d.state == DeclState::Active { "" } else { " (overridden)" })).collect::<Vec<_>>().join("; ");
    assert_eq!(styles.rules.iter().map(|r| r.selectors.as_str()).collect::<Vec<_>>(), ["text", ".a", "#t"]);
    assert_eq!(show(&styles.rules[0]), "color:#111111 (overridden); font-size:10 (overridden)");
    assert_eq!(show(&styles.rules[1]), "color:#222222; font-size:12 (overridden)");
    assert_eq!(show(&styles.rules[2]), "color:#333333 (overridden); font-size:14 (overridden); font-size:16");
    assert_eq!(show(styles.own.as_ref().unwrap()), "width:40px");
    assert_eq!(color(&ui, "t"), 0xFF22_2222);
    assert!(ui.computed_style(t).iter().any(|(n, v)| &**n == "font-size" && v == "16"));
}

#[test]
fn live_edits_apply_list_revert_and_export() {
    let mut ui = ui_with(&files());
    ui.set_mode(Mode::Debug);
    let root = ui.load_markup_file("main.rfml").unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let title = ui.find("title").unwrap();
    assert_eq!((color(&ui, "title"), width(&ui, "title")), (0xFF00_FF00, 50.0));
    let big = ui.matched_styles(title).rules[0].target.clone();
    let version = ui.style_version();

    // change a value: only the nodes the rule matches are styled again
    let e1 = ui.edit_style(&big, "color", set("#0000ff")).unwrap();
    let stats = ui.update(300.0, 200.0);
    assert_eq!(color(&ui, "title"), 0xFF00_00FF);
    assert!(stats.styled <= 2, "restyled {} nodes", stats.styled);
    assert!(ui.style_version() > version);
    // switch a declaration off, add one
    let e2 = ui.edit_style(&big, "width", EditChange::Disable).unwrap();
    let e3 = ui.edit_style(&big, "height", set("33")).unwrap();
    ui.update(300.0, 200.0);
    let l = ui.layout(title).unwrap().rect;
    assert!(l.width != 50.0 && l.height == 33.0, "{l:?}");
    // a second edit of the same property replaces the first
    assert_eq!(ui.edit_style(&big, "height", set("44")).unwrap(), e3);
    assert_eq!(ui.style_edits().len(), 3);
    // the node itself
    let own = StyleTarget::Node(title);
    let e4 = ui.edit_style(&own, "opacity", set("0.5")).unwrap();
    ui.update(300.0, 200.0);
    assert_eq!(ui.computed(title, "opacity"), Some(Value::Float(0.5)));

    // the styles show the edits; the sheet keeps what was loaded
    let rule = ui.matched_styles(title).rules.into_iter().find(|r| r.selectors == ".big").unwrap();
    let seen: Vec<(&str, &str, Option<&str>, DeclState)> = rule.declarations.iter().map(|d| (d.name.as_str(), d.value.as_str(), d.original.as_deref(), d.state)).collect();
    assert_eq!(seen, [("color", "#0000ff", Some("#00ff00"), DeclState::Active), ("width", "50", None, DeclState::Disabled), ("height", "44", None, DeclState::Active)]);
    assert_eq!(
        ui.style_edits_diff(),
        "/* theme.css:3 */\n.big {\n-  color: #00ff00;\n+  color: #0000ff;\n-  width: 50;\n+  height: 44;\n}\n/* main.rfml:6 */\nelement.style /* text#title.big */ {\n+  opacity: 0.5;\n}\n"
    );

    // errors change nothing
    assert!(ui.edit_style(&big, "colour", set("red")).is_err());
    assert!(ui.edit_style(&big, "width", set("wide")).is_err());
    assert_eq!(ui.style_edits().len(), 4);

    // revert one by one, then all
    assert!(ui.revert_style_edit(e2));
    ui.update(300.0, 200.0);
    assert_eq!(width(&ui, "title"), 50.0);
    assert!(ui.revert_style_edit(e1) && !ui.revert_style_edit(e1));
    assert!(ui.revert_style_edit(e4));
    ui.update(300.0, 200.0);
    assert_eq!((color(&ui, "title"), ui.computed(title, "opacity")), (0xFF00_FF00, Some(Value::Float(1.0))));
    ui.revert_style_edits();
    ui.update(300.0, 200.0);
    assert!(ui.style_edits().is_empty() && ui.style_edits_diff().is_empty());
    assert!(ui.layout(title).unwrap().rect.height != 44.0);
}

#[test]
fn added_rules_are_the_last_of_the_cascade() {
    let mut ui = ui_in(Mode::Debug);
    let root = ui.load_markup(r#"<box id="root"><style>#a { width: 10; height: 10 }</style><box id="a" class="k"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 100.0);
    let target = ui.add_style_rule("#a.k").unwrap();
    ui.edit_style(&target, "width", set("70")).unwrap();
    ui.update(100.0, 100.0);
    assert_eq!(width(&ui, "a"), 70.0);
    assert_eq!(ui.style_edits_diff(), "/* rf-inspector */\n#a.k {\n+  width: 70;\n}\n");
    assert!(ui.add_style_rule("..bad").is_err());
    ui.revert_style_edits();
    ui.update(100.0, 100.0);
    assert_eq!(width(&ui, "a"), 10.0);
    assert!(!ui.stylesheet_names().any(|n| n == crate::TOOL_SHEET));
}

#[test]
fn edits_stay_when_the_sheet_is_loaded_again() {
    let mut ui = ui_in(Mode::Debug);
    ui.set_stylesheet("theme", ".x { width: 10; height: 10 }").unwrap();
    let root = ui.load_markup(r#"<box id="root"><box id="a" class="x"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 100.0);
    let target = ui.rule_target("theme", 0).unwrap();
    ui.edit_style(&target, "width", set("25")).unwrap();
    // the file changed on disk: another rule came before, the height is new
    ui.set_stylesheet("theme", ".first { width: 1 } .x { width: 10; height: 12 }").unwrap();
    ui.update(100.0, 100.0);
    let r = ui.layout(ui.find("a").unwrap()).unwrap().rect;
    assert_eq!((r.width, r.height), (25.0, 12.0));
}

#[test]
fn pick_box_model_and_highlight() {
    let mut ui = ui_in(Mode::Debug);
    let root = ui
        .load_markup(
            r#"<box id="root" style="width: 200; height: 200; padding: 10"><style>
            #scroll { width: 100; height: 60; overflow: scroll }
            #item { width: 80; height: 200; margin: 4 6 8 10; padding: 3; border-width: 2; flex-shrink: 0 }
            #ghost { position: absolute; left: 120; top: 0; width: 40; height: 40; pointer-events: none }
            </style>
            <box id="scroll"><box id="item"><box id="kid" style="width: 20; height: 20"/></box></box>
            <box id="ghost"/>
            </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    let (item, ghost, kid) = (ui.find("item").unwrap(), ui.find("ghost").unwrap(), ui.find("kid").unwrap());
    // a click does not hit the ghost; picking does
    assert_ne!(ui.hit_test(140.0, 20.0), Some(ghost));
    assert_eq!(ui.node_at(140.0, 20.0), Some(ghost));
    assert_eq!(ui.node_at(30.0, 30.0), Some(kid));
    assert_eq!(ui.node_at(60.0, 55.0), Some(item));
    assert_eq!(ui.node_at(199.0, 199.0), Some(root));
    assert_eq!(ui.node_at(500.0, 500.0), None);

    let b = ui.box_model(item).unwrap();
    assert_eq!((b.margin_widths, b.border_widths, b.padding_widths), ([4.0, 6.0, 8.0, 10.0], [2.0; 4], [3.0; 4]));
    assert_eq!((b.border.x, b.border.y, b.border.width, b.border.height), (20.0, 14.0, 80.0, 200.0));
    assert_eq!((b.margin.x, b.margin.y, b.margin.width, b.margin.height), (10.0, 10.0, 96.0, 212.0));
    assert_eq!((b.padding.x, b.padding.width), (22.0, 76.0));
    assert_eq!((b.content.x, b.content.y, b.content.width, b.content.height), (25.0, 19.0, 70.0, 190.0));
    // scrolled: the boxes are where the node shows
    ui.scroll_to(ui.find("scroll").unwrap(), crate::ScrollOptions { y: Some(30.0), behavior: crate::ScrollBehavior::Instant, ..Default::default() });
    ui.update(200.0, 200.0);
    assert_eq!(ui.box_model(item).unwrap().border.y, -16.0);
    assert_eq!(ui.node_at(30.0, 12.0), Some(item));

    // the highlight is part of the frame, and goes away again
    let plain = ui.display_list().len();
    ui.set_highlight(Some(Highlight::new(item)));
    assert!(ui.needs_render(200.0, 200.0));
    let marked = ui.display_list().len();
    assert!(marked > plain + 4, "{plain} -> {marked}");
    assert_eq!(ui.highlight().map(|h| h.node), Some(item));
    ui.set_highlight(Some(Highlight { box_model: false, label: false, layout: false, ..Highlight::new(item) }));
    assert_eq!(ui.display_list().len(), plain + 2);
    ui.set_highlight(None);
    assert_eq!(ui.display_list().len(), plain);
}

#[test]
fn a_property_switched_off_and_on_keeps_its_edited_value() {
    let mut ui = ui_in(Mode::Debug);
    ui.set_stylesheet("theme", ".x { width: 10; height: 10 }").unwrap();
    let root = ui.load_markup(r#"<box id="root"><box id="a" class="x" style="opacity: 0.5"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 100.0);
    let a = ui.find("a").unwrap();
    let rule = ui.rule_target("theme", 0).unwrap();
    // a rule: edit, off, on
    let edit = ui.edit_style(&rule, "width", set("30")).unwrap();
    assert_eq!(ui.edit_style(&rule, "width", EditChange::Disable).unwrap(), edit);
    ui.update(100.0, 100.0);
    assert_ne!(width(&ui, "a"), 30.0);
    let off = &ui.style_of(&rule).unwrap().declarations[0];
    assert_eq!((off.value.as_str(), off.original.as_deref(), off.state), ("30", Some("10"), DeclState::Disabled));
    assert_eq!(ui.edit_style(&rule, "width", EditChange::Enable).unwrap(), edit);
    ui.update(100.0, 100.0);
    assert_eq!(width(&ui, "a"), 30.0);
    // off and on with the sheet's own value: no edit is left
    ui.edit_style(&rule, "height", EditChange::Disable).unwrap();
    assert_eq!(ui.style_edits().len(), 2);
    ui.edit_style(&rule, "height", EditChange::Enable).unwrap();
    assert_eq!(ui.style_edits().len(), 1);
    // the node's own value: off takes it away, on brings it back
    let own = StyleTarget::Node(a);
    ui.edit_style(&own, "opacity", EditChange::Disable).unwrap();
    ui.update(100.0, 100.0);
    assert_eq!(ui.computed(a, "opacity"), Some(Value::Float(1.0)));
    assert_eq!(ui.style_of(&own).unwrap().declarations.iter().map(|d| (d.name.as_str(), d.state)).collect::<Vec<_>>(), [("opacity", DeclState::Disabled)]);
    ui.edit_style(&own, "opacity", EditChange::Enable).unwrap();
    ui.update(100.0, 100.0);
    assert_eq!(ui.computed(a, "opacity"), Some(Value::Float(0.5)));
    assert_eq!(ui.style_edits().len(), 1);
}
