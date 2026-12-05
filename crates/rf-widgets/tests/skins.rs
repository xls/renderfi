//! The skins: every built-in skin shows every widget without a warning,
//! dark and light, with the popups open too; the gallery (examples/skins)
//! as goldens per skin and side; skins switch at run time; a skin's CSS
//! reaches the parts, the icons and the metrics.

#[path = "../../../examples/skins/demo.rs"]
mod demo;

use demo::{Gallery, SIZE, node};
use renderfi::{Input, Key, Modifiers, PointerButton, Ui, Value};
use rf_testkit::Golden;
use rf_widgets::skin::{self, Scheme, Skin};
use std::path::PathBuf;

const SCHEMES: [Scheme; 2] = [Scheme::Dark, Scheme::Light];

fn open(skin: Skin, scheme: Scheme) -> (Ui, Gallery) {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let mut g = demo::load(&mut ui, skin, scheme);
    g.settle(&mut ui);
    // (small glass of Liquid Glass turns light or dark with its backdrop
    // once it is measured, as a window shows it a frame or two after it opens)
    if skin == Skin::LiquidGlass {
        measure(&mut ui, &mut g);
    }
    (ui, g)
}

/// Render (so every paint runs) and fail on any warning.
fn no_warnings(ui: &mut Ui, what: &str) {
    let (w, h) = SIZE;
    let _ = ui.render(w as u32, h as u32, 1.0);
    let warnings = ui.take_warnings();
    assert!(warnings.is_empty(), "{what}: {warnings:#?}");
}

fn escape(ui: &mut Ui, g: &mut Gallery) {
    for pressed in [true, false] {
        g.input(ui, Input::Key { key: Key::Escape, pressed, mods: Modifiers::default() });
    }
    g.settle(ui);
}

/// The type names of all nodes below the root.
fn types_in(ui: &Ui) -> Vec<String> {
    let ctx = ui.context();
    let mut names: Vec<String> = ctx.tree().iter().filter_map(|n| ctx.registry().get(n.ty)).filter_map(|t| ctx.atom_name(t.name)).map(|n| n.to_string()).collect();
    names.sort();
    names.dedup();
    names
}

#[test]
fn the_gallery_has_every_widget() {
    let (ui, _g) = open(Skin::Default, Scheme::Dark);
    let have = types_in(&ui);
    let widgets = [
        "button", "input", "select", "combo-box", "checkbox", "toggle", "radio-group", "radio", "segmented", "slider", "number-field", "color-picker",
        "date-picker", "time-picker", "search-field", "password-field", "progress", "spinner", "menu-bar", "menu", "toolbar", "tabs", "breadcrumbs",
        "accordion", "time-ruler", "tree-view", "property-grid", "data-grid", "code-editor", "dock", "dialog", "context-menu",
    ];
    for w in widgets {
        assert!(have.iter().any(|t| t == w), "the gallery has no <{w}>");
    }
}

#[test]
fn every_widget_renders_without_warnings_in_every_skin() {
    for skin in Skin::ALL {
        for scheme in SCHEMES {
            let what = format!("{} {}", skin.name(), scheme.class());
            let (mut ui, mut g) = open(skin, scheme);
            no_warnings(&mut ui, &what);
            // every kind of popup: a list, the combo's list, the calendar, the color picker, a menu
            for id in ["select", "color", "menu-file"] {
                let n = node(&ui, id);
                g.click(&mut ui, n);
                assert!(g.widgets.popup_open(), "{what}: #{id} opens a popup");
                no_warnings(&mut ui, &format!("{what}, popup of #{id}"));
                escape(&mut ui, &mut g);
                assert!(!g.widgets.popup_open(), "{what}: Escape closes the popup of #{id}");
            }
            for (id, part) in [("combo", "combo-arrow"), ("date", "date-button")] {
                let button = descendant(&ui, node(&ui, id), part);
                g.click(&mut ui, button);
                assert!(g.widgets.popup_open(), "{what}: the {part} opens a popup");
                no_warnings(&mut ui, &format!("{what}, popup of #{id}"));
                escape(&mut ui, &mut g);
            }
            // a context menu
            let menu = node(&ui, "context");
            g.widgets.open_context_menu(&mut ui, menu, 400.0, 300.0).unwrap();
            g.settle(&mut ui);
            no_warnings(&mut ui, &format!("{what}, context menu"));
            escape(&mut ui, &mut g);
            // a tooltip: the pointer rests on a button
            let r = ui.screen_rect(node(&ui, "toast")).unwrap();
            g.input(&mut ui, Input::PointerMove { x: r.x + 4.0, y: r.y + 4.0 });
            g.settle(&mut ui);
            assert!(g.widgets.tooltip_node().is_some(), "{what}: a tooltip shows");
            no_warnings(&mut ui, &format!("{what}, tooltip"));
            // the dialog, toasts and a menu over them; the keyboard focus on a few widgets
            g.show_overlays(&mut ui);
            no_warnings(&mut ui, &format!("{what}, overlays"));
            escape(&mut ui, &mut g);
            for id in ["check", "slider", "select", "number", "name", "tabs"] {
                let n = node(&ui, id);
                ui.focus(Some(n));
                g.settle(&mut ui);
                no_warnings(&mut ui, &format!("{what}, focus on #{id}"));
            }
        }
    }
}

/// The first node of type `ty` below `root`.
fn descendant(ui: &Ui, root: renderfi::NodeId, ty: &str) -> renderfi::NodeId {
    let ctx = ui.context();
    let want = ctx.registry().find(ctx.intern(ty)).unwrap_or_else(|| panic!("no type {ty}"));
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        let node = ctx.node(n).unwrap();
        if node.ty == want {
            return n;
        }
        stack.extend(node.children.iter().rev());
    }
    panic!("no <{ty}> below the node");
}

fn golden() -> Golden {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    Golden::new(here.join("tests/golden"), here.join("../../out/golden"))
}

#[test]
fn golden_gallery_per_skin_dark_and_light() {
    let (w, h) = SIZE;
    for skin in Skin::ALL {
        for scheme in SCHEMES {
            let (mut ui, mut g) = open(skin, scheme);
            let name = format!("skins-{}-{}", skin.name(), scheme.class());
            // the tree as text and a hash of the pixels; on a difference
            // the picture goes to out/golden for a look
            golden().check(&name).text("txt", &ui.dump_tree()).hash(&ui.render(w as u32, h as u32, 1.0)).finish();
            g.show_overlays(&mut ui);
            if skin == Skin::LiquidGlass {
                measure(&mut ui, &mut g);
            }
            golden().check(&format!("{name}-overlays")).text("txt", &ui.dump_tree()).hash(&ui.render(w as u32, h as u32, 1.0)).finish();
        }
    }
}

/// Liquid Glass with tinted (clarity 0) and clear (clarity 1) glass, and
/// the Clear variant (`Setting::GlassVariant`), dark and light, with the
/// overlays open (the dialog, toasts and a menu over the page: there the
/// glass shows most). The default clarity of Regular glass is in the
/// goldens above.
#[test]
fn golden_liquid_glass_tinted_and_clear() {
    let (w, h) = SIZE;
    for (variant, clarity) in [(0.0, Some(0.0)), (0.0, Some(1.0)), (1.0, None)] {
        for scheme in SCHEMES {
            let (mut ui, mut g) = open(Skin::LiquidGlass, scheme);
            skin::set_setting(&mut ui, skin::Setting::GlassVariant, variant);
            if let Some(c) = clarity {
                skin::set_setting(&mut ui, skin::Setting::GlassClarity, c);
            }
            g.show_overlays(&mut ui);
            measure(&mut ui, &mut g);
            let name = match clarity {
                Some(c) => format!("skins-liquid-glass-{}-clarity-{c}", scheme.class()),
                None => format!("skins-liquid-glass-{}-clear", scheme.class()),
            };
            golden().check(&name).text("txt", &ui.dump_tree()).hash(&ui.render(w as u32, h as u32, 1.0)).finish();
        }
    }
}

/// The gallery laid out at `width` (and the gallery's height).
fn at_width(ui: &mut Ui, g: &mut Gallery, width: f32, height: f32) {
    for _ in 0..4 {
        ui.update(width, height);
        g.frame(ui);
    }
    ui.update(width, height);
}

/// The layout of the page in a narrow and in a wide window, as text: the
/// fields keep two columns of the same width, and nothing jumps to the
/// other side when the window grows.
#[test]
fn golden_layout_narrow_and_wide() {
    for width in [960.0, 1800.0] {
        let (mut ui, mut g) = open(Skin::Default, Scheme::Dark);
        at_width(&mut ui, &mut g, width, SIZE.1);
        golden().check(&format!("skins-layout-{width}")).text("txt", &ui.dump_tree()).finish();
        // the two columns of the Fields card: same width, same left edges row by row
        let rect = |id: &str| ui.screen_rect(node(&ui, id)).unwrap();
        let (name, number, slider, date) = (rect("name"), rect("number"), rect("slider"), rect("date"));
        for r in [number, slider, date] {
            assert_eq!((r.x, r.width), (name.x, name.width), "at {width}: the first column lines up");
        }
        let password = ui.screen_rect(descendant(&ui, ui.context().root().unwrap(), "password-field")).unwrap();
        assert!((password.width - name.width).abs() < 0.5, "at {width}: the columns have the same width: {password:?} {name:?}");
        assert!(password.x > name.x + name.width, "at {width}: the password field is right of the name");
    }
}

/// A window smaller than the cards need: the page scrolls both ways (the
/// cards keep a smallest size), and its scroll bars show.
#[test]
fn a_small_window_scrolls_the_page_with_bars() {
    let (mut ui, mut g) = open(Skin::Default, Scheme::Dark);
    let (w, h) = (640.0, 420.0);
    at_width(&mut ui, &mut g, w, h);
    let page = node(&ui, "page");
    let l = ui.layout(page).unwrap();
    let (over_x, over_y) = (l.content_size.0 - l.rect.width, l.content_size.1 - l.rect.height);
    assert!(over_x > 100.0 && over_y > 100.0, "the page scrolls: {over_x} x {over_y}");
    // the thumbs: lighter than the page next to them, at the right and at the bottom
    let r = ui.screen_rect(page).unwrap();
    let s = ui.render(w as u32, h as u32, 1.0);
    let light = |x: f32, y: f32| {
        let p = s.pixel(x as u32, y as u32);
        ((p >> 16) & 0xFF) + ((p >> 8) & 0xFF) + (p & 0xFF)
    };
    let bg = light(r.x + r.width - 30.0, r.y + 5.0).min(light(r.x + 5.0, r.y + 5.0));
    let right = (0..30).map(|i| light(r.x + r.width - 5.0, r.y + 4.0 + i as f32)).max().unwrap();
    let bottom = (0..30).map(|i| light(r.x + 4.0 + i as f32, r.y + r.height - 5.0)).max().unwrap();
    assert!(right > bg + 30 && bottom > bg + 30, "the bars show: {right} and {bottom} over {bg}");
    no_warnings(&mut ui, "a small window");
}

#[test]
fn a_skin_switches_at_run_time_and_keeps_the_page() {
    let (mut ui, mut g) = open(Skin::Default, Scheme::Dark);
    let button = node(&ui, "ask");
    let nodes = ui.context().tree().iter().count();
    let radius = |ui: &Ui| ui.layout(button).unwrap().style.paint.border_radius;
    assert_eq!(radius(&ui), 4.0);
    // the segmented control at the top picks the skin
    let harbor = ui.context().tree().iter().find(|n| ui.get(n.id, "value") == Ok(Value::from("harbor"))).map(|n| n.id).expect("the Harbor segment");
    g.click(&mut ui, harbor);
    assert_eq!(g.skin, Skin::Harbor);
    assert_eq!(radius(&ui), 5.0);
    g.set_skin(&mut ui, Skin::Mono);
    g.settle(&mut ui);
    assert_eq!(radius(&ui), 0.0);
    // the same nodes: a skin is only a stylesheet
    assert_eq!(ui.context().tree().iter().count(), nodes);
    // the scheme is a class on the root
    let bg = |ui: &Ui| ui.css_var(button, "--rf-bg").map(str::to_string);
    let dark = bg(&ui);
    g.set_scheme(&mut ui, Scheme::Light);
    g.settle(&mut ui);
    assert_ne!(bg(&ui), dark);
    // the default look and the skin are two sheets, in this order
    let names: Vec<&str> = ui.stylesheet_names().collect();
    let at = |name: &str| names.iter().position(|n| *n == name).unwrap_or_else(|| panic!("no sheet {name}"));
    assert!(at(skin::STYLE_SHEET) < at(skin::CODE_SHEET) && at(skin::CODE_SHEET) < at(skin::SKIN_SHEET));
    no_warnings(&mut ui, "after the switches");
}

#[test]
fn a_skin_of_your_own_sets_icons_metrics_and_native_parts() {
    let (mut ui, mut g) = open(Skin::Default, Scheme::Dark);
    ui.add_svg("my-check", r#"<svg viewBox="0 0 20 10"><rect width="20" height="10" fill="currentColor"/></svg>"#).unwrap();
    let css = r#"
        .check-mark { icon: my-check; width: 20; height: 10 }
        tree-view { row-height: 30; indent: 24 }
        slider-thumb { width: 24 } slider-rail { right: 24 }
        :root { --rf-grid-row-height: 40; --rf-tooltip-delay: 2s; --rf-scrollbar-size: 9 }
    "#;
    skin::set_css(&mut ui, css).unwrap();
    g.settle(&mut ui);
    // an icon of a part
    let mark = rf_widgets::tree::find_class(&ui, node(&ui, "check"), "check-mark").expect("the check mark");
    assert_eq!((ui.layout(mark).unwrap().rect.width, ui.layout(mark).unwrap().rect.height), (20.0, 10.0));
    // metrics of widgets made of nodes
    let rows: Vec<f32> = g.widgets.tree_visible(node(&ui, "outline")).iter().take(2).filter_map(|&i| g.widgets.tree_row(node(&ui, "outline"), i)).map(|r| ui.layout(r).unwrap().rect.height).collect();
    assert_eq!(rows, [30.0, 30.0]);
    let thumb = descendant(&ui, node(&ui, "slider"), "slider-thumb");
    assert_eq!(ui.layout(thumb).unwrap().rect.width, 24.0);
    // a native widget reads its variables
    let grid = node(&ui, "grid");
    let (first, second) = (rf_widgets::datagrid::cell_rect(&mut ui, grid, 0, 0).unwrap(), rf_widgets::datagrid::cell_rect(&mut ui, grid, 1, 0).unwrap());
    assert_eq!((first.height, second.y - first.y), (40.0, 40.0));
    // a delay: no tooltip after the default half second
    let r = ui.screen_rect(node(&ui, "toast")).unwrap();
    g.input(&mut ui, Input::PointerMove { x: r.x + 4.0, y: r.y + 4.0 });
    let (w, h) = SIZE;
    ui.set_time(ui.now() + 1.0);
    ui.update(w, h);
    g.frame(&mut ui);
    assert!(g.widgets.tooltip_node().is_none());
    ui.set_time(ui.now() + 1.5);
    ui.update(w, h);
    g.frame(&mut ui);
    assert!(g.widgets.tooltip_node().is_some());
    no_warnings(&mut ui, "a skin of one's own");
}

#[test]
fn the_platform_skin_is_one_of_the_built_in_ones() {
    let (mut ui, mut g) = open(Skin::Default, Scheme::Dark);
    let skin = g.widgets.use_platform_skin(&mut ui);
    assert_eq!(skin, Skin::platform());
    if cfg!(target_os = "linux") {
        assert_eq!(skin, Skin::Default);
    }
    g.settle(&mut ui);
    no_warnings(&mut ui, "the platform skin");
}

#[test]
fn parts_are_reached_with_part_selectors() {
    let (mut ui, mut g) = open(Skin::Default, Scheme::Dark);
    let css = r#"
        slider::part(thumb) { width: 30 }
        slider::part(rail) { right: 30 }
        checkbox:checked::part(box) { border-radius: 7 }
        number-field::part(dec) { width: 21 }
        popup::part(item) { height: 31 }
        dialog::part(title) { font-size: 20 }
        tree-view::part(row) { border-radius: 9 }
    "#;
    skin::set_css(&mut ui, css).unwrap();
    g.settle(&mut ui);
    let width = |ui: &Ui, id: &str, ty: &str| ui.layout(descendant(ui, node(ui, id), ty)).unwrap().rect.width;
    assert_eq!(width(&ui, "slider", "slider-thumb"), 30.0);
    assert_eq!(width(&ui, "number", "number-arrow"), 21.0);
    let radius = |ui: &Ui, n: renderfi::NodeId| ui.layout(n).unwrap().style.paint.border_radius;
    assert_eq!(radius(&ui, descendant(&ui, node(&ui, "check"), "check-box")), 7.0);
    assert_eq!(radius(&ui, descendant(&ui, node(&ui, "outline"), "tree-row")), 9.0);
    // the rows of a popup, once it shows
    let select = node(&ui, "select");
    g.click(&mut ui, select);
    let popup = g.widgets.popup_node().expect("the list");
    assert_eq!(ui.layout(descendant(&ui, popup, "popup-item")).unwrap().rect.height, 31.0);
    escape(&mut ui, &mut g);
    g.open_dialog(&mut ui);
    g.settle(&mut ui);
    assert_eq!(ui.layout(descendant(&ui, node(&ui, "dialog"), "dialog-title")).unwrap().style.text.font_size, 20.0);
    // a part knows its widget and its names
    let thumb = descendant(&ui, node(&ui, "slider"), "slider-thumb");
    assert_eq!(ui.component_host(thumb), Some(node(&ui, "slider")));
    assert_eq!(ui.get(thumb, "part"), Ok(Value::from("thumb")));
    assert_eq!(rf_widgets::tree::part_names("number-arrow", "dec"), "arrow dec");
    assert_eq!(rf_widgets::tree::part_names("svg", "check-mark"), "mark");
    assert_eq!(rf_widgets::tree::part_names("svg", ""), "icon");
    no_warnings(&mut ui, "part selectors");
}

#[test]
fn a_component_is_the_template_of_a_part() {
    // defined before the widgets build their parts
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    skin::set(&mut ui, Skin::Default).unwrap();
    ui.load_components(
        r#"<component name="slider-thumb-skin" scoped style="position: absolute; left: 0; top: 0; right: 0; bottom: 0; justify-content: center; align-items: center">
             <box class="grip" part="grip" style="width: 2; height: 8; background-color: #4a8cff"/>
           </component>"#,
    )
    .unwrap();
    let root = ui.load_markup(r#"<box style="padding: 20"><slider id="s" min="0" max="10" value="5" style="width: 200"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let mut widgets = rf_widgets::Widgets::new(&mut ui).unwrap();
    let frame = |ui: &mut Ui, w: &mut rf_widgets::Widgets| {
        for _ in 0..3 {
            ui.update(300.0, 100.0);
            w.frame(ui);
        }
        ui.update(300.0, 100.0);
    };
    frame(&mut ui, &mut widgets);
    let slider = node(&ui, "s");
    let thumb = descendant(&ui, slider, "slider-thumb");
    let inside = descendant(&ui, thumb, "slider-thumb-skin");
    let grip = rf_widgets::tree::find_class(&ui, inside, "grip").expect("the template's node");
    let (t, g) = (ui.screen_rect(thumb).unwrap(), ui.screen_rect(grip).unwrap());
    assert_eq!((g.width, g.height), (2.0, 8.0));
    assert!(g.x > t.x && g.x + g.width < t.x + t.width, "the grip is inside the thumb: {g:?} in {t:?}");
    assert_eq!(ui.get(inside, "part"), Ok(Value::from("thumb-skin")));
    // the widget works as before: a press on the track moves the thumb
    let r = ui.screen_rect(slider).unwrap();
    for event in [
        Input::PointerMove { x: r.x + 180.0, y: r.y + 7.0 },
        Input::PointerDown { x: r.x + 180.0, y: r.y + 7.0, button: renderfi::PointerButton::Primary, mods: Modifiers::default() },
        Input::PointerUp { x: r.x + 180.0, y: r.y + 7.0, button: renderfi::PointerButton::Primary },
    ] {
        widgets.input(&mut ui, event);
    }
    frame(&mut ui, &mut widgets);
    assert!(rf_widgets::slider::value(&ui, slider) > 8.0);
    let _ = ui.render(300, 100, 1.0);
    assert!(ui.take_warnings().is_empty());
}

/// The contrast every text of a skin must have: 3:1 (WCAG AA for large
/// text and for controls). Accent buttons with white text are often a
/// little under 4.5:1 (the blue of the default look is 3.2:1), so body
/// text is held to 3:1 as well.
const READABLE: rf_testkit::Contrast = rf_testkit::Contrast { body: 3.0, large: 3.0, large_size: 24.0, faded: 0.6 };

/// Low-contrast texts now, as lines `what: problem`, added to `bad` once each.
fn contrast(ui: &mut Ui, what: &str, bad: &mut Vec<String>) {
    for l in rf_testkit::low_contrast(ui, READABLE) {
        let line = format!("{what}: {l}");
        if !bad.contains(&line) {
            bad.push(line);
        }
    }
}

/// The shown texts below `below` that a user can point at: something
/// above them takes clicks or the focus. Not the skin switches.
fn text_targets(ui: &Ui, below: renderfi::NodeId) -> Vec<renderfi::NodeId> {
    let ctx = ui.context();
    let skip: Vec<_> = ["skin", "dark"].iter().filter_map(|id| ui.find(id)).collect();
    let takes = |m: renderfi::NodeId| ui.get(m, "focusable") == Ok(Value::from(true)) || matches!(ui.get(m, "on-click"), Ok(Value::String(s)) if !s.is_empty());
    let mut out = Vec::new();
    let mut stack = vec![below];
    while let Some(n) = stack.pop() {
        let Some(node) = ctx.node(n) else { continue };
        stack.extend(node.children.iter().rev());
        let shown = ui.layout(n).is_some_and(|l| l.rect.width > 0.0 && l.rect.height > 0.0);
        let is_text = node.children.is_empty() && !ui.text_content(n).trim().is_empty();
        if !shown || !is_text || skip.iter().any(|&s| s == n || ctx.tree().is_ancestor(s, n)) {
            continue;
        }
        let mut cur = Some(n);
        while let Some(m) = cur {
            if takes(m) {
                out.push(n);
                break;
            }
            cur = ctx.node(m).and_then(|x| x.parent);
        }
    }
    out
}

/// The tab button with the title `title`.
fn tab_button(ui: &Ui, title: &str) -> renderfi::NodeId {
    with_text(ui, "tab-button", title)
}

/// The first node of type `ty` whose text has `text` in it.
fn with_text(ui: &Ui, ty: &str, text: &str) -> renderfi::NodeId {
    let ctx = ui.context();
    let want = ctx.registry().find(ctx.intern(ty)).unwrap_or_else(|| panic!("no type {ty}"));
    ctx.tree().iter().find(|n| n.ty == want && ui.text_content(n.id).contains(text)).map(|n| n.id).unwrap_or_else(|| panic!("no <{ty}> {text}"))
}

fn hover(ui: &mut Ui, g: &mut Gallery, n: renderfi::NodeId) -> bool {
    let Some(r) = ui.screen_rect(n) else { return false };
    g.input(ui, Input::PointerMove { x: r.x + r.width / 2.0, y: r.y + r.height / 2.0 });
    let (w, h) = SIZE;
    ui.update(w, h);
    g.frame(ui);
    ui.update(w, h);
    true
}

/// Every text of the gallery in every skin, dark and light, has enough
/// contrast with what is behind it: as it loads, with the pointer on each
/// control, with the keyboard focus on each control, after a click on each
/// control (chosen, checked, open: the rows of the popups with the pointer
/// on them too), with another tab chosen by a click and by the keys, and
/// with the dialog and toasts open. The window has the size of the
/// gallery app's window (`SIZE`). Liquid Glass also at each of
/// [`CLARITIES`] (tinted, half way, clear glass).
#[test]
fn every_text_is_readable_in_every_skin_and_state() {
    let mut bad = Vec::new();
    let clear = CLARITIES.map(|c| (Skin::LiquidGlass, Some(c)));
    for (skin, clarity) in Skin::ALL.into_iter().map(|s| (s, None)).chain(clear) {
        for scheme in SCHEMES {
            let what = match clarity {
                Some(c) => format!("{} {} at clarity {c}", skin.name(), scheme.class()),
                None => format!("{} {}", skin.name(), scheme.class()),
            };
            let (mut ui, mut g) = open(skin, scheme);
            if let Some(c) = clarity {
                assert!(skin::set_setting(&mut ui, skin::Setting::GlassClarity, c));
                g.settle(&mut ui);
            }
            let root = ui.context().root().unwrap();
            contrast(&mut ui, &what, &mut bad);
            let targets = text_targets(&ui, root);
            for &n in &targets {
                if hover(&mut ui, &mut g, n) {
                    let at = format!("{what}, pointer on {}", rf_testkit::describe(&ui, n));
                    contrast(&mut ui, &at, &mut bad);
                }
            }
            for _ in 0..targets.len() + 10 {
                for pressed in [true, false] {
                    g.input(&mut ui, Input::Key { key: Key::Tab, pressed, mods: Modifiers::default() });
                }
                g.settle(&mut ui);
                let at = ui.focused().map(|f| rf_testkit::describe(&ui, f)).unwrap_or_default();
                contrast(&mut ui, &format!("{what}, focus on {at}"), &mut bad);
            }
            // the buttons that open popups and show no text
            let popups = [descendant(&ui, node(&ui, "combo"), "combo-arrow"), descendant(&ui, node(&ui, "date"), "date-button"), node(&ui, "color")];
            // native widgets: their text has no nodes
            let native = [node(&ui, "grid"), node(&ui, "code")];
            for n in targets.into_iter().chain(popups).chain(native) {
                if ui.context().node(n).is_none() || ui.layout(n).is_none() {
                    continue;
                }
                let at = rf_testkit::describe(&ui, n);
                let Some(r) = ui.screen_rect(n) else { continue };
                let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
                g.input(&mut ui, Input::PointerMove { x, y });
                g.input(&mut ui, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
                g.frame(&mut ui);
                ui.update(SIZE.0, SIZE.1);
                contrast(&mut ui, &format!("{what}, pressing {at}"), &mut bad);
                g.input(&mut ui, Input::PointerUp { x, y, button: PointerButton::Primary });
                g.settle(&mut ui);
                contrast(&mut ui, &format!("{what}, after a click on {at}"), &mut bad);
                if let Some(popup) = g.widgets.popup_node() {
                    for item in text_targets(&ui, popup) {
                        if hover(&mut ui, &mut g, item) {
                            let on = format!("{what}, popup of {at}, pointer on {}", rf_testkit::describe(&ui, item));
                            contrast(&mut ui, &on, &mut bad);
                        }
                    }
                }
                escape(&mut ui, &mut g);
                escape(&mut ui, &mut g);
            }
            // a tab other than the first chosen with a click, then with the
            // keys (the focus ring shows on the chosen tab)
            let render = tab_button(&ui, "Render");
            g.click(&mut ui, render);
            contrast(&mut ui, &format!("{what}, the Render tab chosen with a click"), &mut bad);
            for key in [Key::Right, Key::Left] {
                for pressed in [true, false] {
                    g.input(&mut ui, Input::Key { key: key.clone(), pressed, mods: Modifiers::default() });
                }
            }
            g.settle(&mut ui);
            assert_eq!(ui.focused(), Some(render), "{what}: the arrow keys come back to the Render tab");
            contrast(&mut ui, &format!("{what}, the Render tab chosen with the keys"), &mut bad);
            g.show_overlays(&mut ui);
            if skin == Skin::LiquidGlass {
                measure(&mut ui, &mut g);
            }
            contrast(&mut ui, &format!("{what}, overlays"), &mut bad);
        }
    }
    assert!(bad.is_empty(), "{} texts are hard to read:\n{}", bad.len(), bad.join("\n"));
}

/// The clarity values the glass of Liquid Glass is checked at: tinted,
/// half way, clear. (The default, 0.7, is the clarity of the test above.)
const CLARITIES: [f32; 3] = [0.0, 0.5, 1.0];

/// A busy page behind the glass of the gallery: cards of white, black and
/// strong colors, a red page under the sidebar. Only the text on the glass
/// is checked over it (the cards' own text is not made for these colors).
const BUSY: &str = "#root, .body { background-color: #ff3b30 }
.card:nth-child(4n+1) { background-color: #ffffff } .card:nth-child(4n+2) { background-color: #000000 }
.card:nth-child(4n+3) { background-color: #007aff } .card:nth-child(4n) { background-color: #ffcc00 }
.page { background-color: #34c759 }";

/// The low-contrast lines of texts on glass: a node at or above the text
/// has `material: liquid-glass`.
fn on_glass(ui: &mut Ui, what: &str, bad: &mut Vec<String>) {
    for l in rf_testkit::low_contrast(ui, READABLE) {
        let mut cur = l.node;
        let mut glass = false;
        while let Some(n) = cur {
            glass |= matches!(ui.computed_text(n, "material").as_deref(), Some("liquid-glass"));
            cur = ui.context().node(n).and_then(|x| x.parent);
        }
        let line = format!("{what}: {l}");
        if glass && !bad.contains(&line) {
            bad.push(line);
        }
    }
}

/// Liquid Glass at each clarity (the default 0.7 too), dark and light,
/// over a busy page: the text on the glass is readable as the gallery
/// loads (a segment, a tab and a tool bar button are on), with another
/// tab, another segment and a row of the sidebar chosen, with the pointer
/// on them, with a menu open and with the overlays (the dialog, toasts, a
/// menu).
#[test]
fn text_on_liquid_glass_is_readable_over_a_busy_page() {
    let mut bad = Vec::new();
    for clarity in [0.0, 0.5, 0.7, 1.0] {
        for scheme in SCHEMES {
            let what = format!("liquid-glass {} at clarity {clarity} over a busy page", scheme.class());
            let (mut ui, mut g) = open(Skin::LiquidGlass, scheme);
            assert!(skin::set_setting(&mut ui, skin::Setting::GlassClarity, clarity));
            ui.set_stylesheet("busy", BUSY).unwrap();
            g.settle(&mut ui);
            measure(&mut ui, &mut g);
            on_glass(&mut ui, &what, &mut bad);
            let chosen = [
                ("the Render tab", tab_button(&ui, "Render")),
                ("the Columns segment", with_text(&ui, "segment", "Columns")),
                ("a row of the sidebar", descendant(&ui, node(&ui, "outline"), "tree-row")),
            ];
            for (name, n) in chosen {
                g.click(&mut ui, n);
                on_glass(&mut ui, &format!("{what}, {name} chosen"), &mut bad);
                if hover(&mut ui, &mut g, n) {
                    on_glass(&mut ui, &format!("{what}, {name} chosen, pointer on it"), &mut bad);
                }
            }
            let file = node(&ui, "menu-file");
            g.click(&mut ui, file);
            on_glass(&mut ui, &format!("{what}, the File menu"), &mut bad);
            escape(&mut ui, &mut g);
            g.show_overlays(&mut ui);
            measure(&mut ui, &mut g);
            on_glass(&mut ui, &format!("{what}, overlays"), &mut bad);
        }
    }
    assert!(bad.is_empty(), "{} texts on glass are hard to read:\n{}", bad.len(), bad.join("\n"));
}

/// `--rf-glass-clarity` (skin::Setting::GlassClarity) changes all the glass
/// of Liquid Glass at once: thicker fills, deeper blur and less refraction
/// when it is low, the reverse when it is high. It works on a subtree too
/// (a node with the class dark or light), and `prefers-contrast: more`
/// lowers it.
#[test]
fn the_glass_clarity_changes_all_glass() {
    let (mut ui, mut g) = open(Skin::LiquidGlass, Scheme::Dark);
    let root = ui.context().root().unwrap();
    let toolbar = descendant(&ui, root, "toolbar");
    let side = ui.select(".sidebar").unwrap()[0];
    // what is drawn: the fill's alpha, and the glass of the node's box
    // (refraction, highlight, the tint's alpha, its filter)
    let look = |ui: &mut Ui, n| {
        let fill = match ui.computed(n, "background-color") {
            Some(Value::Color(c)) => c >> 24,
            v => panic!("background-color: {v:?}"),
        };
        let r = ui.screen_rect(n).unwrap();
        let dl = ui.display_list().flatten();
        let glass = dl
            .cmds
            .iter()
            .find_map(|c| match c {
                rf_render::Cmd::Glass(g) if g.shapes.iter().any(|s| (s.rect.width - r.width).abs() < 0.5 && (s.rect.height - r.height).abs() < 0.5) => Some(g),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no glass drawn for {}", rf_testkit::describe(ui, n)));
        (fill, glass.refraction, glass.highlight, glass.tint >> 24, format!("{:?}", glass.filter))
    };
    // the default is the look of the skin's numbers at 0.7
    let middle = look(&mut ui, toolbar);
    assert_eq!(middle.0, 0x59, "the bar's fill at the default clarity");
    assert!((middle.1 - 0.85).abs() < 1e-5, "the refraction at the default clarity: {}", middle.1);
    let side_middle = look(&mut ui, side);

    skin::set_setting(&mut ui, skin::Setting::GlassClarity, 0.0);
    g.settle(&mut ui);
    let tinted = look(&mut ui, toolbar);
    // (the tool bar is small: its tint is auto, it follows the backdrop;
    // its fill, the veil, does not grow: the blur makes the frost)
    assert!(tinted.0 == middle.0 && tinted.1 < middle.1 && tinted.2 < middle.2, "tinted glass: {tinted:?}, default {middle:?}");
    assert_ne!(tinted.4, middle.4, "the blur follows the clarity");
    let side_tinted = look(&mut ui, side);
    assert!(side_tinted.0 > side_middle.0 && side_tinted.3 > side_middle.3, "the sidebar follows too, its tint too: {side_tinted:?}, default {side_middle:?}");

    skin::set_setting(&mut ui, skin::Setting::GlassClarity, 1.0);
    g.settle(&mut ui);
    let clear = look(&mut ui, toolbar);
    assert!(clear.0 < middle.0 && clear.1 > middle.1 && clear.2 > middle.2, "clear glass: {clear:?}, default {middle:?}");
    assert_eq!(clear.3, middle.3, "the tint is never thinner than at the default");

    // out of range: kept in 0..1
    skin::set_setting(&mut ui, skin::Setting::GlassClarity, 7.0);
    g.settle(&mut ui);
    assert_eq!(look(&mut ui, toolbar), clear);

    // a change moves: in the middle of the transition the fill is between
    skin::set_setting(&mut ui, skin::Setting::GlassClarity, 0.0);
    let (w, h) = SIZE;
    ui.update(w, h);
    ui.set_time(ui.now() + 0.1);
    ui.update(w, h);
    let moving = look(&mut ui, toolbar).0;
    // (the veil stops growing at 0.7: it may be there already)
    assert!(moving > clear.0 && moving <= tinted.0, "the fill moves from {} to {}: {moving}", clear.0, tinted.0);
    g.settle(&mut ui);
    assert_eq!(look(&mut ui, toolbar), tinted);

    // a subtree: only the sidebar gets clear glass
    skin::set_setting(&mut ui, skin::Setting::GlassClarity, 0.7);
    ui.add_class(side, "dark").unwrap();
    ui.set_css_var(side, "--rf-glass-clarity", Some("1")).unwrap();
    g.settle(&mut ui);
    assert_eq!(look(&mut ui, toolbar), middle, "the rest stays");
    assert!(look(&mut ui, side).0 < side_middle.0, "the sidebar is clearer");
    ui.set_css_var(side, "--rf-glass-clarity", None).unwrap();
    ui.remove_class(side, "dark").unwrap();
    g.settle(&mut ui);
    assert_eq!(look(&mut ui, side), side_middle);

    // more contrast: still glass, but less clear, with its blur
    ui.set_contrast(renderfi::Contrast::More);
    g.settle(&mut ui);
    let more = look(&mut ui, toolbar);
    // (the veil of a bar does not grow under 0.7: the blur makes the frost)
    assert!(more.0 >= middle.0 && more.1 < middle.1 && more.4 != middle.4, "more contrast: {more:?}, default {middle:?}");
    let segmented = descendant(&ui, root, "segmented");
    let filter = look(&mut ui, segmented).4;
    assert!(filter.contains("Blur"), "the glass keeps its blur: {filter}");
}

/// A wrong value (`:user-invalid`) shows on a select, a checkbox, a radio
/// group, a number field and a date picker in every skin, and a disabled
/// date, time or color picker looks disabled.
#[test]
fn wrong_values_and_disabled_pickers_show_in_every_skin() {
    for skin in Skin::ALL {
        let (mut ui, mut g) = open(skin, Scheme::Dark);
        let root = ui.context().root().unwrap();
        // (the widget, its part that shows the error: "" is the widget)
        for (ty, part) in [("select", ""), ("number-field", ""), ("date-picker", ""), ("checkbox", "check-box"), ("radio-group", "radio-circle")] {
            let widget = descendant(&ui, root, ty);
            let shown = if part.is_empty() { widget } else { descendant(&ui, widget, part) };
            let look = |ui: &Ui| ["border-color", "border-style", "box-shadow"].map(|p| ui.computed(shown, p));
            let before = look(&ui);
            ui.set(widget, "validity", "user-invalid").unwrap();
            g.settle(&mut ui);
            assert_ne!(look(&ui), before, "{}: a wrong <{ty}> looks like a right one", skin.name());
        }
        for ty in ["date-picker", "time-picker", "color-picker"] {
            let widget = descendant(&ui, root, ty);
            ui.set(widget, "disabled", true).unwrap();
            g.settle(&mut ui);
            let opacity = ui.computed(widget, "opacity");
            assert!(matches!(opacity, Some(Value::Float(o)) if o < 0.9), "{}: a disabled <{ty}> looks enabled: {opacity:?}", skin.name());
        }
    }
}

/// The rule for the knob of a checked toggle is as weak as a plain
/// `toggle-knob` rule (`:where`), so an app's own knob color wins.
#[test]
fn an_app_rule_for_the_toggle_knob_wins_when_checked() {
    for skin in [Skin::Default, Skin::Harbor] {
        let (mut ui, mut g) = open(skin, Scheme::Dark);
        ui.set_stylesheet("app", "toggle-knob { background-color: #ff0000 }").unwrap();
        let root = ui.context().root().unwrap();
        let toggle = descendant(&ui, root, "toggle");
        ui.set(toggle, "checked", true).unwrap();
        g.settle(&mut ui);
        let knob = descendant(&ui, toggle, "toggle-knob");
        assert_eq!(ui.computed(knob, "background-color"), Some(Value::Color(0xFFFF_0000)), "{}", skin.name());
    }
}

/// All nodes of type `ty` below `root`, in tree order.
fn all_of(ui: &Ui, root: renderfi::NodeId, ty: &str) -> Vec<renderfi::NodeId> {
    let ctx = ui.context();
    let want = ctx.registry().find(ctx.intern(ty)).unwrap_or_else(|| panic!("no type {ty}"));
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        let node = ctx.node(n).unwrap();
        if node.ty == want {
            out.push(n);
        }
        stack.extend(node.children.iter().rev());
    }
    out
}

/// What shows of a node: its colors, border, shadow and opacity.
fn look(ui: &Ui, node: renderfi::NodeId) -> [Option<Value>; 6] {
    ["background-color", "border-color", "border-style", "box-shadow", "color", "opacity"].map(|p| ui.computed(node, p))
}

fn middle(ui: &Ui, node: renderfi::NodeId) -> (f32, f32) {
    let r = ui.screen_rect(node).unwrap();
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

/// A disabled checkbox and a disabled toggle in every skin, dark and
/// light: dimmed (the box and the label), no hover look, the not-allowed
/// cursor, and a click changes nothing.
#[test]
fn a_disabled_checkbox_and_toggle_show_it_in_every_skin() {
    for skin in Skin::ALL {
        for scheme in SCHEMES {
            for (ty, part) in [("checkbox", "check-box"), ("toggle", "toggle-track")] {
                let what = format!("{} {}: a disabled <{ty}>", skin.name(), scheme.class());
                let (mut ui, mut g) = open(skin, scheme);
                let root = ui.context().root().unwrap();
                // (the second one of the gallery: not checked, not disabled)
                let widget = all_of(&ui, root, ty)[1];
                let box_ = descendant(&ui, widget, part);
                assert_eq!(ui.computed(widget, "opacity"), Some(Value::Float(1.0)), "{what}: full while enabled");
                // hover changes the enabled one, or at least gives it the pointer state
                let (x, y) = middle(&ui, widget);
                ui.set(widget, "disabled", true).unwrap();
                g.settle(&mut ui);
                let rest = (look(&ui, widget), look(&ui, box_));
                let opacity = ui.computed(widget, "opacity");
                assert!(matches!(opacity, Some(Value::Float(o)) if o <= 0.6), "{what} is not dimmed: {opacity:?}");
                // the pointer over it: no hover state, no hover look, the not-allowed cursor
                g.input(&mut ui, Input::PointerMove { x, y });
                g.settle(&mut ui);
                assert!(ui.hovered().is_none_or(|h| !ui.context().tree().is_ancestor(widget, h)), "{what} is hovered");
                assert_eq!((look(&ui, widget), look(&ui, box_)), rest, "{what} has a hover look");
                assert_eq!(ui.cursor(), renderfi::atoms::NOT_ALLOWED, "{what}: the cursor");
                // a click changes nothing
                let checked = ui.get(widget, "checked");
                g.click(&mut ui, widget);
                assert_eq!(ui.get(widget, "checked"), checked, "{what} took a click");
                // away from it the cursor is the usual one again
                g.input(&mut ui, Input::PointerMove { x: 1.0, y: 1.0 });
                assert_ne!(ui.cursor(), renderfi::atoms::NOT_ALLOWED);
                // enabled again: the pointer has it, a click checks it
                ui.set(widget, "disabled", false).unwrap();
                g.settle(&mut ui);
                assert_eq!(ui.computed(widget, "opacity"), Some(Value::Float(1.0)), "{what}: full again");
                g.click(&mut ui, widget);
                assert_ne!(ui.get(widget, "checked"), checked, "{what}: enabled again, a click changes it");
            }
        }
    }
}

/// A required checkbox, toggle and select shown as wrong (`:user-invalid`)
/// are right again with the change that fills them, in every skin: the
/// state changes at once and the error look goes away. Emptied again,
/// the error is back.
#[test]
fn a_required_widget_is_valid_as_soon_as_it_is_filled_in_every_skin() {
    let validity = |ui: &Ui, n| match ui.get(n, "validity") {
        Ok(Value::Atom(a)) => ui.context().atom_name(a).map(|s| s.to_string()).unwrap_or_default(),
        other => format!("{other:?}"),
    };
    for skin in Skin::ALL {
        let name = skin.name();
        let (mut ui, mut g) = open(skin, Scheme::Dark);
        let root = ui.context().root().unwrap();
        let away = |ui: &mut Ui, g: &mut Gallery| {
            g.input(ui, Input::PointerMove { x: 1.0, y: 1.0 });
            g.settle(ui);
        };
        // (the unchecked ones of the gallery)
        for (ty, part, at) in [("checkbox", "check-box", 1), ("toggle", "toggle-track", 2)] {
            let widget = all_of(&ui, root, ty)[at];
            let box_ = descendant(&ui, widget, part);
            assert_eq!(ui.get(widget, "checked"), Ok(Value::Bool(false)));
            // how it looks checked and right
            g.click(&mut ui, widget);
            away(&mut ui, &mut g);
            assert_eq!(ui.get(widget, "checked"), Ok(Value::Bool(true)));
            let right = look(&ui, box_);
            g.click(&mut ui, widget);
            away(&mut ui, &mut g);
            let empty = look(&ui, box_);
            // required and shown as wrong
            ui.set(widget, "required", true).unwrap();
            ui.set(widget, "validity", "user-invalid").unwrap();
            g.settle(&mut ui);
            let wrong = look(&ui, box_);
            assert_ne!(wrong, empty, "{name}: a wrong <{ty}> looks like a right one");
            // the user checks it: right at once, the error look is gone
            g.click(&mut ui, widget);
            away(&mut ui, &mut g);
            assert_eq!(validity(&ui, widget), "user-valid", "{name}: a checked required <{ty}>");
            assert_eq!(look(&ui, box_), right, "{name}: a checked required <{ty}> still looks wrong");
            // unchecked again: wrong again
            g.click(&mut ui, widget);
            away(&mut ui, &mut g);
            assert_eq!(validity(&ui, widget), "user-invalid", "{name}: an unchecked required <{ty}>");
            assert_eq!(look(&ui, box_), wrong, "{name}: an unchecked required <{ty}>");
        }
        // a select: empty and wrong, then a value from the list
        let select = node(&ui, "select");
        let right = look(&ui, select);
        ui.set(select, "required", true).unwrap();
        ui.set(select, "value", "").unwrap();
        ui.set(select, "validity", "user-invalid").unwrap();
        g.settle(&mut ui);
        assert_eq!(validity(&ui, select), "user-invalid");
        assert_ne!(look(&ui, select), right, "{name}: a wrong select looks like a right one");
        g.click(&mut ui, select);
        let row = all_of(&ui, g.widgets.popup_node().expect("the list is open"), "popup-item")[0];
        g.click(&mut ui, row);
        ui.focus(None); // (the select keeps the focus, which has a look of its own)
        away(&mut ui, &mut g);
        assert_eq!(validity(&ui, select), "user-valid", "{name}: a filled required select");
        assert_eq!(look(&ui, select), right, "{name}: a filled required select still looks wrong");
    }
}

/// Keyboard focus shows a ring on every control in every skin: on the box
/// of a checkbox, the track of a toggle, the circle of a radio, a segment
/// and a button (the user reported checkbox, radio, toggle and segment
/// without one).
#[test]
fn keyboard_focus_shows_a_ring_in_every_skin() {
    for skin in Skin::ALL {
        for scheme in SCHEMES {
            for (ty, part) in [("checkbox", Some("check-box")), ("toggle", Some("toggle-track")), ("radio", Some("radio-circle")), ("segment", None), ("button", None)] {
                let what = format!("{} {}: a focused <{ty}>", skin.name(), scheme.class());
                let (mut ui, mut g) = open(skin, scheme);
                let root = ui.context().root().unwrap();
                let Some(&widget) = all_of(&ui, root, ty).first() else { panic!("{what}: none in the gallery") };
                let shown = part.map_or(widget, |p| descendant(&ui, widget, p));
                let before = ui.computed(shown, "box-shadow");
                ui.focus(Some(widget));
                g.settle(&mut ui);
                let after = ui.computed(shown, "box-shadow");
                assert_ne!(after, before, "{what} shows no focus ring");
            }
        }
    }
}

/// With source positions (debug mode) the rules of the default look and
/// of a skin say their file, `widgets.css` or `harbor.css`, and the line
/// there: the inspector shows `harbor.css:139`, not `widgets-skin:139`.
#[test]
fn the_rules_of_the_built_in_sheets_name_their_files() {
    for skin in Skin::ALL {
        let mut ui = Ui::with_threads(1);
        ui.set_mode(renderfi::Mode::Debug);
        rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
        skin::set(&mut ui, skin).unwrap();
        let root = ui.load_markup(r#"<box><button id="b">Go</button><input id="i"/><checkbox id="c">On</checkbox><slider id="s"/></box>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.update(300.0, 100.0);
        let mut rules = Vec::new();
        for id in ["b", "i", "c", "s"] {
            let m = ui.matched_styles(ui.find(id).unwrap());
            rules.extend(m.rules);
            rules.extend(m.inherited.into_iter().flat_map(|(_, r)| r));
        }
        for (sheet, file, text) in [(skin::STYLE_SHEET, skin::STYLE_FILE, rf_widgets::STYLE), (skin::SKIN_SHEET, skin.sheets()[0].0, skin.sheets()[0].1)] {
            let mine: Vec<_> = rules.iter().filter(|r| r.sheet == sheet).collect();
            if sheet == skin::STYLE_SHEET || skin != Skin::Default {
                assert!(!mine.is_empty(), "{}: no rule of {sheet} for the widgets", skin.name());
            }
            for r in mine {
                assert_eq!(r.file.as_deref(), Some(file), "{}: {}", skin.name(), r.selectors);
                // the line is the one of the file
                let line = text.lines().nth(r.line as usize - 1).unwrap_or_default();
                let first = r.selectors.split(',').next().unwrap().trim();
                assert!(line.contains(first), "{}: {file}:{} is `{line}`, not `{}`", skin.name(), r.line, r.selectors);
            }
        }
    }
}

/// Where the knob of a switch is in its track, and the color of the track.
fn switch_look(ui: &Ui, toggle: renderfi::NodeId) -> (f32, u32) {
    let (track, knob) = (descendant(ui, toggle, "toggle-track"), descendant(ui, toggle, "toggle-knob"));
    let (k, t) = (ui.screen_rect(knob).unwrap(), ui.screen_rect(track).unwrap());
    (k.x - t.x, ui.layout(track).unwrap().style.paint.background)
}

/// Click a switch with the pointer, then draw `frames` frames of 1/60 s.
/// What the switch looks like in each frame.
fn flip_switch(ui: &mut Ui, g: &mut Gallery, toggle: renderfi::NodeId, frames: usize) -> Vec<(f32, u32)> {
    let (x, y) = middle(ui, toggle);
    g.input(ui, Input::PointerMove { x, y });
    g.input(ui, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    g.input(ui, Input::PointerUp { x, y, button: PointerButton::Primary });
    let mut seen = Vec::new();
    for _ in 0..frames {
        ui.update(SIZE.0, SIZE.1);
        g.frame(ui);
        seen.push(switch_look(ui, toggle));
        ui.set_time(ui.now() + 1.0 / 60.0);
    }
    seen
}

/// A switch moves as on the platforms, in every skin, dark and light: the
/// knob slides over several frames, one way, and stops at the place of a
/// switch that is on; the track changes its color over the same frames.
/// And back. With reduced motion it flips at once.
#[test]
fn a_switch_slides_and_its_track_fades_in_every_skin() {
    for skin in Skin::ALL {
        for scheme in SCHEMES {
            let what = format!("{} {}", skin.name(), scheme.class());
            let (mut ui, mut g) = open(skin, scheme);
            let root = ui.context().root().unwrap();
            // (not the switch of the dark side: it changes the whole page)
            let dark = ui.find("dark");
            let toggles: Vec<_> = all_of(&ui, root, "toggle").into_iter().filter(|t| Some(*t) != dark && !ui.get(*t, "disabled").is_ok_and(|v| v == Value::Bool(true))).collect();
            let on = *toggles.iter().find(|t| rf_widgets::widgets::check::checked(&ui, **t)).expect("a switch that is on");
            let off = *toggles.iter().find(|t| !rf_widgets::widgets::check::checked(&ui, **t)).expect("a switch that is off");
            let (rest_on, color_on) = switch_look(&ui, on);
            let (start, color_off) = switch_look(&ui, off);
            assert!(rest_on > start + 5.0, "{what}: the knob of a switch that is on is at the other end");
            let seen = flip_switch(&mut ui, &mut g, off, 30);
            assert!(rf_widgets::widgets::check::checked(&ui, off), "{what}: the click turned it on");
            let xs: Vec<f32> = seen.iter().map(|s| s.0).collect();
            assert_eq!(seen.last().unwrap(), &(rest_on, color_on), "{what}: it ends as a switch that is on");
            let between = xs.iter().filter(|&&x| x > start + 0.5 && x < rest_on - 0.5).count();
            assert!(between >= 4, "{what}: the knob slides, it does not jump: {xs:?}");
            assert!(xs.windows(2).all(|w| w[1] >= w[0] - 1e-3), "{what}: the knob never goes back: {xs:?}");
            assert!(xs.windows(2).all(|w| w[1] - w[0] < (rest_on - start) * 0.5), "{what}: smooth steps: {xs:?}");
            let colors: Vec<u32> = seen.iter().map(|s| s.1).collect();
            assert!(colors.iter().any(|c| *c != color_off && *c != color_on), "{what}: the track color fades: {colors:x?}");
            // and back
            let back = flip_switch(&mut ui, &mut g, off, 30);
            assert_eq!(back.last().unwrap(), &(start, color_off), "{what}: back where it was");
            assert!(back.iter().filter(|s| s.0 > start + 0.5 && s.0 < rest_on - 0.5).count() >= 4, "{what}: it slides back: {back:?}");
            // less motion: at its end in the first frame
            ui.set_reduced_motion(true);
            g.settle(&mut ui);
            let jump = flip_switch(&mut ui, &mut g, off, 3);
            assert!(jump.iter().all(|s| *s == (rest_on, color_on)), "{what}: with reduced motion the switch flips at once: {jump:?}");
        }
    }
}

/// The light of Liquid Glass follows the tilt of the device a little: half
/// of a turn left or right moves its angle (at most 20 degrees), 0.4 of a
/// turn toward the user lowers it (at most 15). Without a sensor it stays
/// where it is. Only the glass reads the tilt: a new reading styles the
/// glass and nothing else.
#[test]
fn the_glass_light_follows_the_tilt_of_the_device() {
    let (mut ui, _g) = open(Skin::LiquidGlass, Scheme::Dark);
    let (w, h) = SIZE;
    let lights = |ui: &mut Ui| -> Vec<(f32, f32)> {
        ui.update(w, h);
        let flat = ui.display_list().flatten();
        flat.cmds.iter().filter_map(|c| if let renderfi::Cmd::Glass(g) = c { Some((g.light, g.elevation)) } else { None }).collect()
    };
    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    let before = lights(&mut ui);
    assert!(!before.is_empty());
    assert!(before.iter().all(|&(a, e)| near(a, -45.0) && near(e, 45.0)), "no sensor: the light stays: {before:?}");
    assert!(ui.device_tilt_wanted(), "the glass reads the tilt");
    let glass = ui.context().tree().iter().filter(|n| matches!(ui.computed_text(n.id, "material").as_deref(), Some("liquid-glass"))).count();
    ui.set_device_tilt(Some([10.0, 16.0]));
    let after = lights(&mut ui);
    assert!(after.iter().all(|&(a, e)| near(a, -37.0) && near(e, 41.0)), "{after:?}");
    // (the glass, and a few parts that hold glass- values for a state,
    // like the knob of a toggle that turns to glass while pressed)
    let (styled, all) = (ui.stats().styled, ui.context().tree().iter().count());
    assert!(styled > 0 && styled <= glass + 4 && styled * 20 < all, "only the glass is styled again: {styled} ({glass} glass, {all} nodes)");
    // a large tilt moves the light a little only
    let t0 = ui.now() + 1.0;
    ui.set_time(t0);
    ui.set_device_tilt(Some([80.0, -80.0]));
    for i in 0..40 {
        ui.set_time(t0 + i as f64 * 0.05);
        ui.update(w, h);
    }
    assert!(lights(&mut ui).iter().all(|&(a, e)| near(a, -65.0) && near(e, 30.0)), "{:?}", lights(&mut ui));
}

/// The glows of the glass of the next frame: the strength, and the center
/// from the top left corner of the glass's first shape.
fn glass_glows(ui: &mut Ui) -> Vec<(f32, [f32; 2])> {
    let (w, h) = SIZE;
    ui.update(w, h);
    let flat = ui.display_list().flatten();
    let glow = |c: &renderfi::Cmd| match c {
        renderfi::Cmd::Glass(g) => g.glow.map(|w| (w.strength, [w.at[0] - g.shapes[0].rect.x, w.at[1] - g.shapes[0].rect.y])),
        _ => None,
    };
    flat.cmds.iter().filter_map(glow).collect()
}

/// In the Liquid Glass skin a pressed segmented control glows faintly
/// (--rf-glass-touch, 0.3) from under the finger, and the glow fades after
/// the button goes up: in 300ms, and in 100ms with reduced motion.
#[test]
fn a_pressed_glass_glows_in_the_liquid_glass_skin() {
    for reduced in [false, true] {
        let (mut ui, mut g) = open(Skin::LiquidGlass, Scheme::Dark);
        ui.set_reduced_motion(reduced);
        let root = ui.context().root().unwrap();
        // (the second one: the first chooses the skin)
        let segmented = all_of(&ui, root, "segmented")[1];
        let segment = all_of(&ui, segmented, "segment")[0];
        assert!(glass_glows(&mut ui).is_empty(), "no glow at rest");
        let (x, y) = middle(&ui, segment);
        g.input(&mut ui, Input::PointerMove { x, y });
        g.input(&mut ui, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
        let t0 = ui.now();
        for i in 1..=24 {
            ui.set_time(t0 + i as f64 / 60.0);
            ui.update(SIZE.0, SIZE.1);
            g.frame(&mut ui);
        }
        let glows = glass_glows(&mut ui);
        let (strength, at) = *glows.first().expect("the segmented control glows");
        assert!(glows.len() == 1 && (strength - 0.3).abs() < 0.03, "reduced {reduced}: a faint glow: {glows:?}");
        // under the finger: the press point in the segmented control's box
        let r = ui.screen_rect(segmented).unwrap();
        assert!((at[0] - (x - r.x)).abs() < 0.5 && (at[1] - (y - r.y)).abs() < 0.5, "{at:?} {x} {y} {r:?}");
        g.input(&mut ui, Input::PointerUp { x, y, button: PointerButton::Primary });
        let t1 = ui.now();
        ui.update(SIZE.0, SIZE.1);
        let fade = if reduced { 0.11 } else { 0.31 };
        ui.set_time(t1 + fade * 0.5);
        ui.update(SIZE.0, SIZE.1);
        g.frame(&mut ui);
        assert!(!glass_glows(&mut ui).is_empty(), "reduced {reduced}: it fades");
        ui.set_time(t1 + fade);
        ui.update(SIZE.0, SIZE.1);
        g.frame(&mut ui);
        assert!(glass_glows(&mut ui).is_empty(), "reduced {reduced}: gone after {fade}s");
    }
}

/// The presence of the glass of `node` in the next frame (None: no glass
/// drawn for it).
fn presence_of(ui: &mut Ui, node: renderfi::NodeId) -> Option<f32> {
    let (w, h) = SIZE;
    ui.update(w, h);
    let flat = ui.display_list().flatten();
    flat.cmds.iter().find_map(|c| match c {
        renderfi::Cmd::Glass(g) if g.cache == Some(node.0) => Some(g.presence),
        _ => None,
    })
}

/// Frames of 1/60 s from now, `n` of them: the presence of the glass of
/// `node` in each.
fn presence_frames(ui: &mut Ui, g: &mut Gallery, node: renderfi::NodeId, n: usize) -> Vec<f32> {
    let t0 = ui.now();
    (1..=n)
        .map(|i| {
            ui.set_time(t0 + i as f64 / 60.0);
            ui.update(SIZE.0, SIZE.1);
            g.frame(ui);
            presence_of(ui, node).unwrap_or(0.0)
        })
        .collect()
}

/// In the Liquid Glass skin a dialog and a menu come by bending the light
/// (glass-presence grows from 0), not by a fade: the dialog's opacity
/// stays 1. The dialog goes the same way back.
#[test]
fn the_liquid_glass_skin_materializes_dialogs_and_menus() {
    for reduced in [false, true] {
        let (mut ui, mut g) = open(Skin::LiquidGlass, Scheme::Dark);
        ui.set_reduced_motion(reduced);
        let dialog = node(&ui, "dialog");
        g.open_dialog(&mut ui);
        let opacity = |ui: &Ui| ui.computed(dialog, "opacity");
        let mut seen = vec![presence_of(&mut ui, dialog).unwrap_or(0.0)];
        let t0 = ui.now();
        let mut opaque = true;
        for i in 1..=30 {
            ui.set_time(t0 + i as f64 / 60.0);
            ui.update(SIZE.0, SIZE.1);
            g.frame(&mut ui);
            seen.push(presence_of(&mut ui, dialog).unwrap_or(0.0));
            opaque &= opacity(&ui) == Some(Value::Float(1.0));
        }
        assert!(opaque, "reduced {reduced}: the dialog does not fade");
        assert!(seen[0] < 0.2 && seen.windows(2).all(|w| w[1] >= w[0] - 1e-6) && *seen.last().unwrap() == 1.0, "reduced {reduced}: {seen:?}");
        let frames_in = seen.iter().position(|&p| p == 1.0).unwrap();
        assert!(if reduced { frames_in <= 7 } else { frames_in >= 10 }, "reduced {reduced}: in {frames_in} frames: {seen:?}");
        // Escape closes it: the glass goes back toward nothing
        for pressed in [true, false] {
            g.input(&mut ui, Input::Key { key: Key::Escape, pressed, mods: Modifiers::default() });
        }
        let out = presence_frames(&mut ui, &mut g, dialog, 8);
        assert!(out.windows(2).all(|w| w[1] <= w[0] + 1e-6) && out[1] < 1.0 && *out.last().unwrap() < 0.3, "reduced {reduced}: {out:?}");
        g.settle(&mut ui);
        assert_eq!(presence_of(&mut ui, dialog), None, "reduced {reduced}: closed");
        // the File menu: its popup grows from no glass
        let menu = node(&ui, "menu-file");
        let (x, y) = middle(&ui, menu);
        g.input(&mut ui, Input::PointerMove { x, y });
        g.input(&mut ui, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
        g.input(&mut ui, Input::PointerUp { x, y, button: PointerButton::Primary });
        ui.update(SIZE.0, SIZE.1);
        g.frame(&mut ui);
        let root = ui.context().root().unwrap();
        let popup = *all_of(&ui, root, "popup").last().expect("the menu is open");
        let menu_in = presence_frames(&mut ui, &mut g, popup, 20);
        assert!(menu_in[0] < 0.5 && menu_in.windows(2).all(|w| w[1] >= w[0] - 1e-6) && *menu_in.last().unwrap() == 1.0, "reduced {reduced}: {menu_in:?}");
    }
}

// ---- Liquid Glass: Regular and Clear, less transparency, a window without focus ----

/// Every glass of the next frame (also the overlays').
fn all_glass(ui: &mut Ui) -> Vec<rf_render::Glass> {
    let (w, h) = SIZE;
    ui.update(w, h);
    let flat = ui.display_list().flatten();
    flat.cmds.iter().filter_map(|c| if let renderfi::Cmd::Glass(g) = c { Some((**g).clone()) } else { None }).collect()
}

/// The nodes with the glass material.
fn glass_nodes(ui: &Ui) -> Vec<renderfi::NodeId> {
    ui.context().tree().iter().filter(|n| matches!(ui.computed_text(n.id, "material").as_deref(), Some("liquid-glass"))).map(|n| n.id).collect()
}

/// Render twice: the CPU renderer measures what is behind the glass, and
/// the second frame follows it (small glass of Regular turns light or dark).
fn measure(ui: &mut Ui, g: &mut Gallery) {
    let (w, h) = SIZE;
    for _ in 0..2 {
        let _ = ui.render(w as u32, h as u32, 1.0);
        g.settle(ui);
    }
}

/// The glass of the node `n` in the next frame.
fn glass_of(ui: &mut Ui, n: renderfi::NodeId) -> rf_render::Glass {
    all_glass(ui).into_iter().find(|g| g.cache == Some(n.0)).unwrap_or_else(|| panic!("no glass drawn for {}", rf_testkit::describe(ui, n)))
}

/// The alpha of the background color of `n`.
fn fill_alpha(ui: &Ui, n: renderfi::NodeId) -> u32 {
    match ui.computed(n, "background-color") {
        Some(Value::Color(c)) => c >> 24,
        v => panic!("background-color: {v:?}"),
    }
}

/// Regular and Clear (`Setting::GlassVariant`) are never mixed: with
/// either, every glass of the gallery (the overlays open) has the look of
/// that variant and none of the other. Regular: small parts with
/// `glass-tint: auto` and shadows that follow the backdrop. Clear: no
/// part adapts (a tint of its own, no adapt, the shadow as written), the
/// fill is the dimming layer and the text is white. A node that sets the
/// variable below the root changes nothing.
#[test]
fn the_glass_variants_are_never_mixed() {
    for scheme in SCHEMES {
        let (mut ui, mut g) = open(Skin::LiquidGlass, scheme);
        g.show_overlays(&mut ui);
        // (the node, its glass-tint and its glass-shadow)
        let looks = |ui: &Ui| -> Vec<(String, String, String)> {
            glass_nodes(ui)
                .into_iter()
                .map(|n| {
                    let text = |p: &str| ui.computed_text(n, p).unwrap_or_default();
                    (rf_testkit::describe(ui, n), text("glass-tint"), text("glass-shadow"))
                })
                .collect()
        };
        // Regular (the default)
        let regular = looks(&ui);
        assert!(regular.len() > 8, "{scheme:?}: {regular:?}");
        assert!(regular.iter().any(|l| l.1 == "auto"), "{scheme:?}: small parts flip: {regular:?}");
        assert!(regular.iter().all(|l| l.2 != "none"), "{scheme:?} regular: the shadows adapt: {regular:?}");
        // Clear
        assert!(skin::set_setting(&mut ui, skin::Setting::GlassVariant, 1.0));
        g.settle(&mut ui);
        let clear = looks(&ui);
        assert_eq!(clear.len(), regular.len());
        for l in &clear {
            assert!(l.1 != "auto" && l.2 == "none", "{scheme:?} clear: nothing adapts: {l:?}");
        }
        let glass = all_glass(&mut ui);
        assert!(glass.iter().all(|g| g.adapt == 0.0), "{scheme:?} clear: no glass adapts");
        let sidebar = ui.select(".sidebar").unwrap()[0];
        assert_eq!(ui.computed(sidebar, "background-color"), Some(Value::Color(0x7A00_0000)), "{scheme:?}: the dimming layer");
        let row = descendant(&ui, sidebar, "tree-row");
        assert_eq!(ui.computed(row, "color"), Some(Value::Color(0xFFFF_FFFF)), "{scheme:?}: white content on Clear glass");
        // back to Regular, and a subtree that asks for Clear: nothing changes
        assert!(skin::set_setting(&mut ui, skin::Setting::GlassVariant, 0.0));
        ui.set_css_var(sidebar, "--rf-glass-variant", Some("clear")).unwrap();
        g.settle(&mut ui);
        assert_eq!(looks(&ui), regular, "{scheme:?}: one variant for the whole UI");
    }
}

/// Small parts of Regular glass turn light or dark with their backdrop,
/// and their text follows: over a black page a segmented control is dark
/// glass with light text, over a white page light glass with dark text.
/// Large glass (the sidebar) does not flip.
#[test]
fn small_regular_glass_flips_and_its_text_follows() {
    for scheme in SCHEMES {
        let (mut ui, mut g) = open(Skin::LiquidGlass, scheme);
        let root = ui.context().root().unwrap();
        let segmented = all_of(&ui, root, "segmented")[1];
        let segment = all_of(&ui, segmented, "segment")[0];
        let sidebar = ui.select(".sidebar").unwrap()[0];
        let luminance = |c: Option<Value>| match c {
            Some(Value::Color(c)) => 0.2126 * ((c >> 16) & 0xFF) as f32 + 0.7152 * ((c >> 8) & 0xFF) as f32 + 0.0722 * (c & 0xFF) as f32,
            v => panic!("{v:?}"),
        };
        for (page, dark) in [("#000000", true), ("#ffffff", false), ("#000000", true)] {
            ui.set_stylesheet("page", &format!("#root, .body, .page, .card {{ background-color: {page} }}")).unwrap();
            measure(&mut ui, &mut g);
            let flipped = ui.select(":glass-dark").unwrap();
            assert_eq!(flipped.contains(&segmented), dark, "{scheme:?} over {page}");
            let text = luminance(ui.computed(segment, "color"));
            assert!(if dark { text > 200.0 } else { text < 60.0 }, "{scheme:?} over {page}: the text follows: {text}");
            assert!(!flipped.contains(&sidebar), "{scheme:?}: the sidebar does not flip");
        }
    }
}

/// Text on both variants is readable over a busy page, at every clarity
/// (Clear does not follow the clarity; it is checked at each anyway),
/// with the backdrop measured (small Regular glass turned light or dark).
#[test]
fn both_glass_variants_are_readable_over_a_busy_page() {
    let mut bad = Vec::new();
    for variant in [0.0, 1.0] {
        for clarity in [0.0, 0.5, 0.7, 1.0] {
            for scheme in SCHEMES {
                let what = format!("liquid-glass {} variant {variant} at clarity {clarity} over a busy page", scheme.class());
                let (mut ui, mut g) = open(Skin::LiquidGlass, scheme);
                assert!(skin::set_setting(&mut ui, skin::Setting::GlassVariant, variant));
                assert!(skin::set_setting(&mut ui, skin::Setting::GlassClarity, clarity));
                ui.set_stylesheet("busy", BUSY).unwrap();
                measure(&mut ui, &mut g);
                on_glass(&mut ui, &what, &mut bad);
                g.show_overlays(&mut ui);
                measure(&mut ui, &mut g);
                on_glass(&mut ui, &format!("{what}, overlays"), &mut bad);
            }
        }
    }
    assert!(bad.is_empty(), "{} texts on glass are hard to read:\n{}", bad.len(), bad.join("\n"));
}

/// With less transparency (the system's Reduce Transparency) the glass is
/// frostier: more blur, a fill that is not thinner, no refraction and no
/// color fringe. In Regular and in Clear.
#[test]
fn less_transparency_makes_the_glass_frostier() {
    for variant in [0.0, 1.0] {
        let (mut ui, mut g) = open(Skin::LiquidGlass, Scheme::Dark);
        assert!(skin::set_setting(&mut ui, skin::Setting::GlassVariant, variant));
        g.settle(&mut ui);
        let root = ui.context().root().unwrap();
        let toolbar = descendant(&ui, root, "toolbar");
        let blur = |g: &rf_render::Glass| g.filter.iter().find_map(|op| if let rf_render::effect::FilterOp::Blur(s) = op { Some(*s) } else { None }).unwrap_or(0.0);
        let before = glass_of(&mut ui, toolbar);
        let fill_before = fill_alpha(&ui, toolbar);
        assert!(before.refraction > 0.0);
        ui.set_reduced_transparency(true);
        g.settle(&mut ui);
        let after = glass_of(&mut ui, toolbar);
        assert_eq!((after.refraction, after.dispersion), (0.0, 0.0), "variant {variant}: no refraction");
        assert!(blur(&after) > blur(&before), "variant {variant}: more blur: {} from {}", blur(&after), blur(&before));
        assert!(fill_alpha(&ui, toolbar) >= fill_before, "variant {variant}: the fill is not thinner");
        ui.set_reduced_transparency(false);
        g.settle(&mut ui);
        assert_eq!(glass_of(&mut ui, toolbar).refraction, before.refraction);
    }
}

/// In a window that does not have the focus the glass recedes: its light
/// is weaker and its fill thicker. It comes back with the focus.
#[test]
fn the_glass_recedes_in_a_window_without_the_focus() {
    let (mut ui, mut g) = open(Skin::LiquidGlass, Scheme::Dark);
    let root = ui.context().root().unwrap();
    let toolbar = descendant(&ui, root, "toolbar");
    let look = |ui: &mut Ui| (glass_of(ui, toolbar).highlight, fill_alpha(ui, toolbar));
    let active = look(&mut ui);
    ui.set_page_state(renderfi::PageState { focused: false, ..renderfi::PageState::default() });
    g.settle(&mut ui);
    let inactive = look(&mut ui);
    assert!(inactive.0 < active.0 * 0.7 && inactive.1 > active.1, "it recedes: {inactive:?} from {active:?}");
    ui.set_page_state(renderfi::PageState::default());
    g.settle(&mut ui);
    assert_eq!(look(&mut ui), active);
}
