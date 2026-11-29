//! The showcase's two editors, headless: typing shows completion lists
//! from the live registry, colors have squares, and a pick of the color
//! picker changes the CSS text and so the demo on the stage.

use renderfi::{Action, Input, Key, NodeId, Region, Ui};
use rf_testkit::{Driver, TestApp, css};
use rf_widgets::code::{self, InlineKind};
use rf_widgets::skin::Scheme;
use showcase::Showcase;

struct App(Showcase);

impl Driver for App {
    fn input(&mut self, ui: &mut Ui, event: Input) -> Vec<Action> {
        self.0.input(ui, event)
    }
    fn take(&mut self, ui: &mut Ui, actions: Vec<Action>) -> Vec<Action> {
        self.0.take(ui, actions)
    }
    fn frame(&mut self, ui: &mut Ui) -> bool {
        self.0.frame(ui)
    }
    fn wake_at(&self) -> Option<f64> {
        self.0.wake_at()
    }
}

fn open_demo(id: &str) -> (TestApp<App>, NodeId, NodeId) {
    let mut ui = showcase::new_ui(Some(1));
    ui.set_time(0.0);
    let show = showcase::load_named(&mut ui, "default", Scheme::Dark);
    let mut t = TestApp::new(ui, App(show), showcase::SIZE);
    t.settle();
    let i = showcase::demos::find(id).unwrap_or_else(|| panic!("no demo {id}"));
    t.app.0.open(&mut t.ui, i);
    t.frame();
    let (sheet, page) = (t.ui.find("css-editor").unwrap(), t.ui.find("markup-editor").unwrap());
    (t, sheet, page)
}

fn shown(t: &mut TestApp<App>, ed: NodeId) -> Vec<String> {
    code::popups(&mut t.ui, ed).completions
}

fn text(t: &mut TestApp<App>, ed: NodeId) -> String {
    code::text(&mut t.ui, ed).unwrap()
}

#[test]
fn the_css_editor_completes_and_the_stage_follows() {
    let (mut t, sheet, _) = open_demo("transitions/color");
    let before = text(&mut t, sheet);
    t.click(css("#css-editor"));
    t.press("Ctrl+End");
    // a rule for a class of the demo's markup: the class completes
    t.type_text("\n.t-color .sw");
    assert!(shown(&mut t, sheet).contains(&"swatch".to_string()), "the classes of the markup: {:?}", shown(&mut t, sheet));
    t.key(Key::Enter);
    t.type_text(" {\nwid");
    assert_eq!(shown(&mut t, sheet)[0], "width");
    t.key(Key::Enter);
    t.type_text("210");
    t.press("Ctrl+Space");
    assert!(shown(&mut t, sheet).contains(&"210px".to_string()), "units after a number: {:?}", shown(&mut t, sheet));
    t.key(Key::Escape);
    t.type_text(";\nbackground-co");
    assert_eq!(shown(&mut t, sheet)[0], "background-color");
    t.key(Key::Enter);
    let colors = shown(&mut t, sheet);
    assert_eq!(colors[0], "Pick a color...", "{:?}", &colors[..colors.len().min(5)]);
    assert!(colors.contains(&"tomato".to_string()));
    t.type_text("toma");
    t.key(Key::Enter);
    let now = text(&mut t, sheet);
    assert!(now.len() > before.len() && now.contains(".t-color .swatch {\n") && now.contains("width: 210;") && now.contains("background-color: tomato"), "{}", &now[before.len()..]);
    // the edit applies after the pause, as every edit
    t.advance(showcase::DEBOUNCE + 0.05);
    t.frame();
    assert!(t.app.0.problems().is_empty(), "{:?}", t.app.0.problems());
    let swatch = t.ui.select(".copy .swatch").unwrap()[0];
    assert_eq!(t.ui.layout(swatch).unwrap().rect.width, 210.0);

    // the color has a square; the picker writes over it and the stage follows
    let line = now.lines().position(|l| l.contains("background-color: tomato")).unwrap();
    code::go_to_line(&mut t.ui, sheet, line);
    // (a painted frame: the editor knows its rows from its last paint)
    t.ui.prepare_frame(showcase::SIZE.0, showcase::SIZE.1);
    t.frame();
    let squares = code::inlines(&mut t.ui, sheet, line);
    assert_eq!(squares.iter().map(|i| i.kind).collect::<Vec<_>>(), [InlineKind::Color(0xFFFF_6347)]);
    let parts = t.ui.regions(sheet).unwrap();
    let square = Region::find(&parts, &format!("swatch:{line}.0")).expect("the square is in view").clone();
    t.click((square.rect.x + square.rect.width / 2.0, square.rect.y + square.rect.height / 2.0));
    t.frame();
    assert!(t.app.0.widgets.popup_open(), "the color picker");
    assert!(code::recolor(&mut t.ui, sheet, 0xFF00_80FF));
    t.frame();
    assert!(text(&mut t, sheet).contains("background-color: #0080ff"));
    t.key(Key::Escape);
    t.advance(showcase::DEBOUNCE + 0.05);
    t.frame();
    assert!(t.app.0.css().contains("background-color: #0080ff"));
    assert!(t.app.0.problems().is_empty(), "{:?}", t.app.0.problems());
}

#[test]
fn the_markup_editor_completes_tags_and_attributes() {
    let (mut t, _, page) = open_demo("transitions/color");
    // the Markup tab
    t.click(rf_testkit::text("Markup"));
    t.frame();
    t.click(css("#markup-editor"));
    t.press("Ctrl+End");
    t.type_text("\n<sli");
    assert_eq!(shown(&mut t, page)[0], "slider", "{:?}", shown(&mut t, page));
    assert!(code::popups(&mut t.ui, page).completion_doc.starts_with("<slider>  widget"));
    t.key(Key::Enter);
    t.type_text(" ");
    let attrs = shown(&mut t, page);
    assert!(attrs.contains(&"value".to_string()) && attrs.contains(&"on-change".to_string()), "{:?}", &attrs[..attrs.len().min(8)]);
    t.type_text("justify-c");
    t.key(Key::Enter);
    assert_eq!(&shown(&mut t, page)[..2], ["flex-start", "flex-end"]);
    // the showcase's own components complete too: they are types of the registry
    t.key(Key::Escape);
    let own: Vec<String> = t.ui.context().registry().ids().filter_map(|id| t.ui.context().registry().get(id).cloned()).filter(|ty| ty.component).filter_map(|ty| t.ui.context().atom_name(ty.name).map(|n| n.to_string())).collect();
    assert!(!own.is_empty(), "the showcase has components");
    code::set_text(&mut t.ui, page, "");
    t.click(css("#markup-editor"));
    t.type_text("<");
    let tags = shown(&mut t, page);
    assert!(own.iter().all(|c| tags.contains(c)), "{own:?}");
}
