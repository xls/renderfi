//! `Assist` with real `code-editor` widgets in a headless UI: typing shows
//! lists from the registry, accepted items go on to their values, colors
//! get squares and the picker, the pointer gets docs and image previews.
//! All input goes to the headless `Ui`.

use renderfi::{Action, Input, Key, Kind, NodeId, PropDesc, Region, TypeDesc, Ui};
use rf_complete::{Assist, Language};
use rf_testkit::{Driver, TestApp};
use rf_widgets::Widgets;
use rf_widgets::code::{self, InlineKind};

const MARKUP: &str = r#"<box style="flex-direction: column; width: 800; height: 600">
  <code-editor id="css" language="css" on-change="ed.change" on-request="ed.ask" style="flex-grow: 1; font-size: 13"/>
  <code-editor id="rfml" language="rfml" on-change="ed.change" on-request="ed.ask" style="flex-grow: 1; font-size: 13"/>
</box>"#;

/// The app part: the widgets, and the editors' events go to the assist.
struct Host {
    widgets: Widgets,
    assist: Assist,
}

impl Host {
    fn pump(&mut self, ui: &mut Ui, actions: Vec<Action>) -> Vec<Action> {
        for a in actions.iter().filter(|a| a.event == "emit" && a.name.starts_with("ed.")) {
            for event in code::take_events(ui, a.node) {
                self.assist.handle_with(ui, &mut self.widgets, a.node, &event);
            }
        }
        actions
    }
}

impl Driver for Host {
    fn input(&mut self, ui: &mut Ui, event: Input) -> Vec<Action> {
        let actions = self.widgets.input(ui, event);
        self.pump(ui, actions)
    }
    fn take(&mut self, ui: &mut Ui, actions: Vec<Action>) -> Vec<Action> {
        let actions = self.widgets.handle_all(ui, actions);
        self.pump(ui, actions)
    }
    fn frame(&mut self, ui: &mut Ui) -> bool {
        self.widgets.frame(ui)
    }
    fn wake_at(&self) -> Option<f64> {
        self.widgets.wake_at()
    }
}

type Test = TestApp<Host>;

fn open() -> (Test, NodeId, NodeId) {
    let mut ui = TestApp::widgets_ui();
    ui.set_time(0.0);
    let root = ui.load_markup(MARKUP).unwrap();
    ui.set_root(root).unwrap();
    ui.update(800.0, 600.0);
    let widgets = Widgets::new(&mut ui).unwrap();
    let (css, rfml) = (ui.find("css").unwrap(), ui.find("rfml").unwrap());
    let mut assist = Assist::new();
    assist.attach(&mut ui, css, Language::Css);
    assist.attach(&mut ui, rfml, Language::Markup);
    let mut t = TestApp::new(ui, Host { widgets, assist }, (800.0, 600.0));
    t.frame();
    (t, css, rfml)
}

/// Put `text` in the editor with the caret at its end, focused.
fn start(t: &mut Test, ed: NodeId, text: &str) {
    code::set_text(&mut t.ui, ed, text);
    let r = t.ui.layout(ed).unwrap().rect;
    t.click((r.x + 600.0, r.y + r.height - 6.0));
    code::set_selections(&mut t.ui, ed, &[(text.len(), text.len())]);
    code::take_events(&mut t.ui, ed);
    t.frame();
}

fn shown(t: &mut Test, ed: NodeId) -> Vec<String> {
    code::popups(&mut t.ui, ed).completions
}

fn text(t: &mut Test, ed: NodeId) -> String {
    code::text(&mut t.ui, ed).unwrap()
}

fn part(t: &mut Test, ed: NodeId, path: &str) -> Region {
    // (a painted frame: the editor knows its rows from its last paint)
    t.ui.prepare_frame(800.0, 600.0);
    t.frame();
    let parts = t.ui.regions(ed).unwrap();
    Region::find(&parts, path).unwrap_or_else(|| panic!("no part {path}")).clone()
}

/// Rest the pointer on the text place `offset` until the hover is asked
/// for and answered.
fn rest_on(t: &mut Test, ed: NodeId, offset: usize) {
    let back = code::selections(&mut t.ui, ed)[0];
    code::set_selections(&mut t.ui, ed, &[(offset, offset)]);
    let caret = part(t, ed, "caret:0").rect;
    code::set_selections(&mut t.ui, ed, &[back]);
    code::take_events(&mut t.ui, ed);
    t.move_to((caret.x + 3.0, caret.y + caret.height / 2.0));
    for dt in [0.0, 0.6, 0.0, 0.0] {
        t.ui.set_time(t.ui.now() + dt);
        t.ui.prepare_frame(800.0, 600.0);
        t.frame();
    }
    // (events the frames left: the request made inside a frame)
    for event in code::take_events(&mut t.ui, ed) {
        let Host { widgets, assist } = &mut t.app;
        assist.handle_with(&mut t.ui, widgets, ed, &event);
    }
    t.frame();
}

#[test]
fn typing_css_completes_properties_then_values() {
    let (mut t, css, _) = open();
    start(&mut t, css, ".card {\n  ");
    // a word starts: the properties
    t.type_text("al");
    let list = shown(&mut t, css);
    assert_eq!(&list[..3], ["align-content", "align-items", "align-self"], "the best matches first: {list:?}");
    assert!(code::popups(&mut t.ui, css).completion_doc.starts_with("align-content: enum"), "the doc of the selected item");
    // a dash is part of the word
    t.type_text("ign-i");
    assert_eq!(shown(&mut t, css), ["align-items"]);
    // the item goes in with its colon, and its values show at once
    t.key(Key::Enter);
    assert!(text(&mut t, css).starts_with(".card {\n  align-items: "));
    let values = shown(&mut t, css);
    assert!(values.contains(&"center".to_string()) && values.contains(&"flex-start".to_string()), "{values:?}");
    t.type_text("cen");
    t.key(Key::Enter);
    assert!(text(&mut t, css).starts_with(".card {\n  align-items: center"), "{}", text(&mut t, css));
    assert!(shown(&mut t, css).is_empty());
    // a colon and a space ask for the values of a typed property
    t.type_text(";\n  display:");
    t.type_text(" ");
    let values = shown(&mut t, css);
    assert!(values.contains(&"flex".to_string()) && values.contains(&"none".to_string()), "{values:?}");
    t.key(Key::Escape);
    // a space in a selector asks for nothing
    start(&mut t, css, ".a");
    t.type_text(" ");
    assert!(shown(&mut t, css).is_empty());
    // a pseudo-class after a colon
    t.type_text("button:");
    assert!(shown(&mut t, css).contains(&"hover".to_string()));
}

#[test]
fn typing_markup_completes_tags_attributes_and_values() {
    let (mut t, _, rfml) = open();
    start(&mut t, rfml, "<box>\n  ");
    t.type_text("<");
    let tags = shown(&mut t, rfml);
    assert_eq!(tags[0], "/box", "the closing tag of the open element first");
    assert!(tags.contains(&"slider".to_string()) && tags.contains(&"text".to_string()));
    t.type_text("sli");
    assert_eq!(shown(&mut t, rfml)[0], "slider");
    t.key(Key::Enter);
    assert_eq!(text(&mut t, rfml).lines().nth(1).unwrap().trim_end_matches('>'), "  <slider");
    // a space inside the tag: the attributes
    t.type_text(" ");
    let attrs = shown(&mut t, rfml);
    assert!(attrs.contains(&"value".to_string()) && attrs.contains(&"on-change".to_string()) && attrs.contains(&"align-items".to_string()), "{:?}", &attrs[..attrs.len().min(8)]);
    // an attribute goes in with its quotes, the caret between them, and its values show
    t.type_text("align-it");
    t.key(Key::Enter);
    let line = text(&mut t, rfml).lines().nth(1).unwrap().to_string();
    assert!(line.starts_with("  <slider align-items=\"\""), "{line}");
    let caret = code::selections(&mut t.ui, rfml)[0].0;
    assert_eq!(&text(&mut t, rfml)[caret - 1..caret + 1], "\"\"", "the caret is between the quotes");
    let values = shown(&mut t, rfml);
    assert!(values.contains(&"flex-start".to_string()) && values.contains(&"center".to_string()) && values.len() < 10, "{values:?}");
    t.type_text("cen");
    t.key(Key::Enter);
    assert!(text(&mut t, rfml).contains("<slider align-items=\"center\""));
    // a closing tag
    start(&mut t, rfml, "<box>\n  <text>Hi");
    t.type_text("</");
    assert_eq!(shown(&mut t, rfml), ["text", "box"]);
    t.key(Key::Enter);
    assert!(text(&mut t, rfml).starts_with("<box>\n  <text>Hi</text>"), "{}", text(&mut t, rfml));
}

#[test]
fn a_widget_registered_while_the_app_runs_completes() {
    let (mut t, _, rfml) = open();
    start(&mut t, rfml, "");
    t.type_text("<ga");
    assert!(!shown(&mut t, rfml).contains(&"gauge".to_string()));
    let desc = TypeDesc {
        name: "gauge".into(),
        base: Some("box".into()),
        doc: "A round gauge with a needle.".into(),
        props: vec![PropDesc::new("level", Kind::Float, 0.5).with_doc("Where the needle points, from 0 to 1.")],
        events: Vec::new(),
    };
    t.ui.context_mut().register_type(desc).unwrap();
    start(&mut t, rfml, "");
    t.type_text("<ga");
    assert_eq!(shown(&mut t, rfml)[0], "gauge");
    assert!(code::popups(&mut t.ui, rfml).completion_doc.contains("A round gauge with a needle."));
    t.key(Key::Enter);
    t.type_text(" le");
    assert_eq!(shown(&mut t, rfml)[0], "level");
    assert_eq!(t.app.assist.provider().catalog_builds(), 2, "one catalog per registry");
}

#[test]
fn colors_have_squares_and_the_picker_edits_them() {
    let (mut t, css, _) = open();
    start(&mut t, css, ":root { --test-ink: #4a8cff }\n.card {\n  background: hsl(120 100% 50%);\n  color: var(--test-ink);\n  border-color: \n}\n");
    assert_eq!(code::inlines(&mut t.ui, css, 2).iter().map(|i| i.kind).collect::<Vec<_>>(), [InlineKind::Color(0xFF00_FF00)]);
    // the variable is not a color for the UI yet: the sheet is not loaded
    assert!(code::inlines(&mut t.ui, css, 3).is_empty());
    let sheet = text(&mut t, css);
    // (the app applies the text when it is a whole sheet: here without the open declaration)
    t.ui.set_stylesheet("edited", &sheet.replace("  border-color: \n", "")).unwrap();
    t.frame();
    t.app.assist.refresh(&mut t.ui);
    assert_eq!(code::inlines(&mut t.ui, css, 3).iter().map(|i| i.kind).collect::<Vec<_>>(), [InlineKind::Color(0xFF4A_8CFF)], "the value in effect at the root");

    // a click on the square of the hsl() value: the picker writes hsl()
    let sq = part(&mut t, css, "swatch:2.0");
    t.click((sq.rect.x + sq.rect.width / 2.0, sq.rect.y + sq.rect.height / 2.0));
    t.frame();
    assert!(t.app.widgets.popup_open(), "the picker is open");
    assert!(code::recolor(&mut t.ui, css, 0xFF00_00FF));
    assert_eq!(text(&mut t, css).lines().nth(2).unwrap(), "  background: hsl(240 100% 50%);");
    assert!(code::recolor(&mut t.ui, css, 0xFFFF_0000));
    t.key(Key::Escape);
    t.frame();
    assert!(!t.app.widgets.popup_open());
    // the picks are one undo step
    assert!(code::undo(&mut t.ui, css));
    assert_eq!(text(&mut t, css), sheet);

    // "Pick a color..." of the list puts a color in and opens the picker on it
    let at = sheet.find("border-color: ").unwrap() + "border-color: ".len();
    t.click((10.0, 10.0));
    let r = t.ui.layout(css).unwrap().rect;
    t.click((r.x + 600.0, r.y + r.height - 6.0));
    code::set_selections(&mut t.ui, css, &[(at, at)]);
    t.frame();
    t.press("Ctrl+Space");
    assert_eq!(shown(&mut t, css)[0], "Pick a color...", "{:?}", &shown(&mut t, css)[..4]);
    t.key(Key::Enter);
    t.frame();
    assert_eq!(text(&mut t, css).lines().nth(4).unwrap(), "  border-color: #808080");
    assert!(t.app.widgets.popup_open(), "the picker opened on the new color");
    assert_eq!(code::color_edit(&mut t.ui, css).map(|e| e.color), Some(0xFF80_8080));
    assert!(code::recolor(&mut t.ui, css, 0xFF12_AB34));
    assert_eq!(text(&mut t, css).lines().nth(4).unwrap(), "  border-color: #12ab34");
}

#[test]
fn hover_docs_and_image_previews() {
    let (mut t, css, rfml) = open();
    let dir = std::env::temp_dir().join(format!("rf-complete-editor-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("img")).unwrap();
    let picture = renderfi::rf_image::ImageBuf::new(4, 2, vec![0xFFFF_0000; 8]).unwrap();
    t.ui.image_codecs().save(&picture, &dir.join("img/dot.png"), &renderfi::rf_image::EncodeOptions::default()).unwrap();
    t.ui.set_assets(renderfi::DirAssets::new(&dir));

    let sheet = "slider {\n  flex-direction: column;\n  background-image: url(img/dot.png);\n  mask-image: url(img/nope.png);\n}\n";
    start(&mut t, css, sheet);
    // a property: its doc from the registry
    rest_on(&mut t, css, sheet.find("flex-direction").unwrap() + 4);
    let p = code::popups(&mut t.ui, css);
    assert!(p.hover.as_deref().is_some_and(|h| h.starts_with("flex-direction: enum, default `row`")), "{:?}", p.hover);
    assert_eq!(p.picture, None);
    // a type selector
    rest_on(&mut t, css, 2);
    assert!(code::popups(&mut t.ui, css).hover.is_some_and(|h| h.starts_with("<slider>  widget")));
    // an image path: the picture, drawn larger by a whole factor, with its size and format
    rest_on(&mut t, css, sheet.find("img/dot").unwrap() + 5);
    let p = code::popups(&mut t.ui, css);
    let pic = p.picture.expect("a picture in the tooltip");
    assert_eq!((pic.width, pic.height, pic.vector), (48.0, 24.0, false));
    assert_eq!(t.ui.image_size(&pic.src), Some((4, 2)), "loaded through the UI");
    assert_eq!(p.hover.as_deref(), Some("4 x 2 px, PNG"));
    // the tooltip is on screen with the picture: red pixels in the editor
    let shot = t.screenshot();
    let red = (0..300u32).flat_map(|y| (0..800u32).map(move |x| (x, y))).filter(|&(x, y)| shot.pixel(x, y) & 0x00FF_FFFF == 0x00FF_0000).count();
    assert!(red >= 40 * 20, "{red} red pixels");
    // a file that is not there: the reason, no picture
    rest_on(&mut t, css, sheet.find("img/nope").unwrap() + 5);
    let p = code::popups(&mut t.ui, css);
    assert_eq!(p.hover.as_deref(), Some("img/nope.png: no such file in the assets"));
    assert_eq!(p.picture, None);
    assert_eq!(text(&mut t, css), sheet, "hovering changes no text");

    // markup: a tag, an attribute, an icon of the widgets
    let page = "<box>\n  <slider value=\"3\"/>\n  <svg src=\"rf-check\"/>\n</box>\n";
    start(&mut t, rfml, page);
    rest_on(&mut t, rfml, page.find("slider").unwrap() + 2);
    assert!(code::popups(&mut t.ui, rfml).hover.is_some_and(|h| h.starts_with("<slider>  widget")));
    rest_on(&mut t, rfml, page.find("value").unwrap() + 2);
    assert!(code::popups(&mut t.ui, rfml).hover.is_some_and(|h| h.starts_with("value: float")));
    rest_on(&mut t, rfml, page.find("rf-check").unwrap() + 3);
    let pic = code::popups(&mut t.ui, rfml).picture.expect("the icon");
    assert_eq!((pic.src.as_str(), pic.vector), ("rf-check", true));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn numbers() {
    use renderfi::time::Instant;
    let (mut t, css, rfml) = open();
    // the catalog of the registry: once
    let begin = Instant::now();
    let catalog = t.app.assist.provider().catalog(&t.ui);
    let first = begin.elapsed();
    let (types, props, css_props) = (catalog.types.len(), catalog.types.iter().map(|t| t.props.len()).sum::<usize>(), catalog.css.len());
    let begin = Instant::now();
    let fresh = rf_complete::Catalog::build(&t.ui);
    let build = begin.elapsed();
    assert_eq!(fresh.types.len(), types);
    eprintln!("catalog: {types} types, {props} attributes, {css_props} CSS properties; built in {build:?} (the first use took {first:?})");

    // a big file: 200,000 lines of CSS, the request at its end
    let mut big = String::new();
    for i in 0..50_000 {
        big.push_str(&format!(".row-{i} {{\n  color: #336699;\n  padding: {}px 8px;\n}}\n", i % 40));
    }
    big.push_str(".last {\n  align-items: ");
    let begin = Instant::now();
    code::set_text(&mut t.ui, css, &big);
    t.frame();
    eprintln!("a file of {} lines ({} MB) opened in {:?}", big.lines().count(), big.len() / 1_000_000, begin.elapsed());
    let at = big.len();
    let r = t.ui.layout(css).unwrap().rect;
    t.click((r.x + 600.0, r.y + r.height - 6.0));
    code::set_selections(&mut t.ui, css, &[(at, at)]);
    t.frame();
    let timed = |t: &mut Test, ed: NodeId, at: usize, n: u32| {
        let begin = Instant::now();
        for _ in 0..n {
            assert!(t.app.assist.complete(&mut t.ui, ed, at, None));
        }
        begin.elapsed() / n
    };
    let values = timed(&mut t, css, at, 200);
    assert!(shown(&mut t, css).contains(&"center".to_string()));
    code::set_text(&mut t.ui, css, ".a {\n  ");
    let props_list = timed(&mut t, css, 7, 200);
    code::set_text(&mut t.ui, rfml, "<box>\n  <");
    let tags = timed(&mut t, rfml, 9, 200);
    code::set_text(&mut t.ui, rfml, "<slider ");
    let attrs = timed(&mut t, rfml, 8, 200);
    eprintln!("completion requests: values at the end of 200,000 lines {values:?}; all CSS properties {props_list:?}; all tags {tags:?}; the attributes of a tag {attrs:?}");

    // a frame of the big file with the color squares and without
    code::set_text(&mut t.ui, css, &big);
    // (the colors of the whole file first: that work runs on idle frames)
    for _ in 0..400 {
        t.ui.set_time(t.ui.now() + 0.016);
        t.ui.prepare_frame(800.0, 600.0);
        t.frame();
    }
    let frame = |t: &mut Test, n: u32| {
        let begin = Instant::now();
        for i in 0..n {
            // (another caret each time, so each frame paints the editor)
            code::set_selections(&mut t.ui, css, &[(i as usize, i as usize)]);
            t.ui.prepare_frame(800.0, 600.0);
            t.frame();
        }
        begin.elapsed() / n
    };
    let with = frame(&mut t, 200);
    code::set_line_decorator(&mut t.ui, css, None);
    let without = frame(&mut t, 200);
    eprintln!("a painted frame of the big file: {with:?} with color squares, {without:?} without");

    let scanner = t.app.assist.provider().scanner(&t.ui, Language::Css);
    let line = "  border: 1px solid rgb(10 20 30 / 0.5); background: linear-gradient(#fff 0%, #000 100%);";
    let begin = Instant::now();
    let mut found = 0;
    for _ in 0..20_000 {
        found += scanner.line(line).len();
    }
    eprintln!("the colors and numbers of a line: {:?}", begin.elapsed() / 20_000);
    assert_eq!(found, 20_000 * 6);
    assert_eq!(t.app.assist.provider().catalog_builds(), 1, "one catalog for all of it");
    // generous limits: these catch a request that reads the whole file
    assert!(values < std::time::Duration::from_millis(20), "{values:?}");
    assert!(with < without * 3 + std::time::Duration::from_millis(2), "{with:?} against {without:?}");
}

/// The text of every rich text piece under `node`, block by block.
fn blocks_of(ui: &Ui, node: NodeId) -> Vec<String> {
    let ctx = ui.context();
    ctx.node(node)
        .unwrap()
        .children
        .iter()
        .map(|&b| {
            let pieces = &ctx.node(b).unwrap().children;
            if pieces.is_empty() {
                ui.get(b, "text").unwrap().as_str().unwrap_or("").to_string()
            } else {
                pieces.iter().map(|&p| ui.get(p, "text").unwrap().as_str().unwrap_or("").to_string()).collect()
            }
        })
        .collect()
}

/// The two cases of the user: `cursor` (a long enum doc beside a list of
/// attributes) and `toast` (a short list with a short doc). The doc is its
/// own window; the list keeps its size; the values are a compact list.
#[test]
fn the_doc_window_beside_the_list() {
    let (mut t, _, rfml) = open();
    start(&mut t, rfml, "<box>\n  <slider ");
    t.type_text("c");
    t.frame();
    // the list of attributes: find `cursor` and select it
    let list = shown(&mut t, rfml);
    let at = list.iter().position(|l| l == "cursor").unwrap_or_else(|| panic!("cursor in {list:?}"));
    let first = t.app.widgets.overlays_of(rfml);
    assert_eq!(first.len(), 2, "the list and the doc window beside it");
    let list_rect = t.ui.screen_rect(first[0]).unwrap();
    for _ in 0..at {
        t.key(Key::Down);
    }
    t.frame();
    let pops = t.app.widgets.overlays_of(rfml);
    let (popup, details) = (t.ui.screen_rect(pops[0]).unwrap(), t.ui.screen_rect(pops[1]).unwrap());
    assert_eq!((popup.width, popup.height), (list_rect.width, list_rect.height), "the list keeps its size with a long doc");
    assert!(details.x >= popup.x + popup.width - 1.0 || details.x + details.width <= popup.x + 1.0 || details.y >= popup.y + popup.height - 1.0, "beside: {details:?} {popup:?}");
    assert!(details.height <= 320.0 && details.width <= 420.0, "its own size limits: {details:?}");
    let blocks = blocks_of(&t.ui, pops[1]);
    assert!(blocks[0].starts_with("cursor: enum, default "), "{blocks:?}");
    assert!(blocks[1].starts_with("Values: auto, default,") && blocks[1].contains("more"), "a compact list: {blocks:?}");
    assert!(!blocks.iter().any(|b| b.contains(" | ")), "no raw value line: {blocks:?}");
    // the values are code spans
    let ctx = t.ui.context();
    let values = ctx.node(pops[1]).unwrap().children[1];
    let code_ty = ctx.registry().find(ctx.intern("code")).unwrap();
    assert!(ctx.node(values).unwrap().children.iter().any(|&p| ctx.node(p).unwrap().ty == code_ty));
    // Ctrl+Space: the doc off and on
    t.press("Ctrl+Space");
    t.frame();
    assert_eq!(t.app.widgets.overlays_of(rfml).len(), 1);
    t.press("Ctrl+Space");
    t.frame();
    assert_eq!(t.app.widgets.overlays_of(rfml).len(), 2);
    t.key(Key::Escape);

    // `toast`: a short list of types, a short doc beside it
    start(&mut t, rfml, "<box>\n  <");
    t.type_text("toast");
    t.frame();
    let pops = t.app.widgets.overlays_of(rfml);
    assert_eq!(pops.len(), 2);
    let blocks = blocks_of(&t.ui, pops[1]);
    assert!(blocks[0].starts_with("<toast>") && blocks.len() >= 2, "the head and the doc as paragraphs: {blocks:?}");
}

/// A script host with editor help: members after `ui.`, the doc of a
/// name, signature help in a call.
struct Members;

impl renderfi::ScriptHost for Members {
    fn load(&self, _: &mut Ui, _: &std::sync::Arc<renderfi::ScriptSection>) -> Result<(), Vec<renderfi::ScriptDiagnostic>> {
        Ok(())
    }
    fn unload(&self, _: &mut Ui, _: &std::sync::Arc<renderfi::ScriptSection>) {}
    fn reload(&self, _: &mut Ui, _: &std::sync::Arc<renderfi::ScriptSection>, _: &str) -> Result<(), Vec<renderfi::ScriptDiagnostic>> {
        Ok(())
    }
    fn call(&self, _: &mut Ui, _: &std::sync::Arc<renderfi::ScriptSection>, _: &renderfi::ScriptCall) -> bool {
        false
    }
    fn complete(&self, _: &mut Ui, q: &renderfi::ScriptQuery) -> Option<renderfi::ScriptCompletions> {
        use renderfi::{ScriptItem, ScriptItemKind};
        let before = &q.text[..q.offset];
        let dot = before.rfind('.')?;
        let items = ["setProperty", "getProperty"].map(|m| ScriptItem { detail: "Context".into(), doc: format!("**{m}** of the context"), ..ScriptItem::new(m, ScriptItemKind::Method) });
        Some(renderfi::ScriptCompletions { start: dot + 1, items: items.into_iter().filter(|i| i.label.starts_with(&before[dot + 1..])).collect() })
    }
    fn hover(&self, _: &mut Ui, q: &renderfi::ScriptQuery) -> Option<renderfi::ScriptHover> {
        Some(renderfi::ScriptHover { start: q.offset.saturating_sub(1), end: q.offset + 1, text: "the **context**".into() })
    }
    fn signature(&self, _: &mut Ui, q: &renderfi::ScriptQuery) -> Option<renderfi::ScriptSignature> {
        Some(renderfi::ScriptSignature { label: "setProperty(Node n, string name)".into(), params: vec![(12, 18), (20, 31)], active: q.text[..q.offset].matches(',').count(), doc: String::new() })
    }
}

#[test]
fn an_editor_with_script_code_asks_the_script_host() {
    let (mut t, css, _) = open();
    t.ui.register_script_host(&["text/x-members"], std::sync::Arc::new(Members)).unwrap();
    // a section to show: its host answers for the editor
    t.ui.load_markup(r#"<box><script type="text/x-members">ui.get</script></box>"#).unwrap();
    // region: attach-script
    // the editor shows the code of a script section (or a script file of a
    // host: ScriptTarget::File); the host of the code answers its requests,
    // as `assist.handle` gets them
    let id = t.ui.scripts()[0].id;
    t.app.assist.attach_script(&mut t.ui, css, renderfi::ScriptTarget::Section(id));
    // endregion
    assert_eq!(t.ui.get(css, "completion-triggers").ok().as_ref().and_then(renderfi::Value::as_str), Some(".:"));
    start(&mut t, css, "void f() { ui");
    t.type_text(".");
    assert_eq!(shown(&mut t, css), ["setProperty", "getProperty"], "`.` asks the host");
    t.type_text("s");
    assert_eq!(shown(&mut t, css), ["setProperty"], "typing filters the host's list");
    assert!(code::popups(&mut t.ui, css).completion_doc.contains("**setProperty**"), "the doc window shows the host's doc");
    t.key(Key::Enter);
    assert_eq!(text(&mut t, css), "void f() { ui.setProperty");
    t.type_text("(a, ");
    let sig = code::popups(&mut t.ui, css).signature.expect("signature help from the host");
    assert_eq!((sig.active, sig.params.len()), (1, 2));
    rest_on(&mut t, css, 12);
    assert_eq!(code::popups(&mut t.ui, css).hover.as_deref(), Some("the **context**"));
    // detach: the editor's own requests are no longer answered
    t.app.assist.detach(&mut t.ui, css);
    assert!(t.app.assist.script_of(css).is_none());
}
