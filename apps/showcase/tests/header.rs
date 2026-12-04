//! The showcase's two bars stay one line at common window widths in every
//! skin: the header (#bar: the title, the tagline, the frame rate, the
//! skin switch, Copy CSS, Dark) and the demo's tool bar (#tools: the
//! demo's title and text, Replay, Reset, Speed, Stress, Reduced motion,
//! Profiler). The texts give up their room first (they end in an
//! ellipsis), then the less important buttons show only their icons.

use renderfi::{Key, NodeId, Ui};
use rf_testkit::{Driver, TestApp, id};
use rf_widgets::skin::{Scheme, Skin};
use showcase::Showcase;

struct App(Showcase);

impl Driver for App {
    fn input(&mut self, ui: &mut Ui, event: renderfi::Input) -> Vec<renderfi::Action> {
        self.0.input(ui, event)
    }
    fn take(&mut self, ui: &mut Ui, actions: Vec<renderfi::Action>) -> Vec<renderfi::Action> {
        self.0.take(ui, actions)
    }
    fn frame(&mut self, ui: &mut Ui) -> bool {
        self.0.frame(ui)
    }
    fn wake_at(&self) -> Option<f64> {
        self.0.wake_at()
    }
}

const WIDTHS: [f32; 4] = [1280.0, 1100.0, 1024.0, 900.0];

/// What is wrong with the bar `id` at `width`: children on more than one
/// row, or past the bar's right edge.
fn problems(ui: &Ui, id: &str, width: f32) -> Vec<String> {
    let bar = ui.find(id).unwrap();
    let r = ui.layout(bar).unwrap().rect;
    let kids: Vec<NodeId> = ui.context().node(bar).unwrap().children.to_vec();
    let mut out = Vec::new();
    let shown: Vec<(NodeId, renderfi::Rect)> = kids.iter().filter_map(|&k| Some((k, ui.layout(k)?.rect))).filter(|(_, r)| r.width > 0.0 && r.height > 0.0).collect();
    let middle = |r: &renderfi::Rect| r.y + r.height / 2.0;
    let first = shown.first().map(|(_, r)| middle(r)).unwrap_or(0.0);
    for (k, kr) in &shown {
        if (middle(kr) - first).abs() > 2.0 {
            out.push(format!("{id} at {width}: {} is on another row (y {} not {})", ui.describe(*k), middle(kr), first));
        }
        if kr.x + kr.width > r.x + r.width + 0.5 || kr.x + kr.width > width + 0.5 {
            out.push(format!("{id} at {width}: {} ends at {} past {}", ui.describe(*k), kr.x + kr.width, (r.x + r.width).min(width)));
        }
    }
    out
}

#[test]
fn the_header_and_the_tool_bar_stay_one_line() {
    let mut all = Vec::new();
    for skin in Skin::ALL {
        let mut ui = showcase::new_ui(Some(1));
        ui.set_time(0.0);
        let show = showcase::load(&mut ui, skin, Scheme::Dark);
        let mut t = TestApp::new(ui, App(show), showcase::SIZE);
        t.settle();
        for width in WIDTHS {
            t.set_size(width, showcase::SIZE.1);
            t.settle();
            for id in ["bar", "tools"] {
                all.extend(problems(&t.ui, id, width).into_iter().map(|p| format!("{}: {p}", skin.name())));
            }
            // the texts gave up room, but they still show something
            let w = |sel: &str| t.ui.layout(t.ui.select(sel).unwrap()[0]).unwrap().rect.width;
            let (tagline, heading) = (w("#tagline"), w("#tools > .heading"));
            if width >= 1024.0 && (tagline < 40.0 || heading < 100.0) {
                all.push(format!("{} at {width}: the tagline is {tagline} wide, the demo's title {heading}", skin.name()));
            }
        }
    }
    assert!(all.is_empty(), "{}", all.join("\n"));
}

/// The segment of the skin switch that is chosen.
fn chosen(ui: &Ui) -> Option<NodeId> {
    let skin = ui.find("skin")?;
    rf_widgets::widgets::radio::items(ui, skin).into_iter().find(|&i| ui.get(i, renderfi::atoms::CHECKED) == Ok(renderfi::Value::Bool(true)))
}

/// The skin switch (#skin) must end before Copy CSS, and its chosen
/// segment must show whole in the part of the switch that is not
/// scrolled away.
fn switch_problems(ui: &Ui, what: &str) -> Vec<String> {
    let skin = ui.find("skin").unwrap();
    let s = ui.layout(skin).unwrap().rect;
    let copy = ui.layout(ui.find("copycss").unwrap()).unwrap().rect;
    let mut out = Vec::new();
    if s.x + s.width > copy.x + 0.5 {
        out.push(format!("{what}: the switch ends at {} under Copy CSS at {}", s.x + s.width, copy.x));
    }
    let Some(c) = chosen(ui) else {
        out.push(format!("{what}: no segment is chosen"));
        return out;
    };
    let c = ui.layout(c).unwrap().rect;
    let x = c.x - ui.scroll_offset(skin).0;
    if x < s.x - 0.5 || x + c.width > s.x + s.width + 0.5 {
        out.push(format!("{what}: the chosen segment shows at {x}..{} out of the switch {}..{}", x + c.width, s.x, s.x + s.width));
    }
    out
}

fn showcase_at(skin: Skin, width: f32) -> TestApp<App> {
    let mut ui = showcase::new_ui(Some(1));
    ui.set_time(0.0);
    let show = showcase::load(&mut ui, skin, Scheme::Dark);
    let mut t = TestApp::new(ui, App(show), (width, showcase::SIZE.1));
    t.settle();
    t
}

/// When the skins do not fit, the switch shrinks into the room it has
/// (it never runs under Copy CSS) and scrolls; the chosen skin scrolls
/// into view when it changes, also by the arrow keys.
#[test]
fn the_skin_switch_scrolls_in_its_room() {
    let mut all = Vec::new();
    let mut scrolled = 0;
    for skin in Skin::ALL {
        for width in WIDTHS {
            let mut t = showcase_at(skin, width);
            all.extend(switch_problems(&t.ui, &format!("{} at {width}", skin.name())));
            let sw = t.ui.find("skin").unwrap();
            scrolled += usize::from(t.ui.has_class(sw, "scrolls"));
            // End chooses the last skin, Home the first, Left wraps to the last
            t.focus(&rf_testkit::node(chosen(&t.ui).unwrap()));
            for (key, name) in [(Key::End, "End"), (Key::Home, "Home"), (Key::Left, "Left")] {
                t.key(key);
                t.settle();
                all.extend(switch_problems(&t.ui, &format!("{} at {width} after {name}", skin.name())));
            }
        }
    }
    assert!(all.is_empty(), "{}", all.join("\n"));
    assert!(scrolled > 0, "the switch never scrolled: the test does not test it");
}

/// A wheel over the switch scrolls it sideways, and its edges fade where
/// more skins are hidden.
#[test]
fn a_wheel_scrolls_the_skin_switch() {
    let mut t = showcase_at(Skin::Default, 900.0);
    let sw = t.ui.find("skin").unwrap();
    assert!(t.ui.has_class(sw, "scrolls"), "the switch fits at 900: {:?}", t.ui.layout(sw).unwrap().rect);
    assert_eq!(t.ui.scroll_offset(sw).0, 0.0, "Default is chosen: the switch starts at its left");
    assert!(!t.ui.has_class(sw, "more-left") && t.ui.has_class(sw, "more-right"), "only the right edge fades at the start");
    let mask = format!("{:?}", t.computed(&id("skin"), "mask-image"));
    assert!(mask.contains("radient"), "the fade is a mask: {mask}");
    t.wheel(id("skin"), 0.0, 60.0);
    t.settle();
    let x = t.ui.scroll_offset(sw).0;
    assert!(x > 1.0, "the wheel did not scroll the switch: {x}");
    assert!(t.ui.has_class(sw, "more-left"), "the left edge fades after a scroll");
    // to the end: the right edge no longer fades
    for _ in 0..20 {
        t.wheel(id("skin"), 0.0, 120.0);
    }
    t.settle();
    assert!(t.ui.has_class(sw, "more-left") && !t.ui.has_class(sw, "more-right"), "at the end only the left edge fades");
}

/// In a wide window every skin fits: no scrolling, no fade.
#[test]
fn a_wide_skin_switch_does_not_scroll() {
    for skin in Skin::ALL {
        let t = showcase_at(skin, 1920.0);
        let sw = t.ui.find("skin").unwrap();
        for class in ["scrolls", "more-left", "more-right"] {
            assert!(!t.ui.has_class(sw, class), "{} at 1920: the switch has the class {class}", skin.name());
        }
        assert_eq!(t.ui.scroll_offset(sw), (0.0, 0.0));
        let p = switch_problems(&t.ui, skin.name());
        assert!(p.is_empty(), "{p:?}");
    }
}

/// The Glass control of the header: shown only with the Liquid Glass
/// skin. Tinted and Clear set the clarity of all the glass, the slider
/// follows them, and the slider moves the choice between them.
#[test]
fn the_glass_control_sets_how_clear_the_glass_is() {
    let mut t = showcase_at(Skin::Default, 1280.0);
    assert!(!t.is_visible(&id("glass")), "no Glass control with the default skin");
    t.app.0.set_skin(&mut t.ui, "liquid-glass", Scheme::Dark);
    t.settle();
    assert!(t.is_visible(&id("glass")), "the Glass control shows with Liquid Glass");
    assert_eq!(t.app.0.glass(), 0.7, "the default is Clear, the skin's own look");
    let mode = t.ui.find("glass-mode").unwrap();
    let slider = t.ui.find("glass-clarity").unwrap();
    assert_eq!(rf_widgets::radio::value(&t.ui, mode), "clear");

    t.click(rf_testkit::css("#glass-mode > segment[value=tinted]"));
    t.settle();
    assert_eq!(t.app.0.glass(), 0.0, "Tinted");
    assert_eq!(rf_widgets::slider::value(&t.ui, slider), 0.0, "the slider follows");

    t.click(rf_testkit::css("#glass-mode > segment[value=clear]"));
    t.settle();
    assert_eq!(t.app.0.glass(), 0.7, "Clear");
    assert!((rf_widgets::slider::value(&t.ui, slider) - 0.7).abs() < 1e-5, "the slider follows");

    // the slider: at its low end the choice is Tinted, at its high end Clear
    t.focus(&id("glass-clarity"));
    t.key(Key::Home);
    t.settle();
    assert_eq!(t.app.0.glass(), 0.0, "the slider sets the clarity");
    assert_eq!(rf_widgets::radio::value(&t.ui, mode), "tinted");
    t.key(Key::End);
    t.settle();
    assert_eq!(t.app.0.glass(), 1.0);
    assert_eq!(rf_widgets::radio::value(&t.ui, mode), "clear");

    // gone again with another skin
    t.app.0.set_skin(&mut t.ui, "harbor", Scheme::Dark);
    t.settle();
    assert!(!t.is_visible(&id("glass")), "no Glass control with Harbor");
}
