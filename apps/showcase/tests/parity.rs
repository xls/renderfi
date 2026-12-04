//! The Web parity demos (`assets/demos/parity`): each card shows a fix of
//! CSS or input that a port of a React app found. The tests check the
//! layout or the numbers that make each card's point, and that every
//! demo opens without problems in every skin, dark and light, wide and
//! narrow, with nothing wider than the stage.

use renderfi::{Action, Input, NodeId, Ui};
use rf_testkit::{Driver, TestApp, css, node, text};
use rf_widgets::skin::{Scheme, Skin};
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

fn open_app_with(skin: &str, scheme: Scheme, size: (f32, f32)) -> TestApp<App> {
    let mut ui = showcase::new_ui(Some(1));
    ui.set_time(0.0);
    let show = showcase::load_named(&mut ui, skin, scheme);
    let mut t = TestApp::new(ui, App(show), size);
    t.settle();
    t
}

fn open_demo(t: &mut TestApp<App>, id: &str) {
    let i = showcase::demos::find(id).unwrap_or_else(|| panic!("no demo {id}"));
    t.app.0.open(&mut t.ui, i);
    t.frame();
    assert!(t.app.0.problems().is_empty(), "{id}: {:?}", t.app.0.problems());
}

fn parity_demos() -> impl Iterator<Item = &'static showcase::demos::Demo> {
    showcase::demos::DEMOS.iter().filter(|d| d.group() == "parity")
}

/// Every node on the stage that `selector` finds.
fn all(t: &TestApp<App>, selector: &str) -> Vec<NodeId> {
    t.ui.select(&format!(".copy {selector}")).unwrap_or_default()
}

/// The first node on the stage that `selector` finds.
fn one(t: &TestApp<App>, selector: &str) -> NodeId {
    all(t, selector).first().copied().unwrap_or_else(|| panic!("no {selector} on the stage"))
}

fn rect(t: &TestApp<App>, n: NodeId) -> renderfi::Rect {
    t.ui.screen_rect(n).unwrap_or_else(|| panic!("{n:?} has no box"))
}

fn data_text(t: &TestApp<App>, path: &str) -> String {
    t.ui.data(path).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn data_num(t: &TestApp<App>, path: &str) -> f32 {
    t.ui.data(path).and_then(|v| v.as_f32()).unwrap_or(0.0)
}

fn text_of(t: &TestApp<App>, n: NodeId) -> String {
    t.ui.get(n, "text").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// The numbers in a text, in order.
fn numbers(s: &str) -> Vec<f64> {
    s.split(|c: char| !(c.is_ascii_digit() || c == '.')).filter_map(|w| w.trim_matches('.').parse().ok()).collect()
}

/// Every Web parity demo opens without problems or warnings in every
/// skin, on its dark and light side, in a wide and a phone-sized window,
/// and its cards wrap: nothing on the stage is wider than the stage.
#[test]
fn every_parity_demo_fits_every_skin_and_width() {
    let mut failures = Vec::new();
    for (size, label) in [(showcase::SIZE, "wide"), ((420.0, 900.0), "narrow")] {
        for skin in Skin::ALL {
            for scheme in [Scheme::Dark, Scheme::Light] {
                let mut t = open_app_with(skin.name(), scheme, size);
                for d in parity_demos() {
                    open_demo(&mut t, d.id);
                    t.advance(0.4);
                    let warnings = t.ui.take_warnings();
                    if !warnings.is_empty() || !t.app.0.problems().is_empty() {
                        failures.push(format!("{} {} {scheme:?} {label}: {:?} {warnings:?}", d.id, skin.name(), t.app.0.problems()));
                    }
                    let stage = rect(&t, t.ui.find("stage").unwrap());
                    for card in all(&t, ".pcard") {
                        let r = rect(&t, card);
                        if r.x < stage.x - 0.5 || r.x + r.width > stage.x + stage.width + 0.5 {
                            failures.push(format!("{} {} {label}: a card {r:?} is outside the stage {stage:?}", d.id, skin.name()));
                        }
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Pictures of every demo in two skins, wide and narrow, for a review
/// by eye (out/showcase/parity).
#[test]
fn parity_pictures() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = here.join("../../out/showcase/parity");
    for (skin, scheme, size, tag) in [("default", Scheme::Dark, showcase::SIZE, "dark"), ("harbor", Scheme::Light, showcase::SIZE, "light"), ("tokyo", Scheme::Dark, (420.0, 900.0), "narrow")] {
        let mut t = open_app_with(skin, scheme, size);
        for d in parity_demos() {
            open_demo(&mut t, d.id);
            t.advance(0.5);
            t.save_screenshot(&out.join(format!("{}-{tag}.png", d.id.replace('/', "-"))));
        }
    }
}

/// Boxes in a text break like words: the chips wrap at the edge, more so
/// in a narrower room; two boxes 100% wide take a line each.
#[test]
fn boxes_in_a_line_wrap() {
    let mut t = open_app_with("default", Scheme::Dark, showcase::SIZE);
    open_demo(&mut t, "parity/layout");
    let lines = |t: &TestApp<App>| {
        let mut ys: Vec<i32> = all(t, ".chip").iter().map(|&c| rect(t, c).y.round() as i32).collect();
        ys.dedup();
        ys.len()
    };
    let wide = lines(&t);
    assert!(wide >= 2, "the six chips do not fit 260 px: they wrap ({wide} lines)");
    t.click(text("110 px"));
    t.advance(0.5);
    let narrow = lines(&t);
    assert!(narrow > wide, "a narrower room has more lines: {narrow} after {wide}");
    let room = rect(&t, one(&t, ".room"));
    for c in all(&t, ".chip") {
        let r = rect(&t, c);
        assert!(r.x + r.width <= room.x + room.width + 0.5, "a chip {r:?} sticks out of the room {room:?}");
    }
    let wides = all(&t, ".wide");
    let (a, b) = (rect(&t, wides[0]), rect(&t, wides[1]));
    assert!(b.y >= a.y + a.height - 0.5 && (a.x - b.x).abs() < 0.5, "the two full-width boxes take a line each: {a:?} {b:?}");
}

/// The rail scrolls to the tile its transform moved.
#[test]
fn the_scroll_box_counts_the_moved_tile() {
    let mut t = open_app_with("default", Scheme::Dark, showcase::SIZE);
    open_demo(&mut t, "parity/layout");
    let rail = one(&t, ".rail");
    t.ui.scroll_to(rail, renderfi::ScrollOptions { x: Some(10_000.0), behavior: renderfi::ScrollBehavior::Instant, ..Default::default() });
    t.frame();
    let r = rect(&t, rail);
    let moved = rect(&t, one(&t, ".tile.moved"));
    // as in Chromium: the scroll size is the larger of the tiles as laid
    // out with the end padding (12 px) and the moved tile as drawn (40 px
    // further), so the moved tile ends at the rail's end
    let gap = r.x + r.width - (moved.x + moved.width);
    assert!(gap.abs() < 1.0, "after a scroll to the end the moved tile ends at the rail's end, not {gap} px before it");
}

/// The date, time and combo fields read the page's font size,
/// letter spacing and style; Tab puts :focus-visible on the field.
#[test]
fn the_fields_take_the_page_font() {
    let mut t = open_app_with("default", Scheme::Dark, showcase::SIZE);
    open_demo(&mut t, "parity/forms");
    let page = t.ui.layout(one(&t, ".page")).unwrap().style.text;
    for field in ["input", "date-picker", "time-picker", "combo-box"] {
        let n = one(&t, &format!(".page {field}"));
        let s = &t.ui.layout(n).unwrap().style.text;
        assert_eq!((s.font_size, s.letter_spacing, s.italic), (page.font_size, page.letter_spacing, page.italic), "{field} has the page's font");
    }
    t.click(css(".page input"));
    t.press("Tab");
    t.frame();
    let date = one(&t, ".page date-picker");
    assert!(t.ui.select(".copy .page date-picker:focus-visible").unwrap_or_default().contains(&date), "Tab shows the ring on the date field, not on its inner part");
}

/// The calendar of the date field is the widget's own UI, as a browser's
/// calendar is: it shows the skin's font (not the page's larger italic
/// font with wide letters) and its panel holds every day, in every skin,
/// dark and light, wide and on a phone. The field keeps the page's font.
#[test]
fn the_calendar_keeps_the_skin_font_and_fits() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = here.join("../../out/showcase/parity");
    let mut failures = Vec::new();
    for (size, label) in [(showcase::SIZE, "wide"), ((390.0, 844.0), "phone")] {
        for skin in Skin::ALL {
            for scheme in [Scheme::Dark, Scheme::Light] {
                let tag = format!("{} {scheme:?} {label}", skin.name());
                let mut t = open_app_with(skin.name(), scheme, size);
                open_demo(&mut t, "parity/forms");
                let page = t.ui.layout(one(&t, ".page")).unwrap().style.text;
                let root = t.ui.layout(t.ui.context().root().unwrap()).unwrap().style.text;
                t.click(css(".copy .page date-button"));
                t.advance(0.3);
                let Some(&popup) = all(&t, ".calendar-popup").first() else {
                    failures.push(format!("{tag}: the calendar did not open"));
                    continue;
                };
                let field = t.ui.layout(one(&t, ".page date-input")).unwrap().style.text;
                if (field.font_size, field.italic, field.letter_spacing) != (page.font_size, page.italic, page.letter_spacing) {
                    failures.push(format!("{tag}: the field lost the page font: {field:?}"));
                }
                let s = t.ui.layout(popup).unwrap().style.text;
                if (s.font_size, s.italic, s.letter_spacing, s.weight, s.family) != (root.font_size, false, 0.0, 400, root.family) {
                    failures.push(format!("{tag}: the calendar has not the skin's font: {} italic {} spacing {} (the skin: {} {:?})", s.font_size, s.italic, s.letter_spacing, root.font_size, root.family));
                }
                let p = rect(&t, popup);
                let inside = |r: renderfi::Rect| r.x >= p.x - 0.5 && r.y >= p.y - 0.5 && r.x + r.width <= p.x + p.width + 0.5 && r.y + r.height <= p.y + p.height + 0.5;
                for n in all(&t, ".calendar-popup calendar-day").into_iter().chain(all(&t, ".calendar-popup calendar-today")) {
                    let r = rect(&t, n);
                    if !inside(r) {
                        failures.push(format!("{tag}: a day {r:?} is outside the panel {p:?}"));
                        break;
                    }
                }
                if skin == Skin::Default || label == "phone" && skin == Skin::Tokyo {
                    t.save_screenshot(&out.join(format!("forms-calendar-{}-{scheme:?}-{label}.png", skin.name())));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A mouse drag from the button scrolls the list and clicks nothing; a
/// short press clicks.
#[test]
fn a_drag_from_a_button_scrolls_the_list() {
    let mut t = open_app_with("default", Scheme::Dark, showcase::SIZE);
    open_demo(&mut t, "parity/touch");
    let feed = one(&t, ".feed");
    let button = one(&t, ".feed > .item");
    t.drag_by(node(button), 0.0, -120.0);
    t.advance(0.5);
    assert!(t.ui.scroll_offset(feed).1 > 60.0, "the list scrolled: {:?}", t.ui.scroll_offset(feed));
    assert_eq!(data_num(&t, "parity.clicks"), 0.0, "the drag clicked nothing");
    t.ui.scroll_to(feed, renderfi::ScrollOptions { y: Some(0.0), behavior: renderfi::ScrollBehavior::Instant, ..Default::default() });
    t.frame();
    t.click(node(button));
    assert_eq!(data_num(&t, "parity.clicks"), 1.0, "a press without a drag clicks");
}

/// The drawer claims a push up from its list until it is at its top
/// stop; then the list scrolls.
#[test]
fn the_drawer_grows_before_its_list_scrolls() {
    let mut t = open_app_with("default", Scheme::Dark, showcase::SIZE);
    open_demo(&mut t, "parity/touch");
    let (drawer, list) = (one(&t, ".drawer"), one(&t, ".dlist"));
    let low = rect(&t, drawer).height;
    t.touch_drag_by(node(list), 0.0, -160.0);
    t.advance(0.5);
    let high = rect(&t, drawer).height;
    assert!(high > low + 100.0, "the drawer grew: {low} to {high}");
    assert_eq!(t.ui.scroll_offset(list).1, 0.0, "the list did not scroll while the drawer grew");
    assert_eq!(data_text(&t, "parity.claim"), "", "at its top the drawer gives up its claim");
    t.touch_drag_by(node(list), 0.0, -100.0);
    t.advance(0.5);
    assert!(t.ui.scroll_offset(list).1 > 40.0, "at the top the list scrolls: {:?}", t.ui.scroll_offset(list));
    assert_eq!(rect(&t, drawer).height, high, "the drawer stays at its top");
}

/// The list of rows that swipe, scrolled: its round corners cut the rows
/// as one picture, on the CPU and on Vulkan. The Archive buttons under
/// the rows do not show at the curve (they showed as a faint blue arc
/// next to the scroll bar, which looked like a border with no edges).
#[test]
fn the_buttons_under_the_rows_do_not_show_at_the_round_corners() {
    let size = (1280.0, 1400.0);
    let mut t = open_app_with("default", Scheme::Dark, size);
    open_demo(&mut t, "parity/touch");
    let list = one(&t, ".list");
    t.touch_drag_by(node(list), 0.0, -60.0);
    t.advance(1.0);
    assert!(t.ui.scroll_offset(list).1 > 20.0, "the list scrolled: {:?}", t.ui.scroll_offset(list));
    let r = rect(&t, list);
    assert!(r.y + r.height < size.1, "the list is in the window: {r:?}");
    let mut gpu = rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()).map_err(|e| eprintln!("SKIPPED Vulkan: no device ({e})")).ok();
    let (w, h) = (size.0 as u32, size.1 as u32);
    let mut pictures = |t: &mut TestApp<App>| {
        t.frame();
        let (dl, fonts) = t.ui.prepare_frame(size.0, size.1);
        let mut cpu = renderfi::Surface::new(w, h);
        rf_render::FatmapRenderer::new(0).render(dl, fonts, &mut cpu, 1.0, 0xFF00_0000);
        let mut out = vec![("CPU", cpu)];
        if let Some(gpu) = gpu.as_mut() {
            out.push(("Vulkan", gpu.render_to_surface(dl, fonts, w, h, 1.0, 0xFF00_0000).expect("Vulkan renders")));
        }
        out
    };
    let with = pictures(&mut t);
    t.ui.set_stylesheet("no-buttons", ".p-touch .act { visibility: hidden }").unwrap();
    let without = pictures(&mut t);
    let (x0, y0, x1, y1) = (r.x as u32, r.y as u32, (r.x + r.width).ceil() as u32, (r.y + r.height).ceil() as u32);
    for ((name, a), (_, b)) in with.iter().zip(&without) {
        let shown: Vec<(u32, u32)> = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| a.pixel(x, y) != b.pixel(x, y)).collect();
        assert!(shown.is_empty(), "{name}: the buttons show at {} pixels of the list, first at {:?}", shown.len(), shown.first());
    }
}

/// The handlers of on-transitionend, on-animationiteration and
/// on-animationend count; animationend bubbles to the nearest handler
/// with the animation's name.
#[test]
fn the_events_count() {
    let mut t = open_app_with("default", Scheme::Dark, showcase::SIZE);
    open_demo(&mut t, "parity/events");
    t.click(text("Move the ball"));
    t.advance(1.0);
    assert_eq!(data_num(&t, "parity.moved"), 1.0, "one transitionend");
    // three rounds of 700 ms: two new rounds and one end (at most one
    // event of a kind per frame, as on the web: frames of a tenth of a second)
    for _ in 0..20 {
        t.advance(0.1);
    }
    assert_eq!(data_num(&t, "parity.rounds"), 2.0);
    let ended = data_text(&t, "parity.ended");
    assert_eq!(ended, "pop ended", "animationend bubbles to the box around, with the name");
}

/// The pulsing rows out of view sleep: a frame styles a few nodes, far
/// fewer than the list has, also while it scrolls.
#[test]
fn rows_out_of_view_sleep() {
    let mut t = open_app_with("default", Scheme::Dark, showcase::SIZE);
    open_demo(&mut t, "parity/sleep");
    t.advance(1.0);
    let out = one(&t, ".sleep-out");
    let check = |t: &TestApp<App>| {
        let line = text_of(t, out);
        let n = numbers(&line);
        assert!(n.len() == 2, "the line has two numbers: {line}");
        assert!(n[1] > 300.0 && n[0] > 0.0 && n[0] < 60.0, "a frame styles the rows in view only: {line}");
    };
    check(&t);
    t.wheel(node(one(&t, ".pulses")), 0.0, 1500.0);
    t.advance(1.0);
    check(&t);
}

/// A scroll frame of the feed costs about the same with 100 and with
/// 3000 posts.
#[test]
fn a_long_feed_scrolls_at_a_flat_cost() {
    let mut t = open_app_with("default", Scheme::Dark, showcase::SIZE);
    open_demo(&mut t, "parity/feed");
    let mut painted = Vec::new();
    for pick in ["100 posts", "3000"] {
        t.click(text(pick));
        t.advance(0.5);
        let feed = one(&t, ".feed");
        for _ in 0..4 {
            t.wheel(node(feed), 0.0, 120.0);
            t.advance(0.1);
        }
        t.advance(0.4);
        let line = text_of(&t, one(&t, ".feed-out"));
        let n = numbers(&line);
        assert!(line.contains("A scroll frame") && n.len() >= 6, "{line}");
        painted.push((n[0], n[4], line));
    }
    let (small, large) = (&painted[0], &painted[1]);
    assert!(small.0 < 150.0 && large.0 > 2900.0, "{painted:?}");
    assert!(large.1 <= small.1 * 1.5 + 10.0, "a scroll frame paints about as much with 3000 posts: {painted:?}");
}

/// The theme editor sets --rf-accent on its panel; a var() that cannot
/// hold unsets the property with no warning.
#[test]
fn the_theme_editor_and_the_var_that_does_not_fit() {
    let mut t = open_app_with("default", Scheme::Dark, showcase::SIZE);
    open_demo(&mut t, "parity/theme");
    let primary = one(&t, ".themed .primary");
    let before = t.ui.layout(primary).unwrap().style.paint.background;
    t.click(css(".copy .swatch.s2"));
    t.advance(0.5);
    let after = t.ui.layout(primary).unwrap().style.paint.background;
    assert_ne!(before, after, "the primary button follows --rf-accent");
    let outside = t.ui.layout(one(&t, ".webby .primary")).unwrap().style.paint.background;
    assert_eq!(outside, before, "the panel with a page's own --accent keeps the skin's accent");
    let (bad, good) = (one(&t, ".probe.bad"), one(&t, ".probe.good"));
    assert!(rect(&t, bad).width < rect(&t, good).width, "the width from var(--w) with --w: red is unset");
    assert_eq!(t.ui.layout(bad).unwrap().style.paint.background >> 24, 0, "the background from var(--c) with --c: 12px is unset");
    assert!(t.ui.take_warnings().is_empty() && t.app.0.problems().is_empty());
}

