//! The showcase, headless: every demo opens, runs without CSS warnings and
//! changes its picture over time (the widget demos at rest only open
//! without warnings); a few demos have golden frames (tree text and pixel
//! hash); editing the CSS applies it; the stress and reduced motion
//! switches work; demos that wait for work show their card; every widget
//! type has a demo; every skin and side opens every widget demo; a skin
//! switch builds nothing again.

use renderfi::{Action, Input, NodeId, Ui};
use rf_testkit::{Driver, Golden, TestApp, css, text};
use rf_widgets::skin::{Scheme, Skin};
use showcase::Showcase;
use showcase::demos::DEMOS;
use std::collections::HashSet;

/// The showcase as a test driver.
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

fn open_app() -> TestApp<App> {
    open_app_with("default", Scheme::Dark)
}

/// The app with a skin (a skin's name or `platform`) and a side.
fn open_app_with(skin: &str, scheme: Scheme) -> TestApp<App> {
    let mut ui = showcase::new_ui(Some(1));
    // the test clock from the start, so the demos' animations start on it
    ui.set_time(0.0);
    let show = showcase::load_named(&mut ui, skin, scheme);
    let mut t = TestApp::new(ui, App(show), showcase::SIZE);
    t.settle();
    t
}

fn open_demo(t: &mut TestApp<App>, id: &str) {
    let i = showcase::demos::find(id).unwrap_or_else(|| panic!("no demo {id}"));
    t.app.0.open(&mut t.ui, i);
    t.frame();
}

fn stage_hash(t: &mut TestApp<App>) -> u64 {
    t.screenshot_of(&css("#stage")).hash()
}

/// The `.try` element of the demo (its main control), if it has one.
fn try_node(t: &TestApp<App>) -> Option<NodeId> {
    t.ui.select(".copy .try").ok().and_then(|v| v.first().copied())
}

#[test]
fn every_demo_runs_without_warnings_and_moves() {
    let mut t = open_app();
    let mut gated = Vec::new();
    let mut failures = Vec::new();
    for (i, d) in DEMOS.iter().enumerate() {
        t.app.0.open(&mut t.ui, i);
        t.frame();
        if t.app.0.is_gated() {
            assert!(d.needs.is_some(), "{}: a demo that works on master shows the gate card: {:?}", d.id, t.app.0.problems());
            assert!(t.app.0.copies().is_none(), "{}: a gated demo builds no copies", d.id);
            t.expect(css("#gate")).visible();
            gated.push(format!("{}: {:?}", d.id, t.app.0.problems()));
            continue;
        }
        t.expect(css("#gate")).hidden();
        if d.still {
            // widgets at rest: they open (their popups too) without problems
            if let Some(node) = try_node(&t) {
                t.click(rf_testkit::node(node));
                t.advance(0.3);
            }
            if !t.app.0.problems().is_empty() {
                failures.push(format!("{}: {:?}", d.id, t.app.0.problems()));
            }
            let warnings = t.ui.take_warnings();
            if !warnings.is_empty() {
                failures.push(format!("{}: {warnings:?}", d.id));
            }
            continue;
        }
        let mut hashes = HashSet::new();
        hashes.insert(stage_hash(&mut t));
        if let Some(node) = try_node(&t) {
            t.click(rf_testkit::node(node));
            t.send(Input::Wheel { dx: 0.0, dy: 80.0 });
        }
        for _ in 0..12 {
            t.advance(0.15);
            hashes.insert(stage_hash(&mut t));
        }
        if hashes.len() < 2 {
            failures.push(format!("{}: the picture does not change over time", d.id));
        }
        if !t.app.0.problems().is_empty() {
            failures.push(format!("{}: {:?}", d.id, t.app.0.problems()));
        }
        let warnings = t.ui.take_warnings();
        if !warnings.is_empty() {
            failures.push(format!("{}: {warnings:?}", d.id));
        }
    }
    println!("waiting for work: {gated:#?}");
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn the_gates_follow_the_build() {
    let t = open_app();
    for (i, d) in DEMOS.iter().enumerate() {
        match (d.needs, t.app.0.check(i)) {
            (None, None) => {}
            (Some(_), Some(c)) => {
                // what makes it wait is named, so the card can say it
                if !c.ok() {
                    assert!(c.problems.iter().all(|p| !p.is_empty()), "{}", d.id);
                }
            }
            (needs, check) => panic!("{}: needs {needs:?} but check {check:?}", d.id),
        }
    }
    // the demos that work today pass the same check
    for d in DEMOS.iter().filter(|d| d.needs.is_none()) {
        let read = |p: String| String::from_utf8(t.ui.read_asset(&p).unwrap()).unwrap();
        let c = showcase::check_demo(&read(d.css_path()), &read(d.markup_path()));
        assert!(c.ok(), "{}: {:?}", d.id, c.problems);
    }
}

/// A short text of the stage: each node's type, classes, place and
/// opacity, for the goldens.
fn stage_text(ui: &Ui, node: NodeId, depth: usize, out: &mut String) {
    use std::fmt::Write;
    if let Some(l) = ui.layout(node) {
        let class = ui.get(node, "class").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let ctx = ui.context();
        let ty = ctx.node(node).and_then(|n| ctx.registry().get(n.ty)).and_then(|t| ctx.atom_name(t.name)).map_or("?".to_string(), |n| n.to_string());
        let r = ui.screen_rect(node).unwrap_or(l.rect);
        let _ = writeln!(out, "{:indent$}{ty}.{class} {:.0} {:.0} {:.0}x{:.0} o{:.2}", "", r.x, r.y, r.width, r.height, l.style.paint.opacity, indent = depth * 2);
    }
    for k in ui.context().node(node).map(|n| n.children.clone()).unwrap_or_default() {
        stage_text(ui, k, depth + 1, out);
    }
}

#[test]
fn golden_frames() {
    golden_cases(&[
        ("transitions/easings", "transitions-easings", None, &[0.5, 1.0]),
        ("keyframes/spinner", "keyframes-spinner", None, &[0.3]),
        ("modern/container", "modern-container", Some("Narrow / wide"), &[0.75, 2.0]),
    ]);
}

/// The golden frames of the filtered grid, which moves in one step (FLIP).
#[test]
fn filter_golden_frames() {
    golden_cases(&[("layout/filter", "layout-filter-flip", Some("Red"), &[0.2, 1.0])]);
}

/// Golden frames of demos: (demo, the name of its goldens, a control to
/// click first, the times to look at). A golden is named by the name and
/// the time.
fn golden_cases(cases: &[(&str, &str, Option<&str>, &[f64])]) {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let golden = Golden::new(here.join("tests/golden"), here.join("../../out/golden/showcase"));
    let mut t = open_app();
    for &(id, golden_name, click, times) in cases {
        open_demo(&mut t, id);
        let start = t.now();
        if let Some(label) = click {
            t.click(text(label).within(css(".copy")));
        }
        for &at in times {
            let now = t.now();
            t.advance(start + at - now);
            let mut dump = String::new();
            let copies = t.app.0.copies().expect("the demo is on the stage");
            stage_text(&t.ui, copies, 0, &mut dump);
            let shot = t.screenshot_of(&css("#stage"));
            golden.check(&format!("{golden_name}-{at}")).text("txt", &dump).hash(&shot).finish();
        }
    }
}

/// The modern/media demo switches between its desktop and its phone
/// layout when the window gets narrow and wide again: the media signals.
#[test]
fn the_media_demo_follows_the_window_width() {
    let mut t = open_app();
    open_demo(&mut t, "modern/media");
    t.expect(css(".copy .m-media .side")).visible();
    assert!(t.ui.select(".copy .m-media .tabs").unwrap().is_empty());
    t.set_size(700.0, 820.0);
    assert!(t.ui.select(".copy .m-media .side").unwrap().is_empty(), "narrow: no side bar");
    assert_eq!(t.ui.select(".copy .m-media .tabs").unwrap().len(), 1, "narrow: the tabs at the bottom");
    assert_eq!(t.ui.data("media.compact"), Some(&renderfi::Value::Bool(true)));
    t.set_size(showcase::SIZE.0, showcase::SIZE.1);
    t.expect(css(".copy .m-media .side")).visible();
    assert!(t.ui.take_warnings().is_empty());
}

#[test]
fn editing_the_css_applies_it() {
    let mut t = open_app();
    open_demo(&mut t, "transitions/color");
    let swatch = |t: &TestApp<App>| t.ui.select(".copy .swatch").unwrap()[0];
    let width = |t: &TestApp<App>| t.ui.layout(swatch(t)).unwrap().rect.width;
    assert_eq!(width(&t), 76.0);
    // type a rule at the end of the CSS
    t.click(css("#css-editor"));
    t.press("Ctrl+End");
    t.type_text("\n.t-color .swatch { width: 210 }\n");
    // it waits for the typing to stop, then applies
    assert_eq!(width(&t), 76.0);
    t.advance(showcase::DEBOUNCE + 0.05);
    t.frame();
    assert_eq!(width(&t), 210.0);
    assert!(t.app.0.css().contains("width: 210"));
    assert!(t.app.0.problems().is_empty(), "{:?}", t.app.0.problems());

    // a property this build does not know: a warning in the status line
    t.type_text(".t-color .swatch { colr: red }\n");
    t.advance(showcase::DEBOUNCE + 0.05);
    t.frame();
    assert!(t.app.0.problems().iter().any(|p| p.contains("colr")), "{:?}", t.app.0.problems());

    // a sheet that does not parse: the problem is shown and the last good sheet stays
    t.type_text(".t-color .swatch {{ width: 90 }\n");
    t.advance(showcase::DEBOUNCE + 0.05);
    t.frame();
    assert!(!t.app.0.problems().is_empty());
    assert_eq!(width(&t), 210.0);

    // Reset: the demo's own CSS again
    t.click(text("Reset"));
    t.frame();
    assert_eq!(width(&t), 76.0);
    assert!(t.app.0.problems().is_empty(), "{:?}", t.app.0.problems());
}

/// Copy and paste in the live CSS editor with no app code: the keys make
/// requests of the UI, and rf-app's `ClipboardHost` (what the showcase's
/// `AppWindow` has) carries them out on the headless backend's clipboard.
#[test]
fn the_css_editor_copies_and_pastes() {
    use rf_platform as pf;
    let mut t = open_app();
    t.ui.set_edit_keys(renderfi::EditKeys::Pc);
    open_demo(&mut t, "transitions/color");
    let mut platform = pf::Platform::headless();
    let mut window = platform.create_window(&pf::WindowDesc::default()).unwrap();
    let mut probe = platform.create_window(&pf::WindowDesc::default()).unwrap();
    let mut host = rf_app::ClipboardHost::new();
    let ed = t.ui.find("css-editor").unwrap();
    t.click(css("#css-editor"));
    // copy the first rule's selector
    let sheet = rf_widgets::code::text(&mut t.ui, ed).unwrap();
    let end = sheet.find('{').unwrap();
    rf_widgets::code::set_selections(&mut t.ui, ed, &[(0, end)]);
    t.press("Ctrl+C");
    host.serve(&mut window, &mut t.ui);
    probe.request_clipboard_data(pf::Selection::Clipboard, &[pf::mime::TEXT]);
    let copied = platform.wait_events(None).into_iter().find_map(|e| match e {
        pf::Event::ClipboardData { data: Some(d), .. } => d.text(),
        _ => None,
    });
    assert_eq!(copied.as_deref(), Some(&sheet[..end]));
    // another app copies a rule; Ctrl+V at the end of the sheet pastes it
    probe.set_clipboard(".t-color .swatch { width: 230 }\n");
    t.press("Ctrl+End");
    t.press("Ctrl+V");
    host.serve(&mut window, &mut t.ui);
    for e in platform.wait_events(None) {
        if let Some(actions) = host.answer(&mut t.ui, &e) {
            let _ = t.app.0.take(&mut t.ui, actions);
        }
    }
    assert!(rf_widgets::code::text(&mut t.ui, ed).unwrap().ends_with("width: 230 }\n"));
    // it applies like typed text
    t.advance(showcase::DEBOUNCE + 0.05);
    t.frame();
    let swatch = t.ui.select(".copy .swatch").unwrap()[0];
    assert_eq!(t.ui.layout(swatch).unwrap().rect.width, 230.0);
}

#[test]
fn editing_the_markup_rebuilds_the_stage() {
    let mut t = open_app();
    open_demo(&mut t, "keyframes/shake");
    t.click(text("Markup"));
    t.click(css("#markup-editor"));
    t.press("Ctrl+Home");
    t.press("Ctrl+End");
    // a broken document: shown as a problem, the stage keeps the old copies
    t.type_text("<box");
    t.advance(showcase::DEBOUNCE + 0.05);
    t.frame();
    assert!(t.app.0.problems().iter().any(|p| p.starts_with("markup")), "{:?}", t.app.0.problems());
}

#[test]
fn stress_multiplies_the_demo() {
    let mut t = open_app();
    open_demo(&mut t, "keyframes/spinner");
    t.click(text("x200"));
    let copies = t.app.0.copies().unwrap();
    assert_eq!(t.ui.context().node(copies).unwrap().children.len(), 200);
    t.advance(0.2);
    t.advance(0.2);
    t.click(text("x1"));
    let copies = t.app.0.copies().unwrap();
    assert_eq!(t.ui.context().node(copies).unwrap().children.len(), 1);
}

#[test]
fn reduced_motion_stops_the_demos() {
    let mut t = open_app();
    open_demo(&mut t, "transitions/easings");
    t.click(rf_testkit::id("reduced"));
    t.frame();
    assert!(t.ui.reduced_motion());
    // the easings demo stops its balls in `@media (prefers-reduced-motion: reduce)`
    let a = stage_hash(&mut t);
    t.advance(0.4);
    let b = stage_hash(&mut t);
    assert_eq!(a, b, "the balls stand still with reduced motion");
    // the spinners say nothing to stop: they keep turning, like on the web
    open_demo(&mut t, "keyframes/spinner");
    t.frame();
    let a = stage_hash(&mut t);
    t.advance(0.3);
    assert_ne!(stage_hash(&mut t), a, "the spinners still move with reduced motion");
    // without reduced motion the balls move again
    open_demo(&mut t, "transitions/easings");
    t.click(rf_testkit::id("reduced"));
    t.frame();
    let a = stage_hash(&mut t);
    t.advance(0.4);
    assert_ne!(stage_hash(&mut t), a, "it moves again");
}

#[test]
fn the_list_filters_and_opens_demos() {
    let mut t = open_app();
    t.click(css("demo-link").has_text("Sticky headers"));
    assert_eq!(t.app.0.demo().id, "scrolling/sticky");
    t.fill(css("#filter"), "spin");
    t.settle();
    t.expect(css("demo-link").has_text("Loading spinners")).visible();
    t.expect(css("demo-link").has_text("Sticky headers")).hidden();
}

/// Pictures of the app with a few demos, for people to look at
/// (out/showcase/*.png; never compared, never committed).
#[test]
fn pictures() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = here.join("../../out/showcase");
    let mut t = open_app();
    for id in ["transitions/easings", "modern/container", "effects/glass", "components/card", "pictures/formats", "pictures/fit", "pictures/render-target", "pictures/svg", "text/fonts"] {
        open_demo(&mut t, id);
        t.advance(0.6);
        t.save_screenshot(&out.join(format!("{}.png", id.replace('/', "-"))));
    }
    open_demo(&mut t, "keyframes/spinner");
    t.click(text("x200"));
    t.advance(0.3);
    t.save_screenshot(&out.join("stress.png"));
}

/// The moon list of the markers demo draws its markers: each marker is an
/// emoji of an `@counter-style` (a moon phase) from the system's colour
/// emoji font, drawn where the marker is (the CPU renderer drew colour
/// glyphs of a moved run without the move: the moons were outside their
/// markers). A machine without a colour emoji font skips the check.
#[test]
fn the_moon_markers_draw() {
    // the app's fonts and the system's, as the window has them
    let mut ui = showcase::new_ui(Some(1));
    ui.set_time(0.0);
    ui.enable_system_fonts();
    let (moon, _) = ui.fonts().glyph_for_emoji('\u{1F311}', renderfi::FontId(0));
    if !moon.is_color() {
        eprintln!("SKIPPED: no colour emoji font on this system");
        return;
    }
    let show = showcase::load_named(&mut ui, "default", Scheme::Dark);
    let mut t = TestApp::new(ui, App(show), showcase::SIZE);
    t.settle();
    open_demo(&mut t, "text/markers");
    t.advance(0.3);
    let markers = t.ui.select("#stage .moon li-marker").unwrap();
    assert_eq!(markers.len(), 5, "five moon markers");
    let shot = t.screenshot();
    for (i, &m) in markers.iter().enumerate() {
        let r = t.ui.screen_rect(m).expect("a laid out marker");
        let crop = rf_testkit::crop(&shot, r);
        let bg = crop.pixel(0, 0);
        let area = (crop.width() * crop.height()) as usize;
        let ink = (0..crop.height()).flat_map(|y| (0..crop.width()).map(move |x| (x, y))).filter(|&(x, y)| crop.pixel(x, y) != bg).count();
        // a moon fills about half of its marker; a missing glyph's box
        // is a thin frame
        assert!(ink * 3 > area, "marker {i} {:?} at {r:?} draws its moon: {ink} of {area} pixels", t.ui.text_content(m));
    }
}

/// Transforms in the frame's list that are marked as moving (their text is
/// drawn as a scaled picture, not sharp).
fn moving_transforms(t: &mut TestApp<App>) -> usize {
    let (w, h) = showcase::SIZE;
    let (dl, _) = t.ui.prepare_frame(w, h);
    dl.flatten().cmds.iter().filter(|c| matches!(c, renderfi::Cmd::PushTransform { animating: true, .. })).count()
}

/// The card component under the pointer grows to scale(1.02) and stays:
/// when the transition ends, its transform is still, so its text is drawn
/// sharp at the new scale again.
#[test]
fn a_transform_at_rest_is_drawn_sharp() {
    let mut t = open_app();
    open_demo(&mut t, "components/card");
    t.advance(1.0);
    t.hover(css(".copy promo-card.try"));
    t.advance(0.1);
    assert!(moving_transforms(&mut t) > 0, "the card grows");
    t.advance(1.0);
    t.frame();
    assert_eq!(moving_transforms(&mut t), 0, "the card is still");
}

/// The heights of the first accordion body while it opens: they only grow,
/// and the last is the height it rests at (it does not open too far and
/// shrink back).
#[test]
fn the_accordion_opens_without_overshoot() {
    let mut t = open_app();
    open_demo(&mut t, "transitions/accordion");
    let body = t.ui.select(".copy .body").unwrap()[0];
    t.click(css(".copy .head.try"));
    let mut heights = Vec::new();
    for _ in 0..40 {
        t.advance(1.0 / 60.0);
        heights.push(t.ui.layout(body).unwrap().rect.height);
    }
    let rest = *heights.last().unwrap();
    for w in heights.windows(2) {
        assert!(w[1] >= w[0] - 0.01, "the body shrinks while it opens: {heights:?}");
    }
    assert!(heights.iter().all(|&h| h <= rest + 0.01), "the body opens past its height {rest}: {heights:?}");
}

/// Quick clicks on an accordion header while its body slides, in both
/// accordion demos: each slide starts where the last one is, goes one way
/// with no jump, turns back in the part of the time it had gone (as in
/// CSS), and the headers below follow the body in every frame.
#[test]
fn quick_clicks_on_an_accordion_stay_smooth() {
    let demos = [
        ("transitions/accordion", ".copy .body", ".copy .head", ".copy .head.try", 0.32),
        ("widgets/accordion", ".copy accordion-body", ".copy accordion-header", ".copy accordion-section.try accordion-header", 0.22),
    ];
    for (demo, bodies, heads, head, duration) in demos {
        let mut t = open_app();
        open_demo(&mut t, demo);
        t.settle();
        let body = t.ui.select(bodies).unwrap()[0];
        let next = t.ui.select(heads).unwrap()[1];
        let h = |t: &TestApp<App>| t.ui.layout(body).unwrap().rect.height;
        // the space from the body's bottom to the next header stays
        let gap = |t: &TestApp<App>| {
            let (b, n) = (t.ui.layout(body).unwrap().rect, t.ui.layout(next).unwrap().rect);
            n.y - (b.y + b.height)
        };
        let space = gap(&t);
        // the full height: the open body at rest
        let was_open = h(&t) > 0.0;
        if !was_open {
            t.mouse_down(css(head));
            t.mouse_up(css(head));
            t.settle();
        }
        let full = h(&t);
        assert!(full > 20.0, "{demo}: {full}");
        // the steepest step of the curve at 60 frames a second (about twice a line's)
        let most = 2.2 * full / (duration as f32 * 60.0) + 0.5;
        let mut last = h(&t);
        for (k, frames) in [6, 3, 2, 4, 1, 5, 3, 8, 2, 30].into_iter().enumerate() {
            t.mouse_down(css(head));
            t.mouse_up(css(head));
            let mut slide = vec![last];
            for _ in 0..frames {
                t.advance(1.0 / 60.0);
                slide.push(h(&t));
                assert!((gap(&t) - space).abs() < 0.01, "{demo}: the next header follows the body");
            }
            let dir = (slide[slide.len() - 1] - slide[0]).signum();
            for w in slide.windows(2) {
                let d = (w[1] - w[0]) * dir;
                assert!(d > -0.01 && d <= most, "{demo}, slide {k}: a jump or a turn: {slide:?}");
            }
            last = slide[slide.len() - 1];
        }
        t.settle();
        let rest = h(&t);
        assert!(rest == 0.0 || rest == full, "{demo}: rests open or shut: {rest}");
    }
}

/// The middle points of the boxes drawn with this background color (the
/// middle does not move when a card shrinks around it).
fn drawn_middles(t: &mut TestApp<App>, color: u32) -> Vec<(f32, f32)> {
    let (w, h) = showcase::SIZE;
    let (dl, _) = t.ui.prepare_frame(w, h);
    dl.flatten()
        .cmds
        .iter()
        .filter_map(|c| match c {
            renderfi::Cmd::Rect { rect, fill: renderfi::Fill::Solid(f), .. } if *f == color => Some((rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)),
            _ => None,
        })
        .collect()
}

/// The filtered grid, frame by frame, in one step (FLIP): the cards that
/// leave fade out where they are and never move, the cards that stay glide
/// to their new places at once. A second filter before the first one ends
/// starts from what is drawn: the cards that leave now stay where they are
/// drawn (they never glide back to their old places), and the cards that
/// come in end at their places.
#[test]
fn the_filtered_grid_moves_in_one_step() {
    const RED: u32 = 0xFFC9_483F;
    const BLUE: u32 = 0xFF3A_6FD8;
    const GREEN: u32 = 0xFF2F_9A4A;
    let mut t = open_app();
    open_demo(&mut t, "layout/filter");
    t.advance(0.5);
    // (the places in the layout: `screen_rect` gives where a gliding card is drawn)
    let laid = |t: &TestApp<App>, class: &str| -> Vec<(f32, f32)> {
        let mut v: Vec<(f32, f32)> = t.ui.select(&format!(".copy .card.{class}")).unwrap().iter().map(|&n| t.ui.layout(n).unwrap().rect).map(|r| (r.x + r.width / 2.0, r.y + r.height / 2.0)).collect();
        v.sort_by(|a, b| (a.1, a.0).partial_cmp(&(b.1, b.0)).unwrap());
        v
    };
    let close = |p: (f32, f32), q: (f32, f32)| (p.0 - q.0).abs() < 1.0 && (p.1 - q.1).abs() < 1.0;
    let same = |a: &[(f32, f32)], b: &[(f32, f32)]| {
        let mut a = a.to_vec();
        a.sort_by(|p, q| (p.1, p.0).partial_cmp(&(q.1, q.0)).unwrap());
        a.len() == b.len() && a.iter().zip(b).all(|(p, q)| close(*p, *q))
    };
    // every drawn card of this colour is at one of these places
    let stays = |now: &[(f32, f32)], at: &[(f32, f32)]| now.iter().all(|p| at.iter().any(|q| close(*p, *q)));
    let before_red = drawn_middles(&mut t, RED);
    let (before_blue, before_green) = (drawn_middles(&mut t, BLUE), drawn_middles(&mut t, GREEN));
    assert_eq!((before_red.len(), before_blue.len(), before_green.len()), (4, 4, 4));

    // All -> Red, frames at 60 per second
    t.click(text("Red").within(css(".copy")));
    let mut red_moved = false;
    for frame in 0..9 {
        t.advance(1.0 / 60.0);
        let (blue, green) = (drawn_middles(&mut t, BLUE), drawn_middles(&mut t, GREEN));
        assert!(stays(&blue, &before_blue) && stays(&green, &before_green), "frame {frame}: a card that leaves moved: {blue:?} {green:?}");
        red_moved |= !same(&drawn_middles(&mut t, RED), &before_red);
    }
    assert!(red_moved, "the red cards glide at once, with the others fading");
    let red_target = laid(&t, "red");
    assert!(!same(&red_target, &before_red), "the red cards have new places");

    // Red -> Green half way: the red cards stay where they are drawn now
    let red_now = drawn_middles(&mut t, RED);
    assert!(!same(&red_now, &red_target) && !same(&red_now, &before_red), "half way: {red_now:?}");
    t.click(text("Green").within(css(".copy")));
    for frame in 0..60 {
        t.advance(1.0 / 60.0);
        let red = drawn_middles(&mut t, RED);
        assert!(stays(&red, &red_now), "frame {frame}: a red card that leaves moved: {red:?}, it was at {red_now:?}");
        assert!(stays(&drawn_middles(&mut t, BLUE), &before_blue), "frame {frame}: a blue card moved");
    }
    t.advance(1.0);
    assert!(same(&drawn_middles(&mut t, GREEN), &laid(&t, "green")), "the green cards are at their places");
    for class in ["red", "blue"] {
        let n = t.ui.select(&format!(".copy .card.{class}")).unwrap()[0];
        assert_eq!(t.ui.layout(n).unwrap().style.paint.opacity, 0.0, "{class} cards are gone");
    }
    assert!(t.ui.take_warnings().is_empty());
}

/// The ripple button: a press at its left side starts the ripple there
/// (`--rf-press-x`), not in the middle. It grows while held, and after the
/// release it fades out at the same place.
#[test]
fn the_ripple_starts_at_the_press_point() {
    let mut t = open_app();
    open_demo(&mut t, "interaction/buttons");
    t.advance(1.0);
    let button = t.ui.select(".copy .ripple").unwrap()[0];
    let ripple = t.ui.context().node(button).unwrap().children.iter().copied().find(|&c| t.ui.is_generated(c)).expect("the ::after node");
    let b = t.ui.screen_rect(button).unwrap();
    let (x, y) = (b.x + 8.0, b.y + b.height / 2.0);
    let center = |t: &TestApp<App>| {
        let r = t.ui.screen_rect(ripple).unwrap();
        (r.x + r.width / 2.0, r.y + r.height / 2.0, r.width)
    };
    t.mouse_down((x, y));
    t.advance(0.05);
    let (cx, cy, small) = center(&t);
    assert!(cx < b.x + b.width / 2.0, "the ripple is left of the middle: {cx} in {b:?}");
    assert!((cx - x).abs() < 1.0 && (cy - y).abs() < 1.0, "it is centered on the press point {x},{y}: {cx},{cy}");
    t.advance(0.5);
    let (_, _, big) = center(&t);
    assert!(big > small && big > b.width, "it grows to cover the button: {small} -> {big}");
    let shown = t.ui.layout(ripple).unwrap().style.paint.opacity;
    t.mouse_up((x, y));
    t.advance(0.2);
    let (after, _, _) = center(&t);
    let fading = t.ui.layout(ripple).unwrap().style.paint.opacity;
    assert!(fading < shown && fading > 0.0, "it fades after the release: {shown} -> {fading}");
    assert!((after - x).abs() < 1.0, "it fades where it started: {after}");
}

/// The Widgets and Skinning demos.
fn widget_demos() -> impl Iterator<Item = (usize, &'static showcase::demos::Demo)> {
    DEMOS.iter().enumerate().filter(|(_, d)| matches!(d.group(), "widgets" | "skinning"))
}

/// `word` stands in `text` as a whole name (not as a piece of a longer
/// name: `menu` is not in `menu-bar`).
fn has_word(text: &str, word: &str) -> bool {
    let name = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(name) && !after.is_some_and(name)
    })
}

/// Every node type that rf-widgets registers for apps to use (its docs do
/// not say "Made by", which marks the parts a widget makes itself) is in
/// the markup or the CSS of a Widgets or Skinning demo. A new widget type
/// with no demo fails here.
#[test]
fn every_widget_type_has_a_demo() {
    let mut ui = showcase::new_ui(Some(1));
    let before = ui.context().registry().len();
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
    let ctx = ui.context();
    let mut types = Vec::new();
    for i in before + 1..=ctx.registry().len() {
        let info = ctx.registry().get(renderfi::TypeId(i as u32)).unwrap();
        if info.doc.contains("Made by") {
            continue;
        }
        types.push(ctx.atom_name(info.name).unwrap().to_string());
    }
    assert!(types.len() > 40, "the widget types: {types:?}");
    let mut text = String::new();
    for (_, d) in widget_demos() {
        for path in [d.markup_path(), d.css_path()] {
            text.push_str(&String::from_utf8(ui.read_asset(&path).unwrap()).unwrap());
        }
    }
    let missing: Vec<&String> = types.iter().filter(|t| !has_word(&text, t)).collect();
    assert!(missing.is_empty(), "widget types with no demo in apps/showcase/assets/demos/widgets: {missing:?}");
    // the content widgets of their own crates too
    for t in ["chart", "markdown", "input", "textarea", "splitter", "span", "b", "i", "code"] {
        assert!(has_word(&text, t), "{t} has no demo");
    }
}

/// Every demo is two files in `assets/demos` (its CSS and its markup), and
/// every file there belongs to a demo of the list.
#[test]
fn every_demo_has_its_files_and_every_file_a_demo() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/demos");
    for d in DEMOS {
        for ext in ["rfml", "css"] {
            assert!(dir.join(format!("{}.{ext}", d.id)).is_file(), "{}: apps/showcase/assets/demos/{}.{ext} is missing", d.id, d.id);
        }
        assert!(showcase::demos::GROUPS.iter().any(|(g, _)| *g == d.group()), "{}: the group {} is not in GROUPS", d.id, d.group());
    }
    for group in std::fs::read_dir(&dir).unwrap() {
        let group = group.unwrap().path();
        for file in std::fs::read_dir(&group).unwrap() {
            let path = file.unwrap().path();
            let id = format!("{}/{}", group.file_name().unwrap().to_string_lossy(), path.file_stem().unwrap().to_string_lossy());
            assert!(showcase::demos::find(&id).is_some(), "{}: no demo in src/demos.rs uses this file", path.display());
        }
    }
}

/// The demos of widgets at rest and of the app's parts (forms, keys,
/// languages, the sandbox ...), which every skin must show.
fn skinned_demos() -> impl Iterator<Item = (usize, &'static showcase::demos::Demo)> {
    DEMOS.iter().enumerate().filter(|(_, d)| matches!(d.group(), "widgets" | "skinning" | "input" | "app") || matches!(d.id, "text/languages" | "modern/top-layer" | "pictures/icons"))
}

/// Every skin (and `platform`), dark and light: every widget demo and
/// every demo of the app's parts opens without problems or warnings.
#[test]
fn every_skin_opens_every_widget_demo() {
    let mut failures = Vec::new();
    let skins: Vec<&str> = Skin::ALL.iter().map(|s| s.name()).chain(["platform"]).collect();
    for skin in skins {
        for scheme in [Scheme::Dark, Scheme::Light] {
            let mut t = open_app_with(skin, scheme);
            for (i, d) in skinned_demos() {
                t.app.0.open(&mut t.ui, i);
                t.frame();
                t.advance(0.2);
                if t.app.0.is_gated() || !t.app.0.problems().is_empty() {
                    failures.push(format!("{skin} {scheme:?} {}: {:?}", d.id, t.app.0.problems()));
                }
                let warnings = t.ui.take_warnings();
                if !warnings.is_empty() {
                    failures.push(format!("{skin} {scheme:?} {}: {warnings:?}", d.id));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The skin and side switches restyle the whole app in place: the demo on
/// the stage is not built again, the editors keep their text, and the
/// switches show the choice. Prints the time of each switch (the new
/// sheet and the frame after it).
#[test]
fn a_skin_switch_restyles_without_building_again() {
    let mut t = open_app();
    open_demo(&mut t, "skinning/variables");
    t.advance(0.5);
    let copies = t.app.0.copies().unwrap();
    let css = t.app.0.css().to_string();
    let fg = |t: &TestApp<App>| t.ui.css_var(t.app.0.copies().unwrap(), "--rf-fg").map(str::to_string).unwrap_or_default();
    let mut seen = HashSet::new();
    seen.insert(fg(&t));
    let mut times = Vec::new();
    for (name, scheme) in [("harbor", Scheme::Dark), ("mono", Scheme::Dark), ("slate", Scheme::Light), ("platform", Scheme::Light), ("default", Scheme::Dark)] {
        let start = renderfi::time::Instant::now();
        assert!(t.app.0.set_skin(&mut t.ui, name, scheme));
        t.frame();
        times.push(format!("{name} {scheme:?}: {:.1} ms", start.elapsed().as_secs_f64() * 1e3));
        assert_eq!(t.app.0.copies(), Some(copies), "{name}: the stage was built again");
        assert_eq!(t.app.0.css(), css, "{name}: the CSS editor changed");
        assert_eq!(t.app.0.skin_choice(), name);
        seen.insert(fg(&t));
        assert!(t.ui.take_warnings().is_empty(), "{name}");
    }
    assert!(seen.len() >= 3, "the skins give the text other colours: {seen:?}");
    // the switch in the bar does the same
    t.click(text("Mono"));
    assert_eq!(t.app.0.skin, Skin::Mono);
    assert_eq!(t.app.0.copies(), Some(copies));
    t.click(text("Dark"));
    assert_eq!(t.app.0.scheme, Scheme::Light);
    println!("skin switches (sheet and one frame): {times:#?}");
}

/// The skin written from scratch is scoped to its card (`.retro`): the
/// list of its select is in the top layer near the select, so it takes
/// that skin (the cream `--rf-popup`, black text and lines, the mono font,
/// the pink accent on the chosen row), not the skin of the switch.
#[test]
fn the_custom_skin_styles_the_list_of_its_select() {
    use renderfi::Value;
    let mut t = open_app();
    open_demo(&mut t, "skinning/custom");
    t.click(css(".copy .retro select").first());
    t.advance(1.0); // (the list fades in)
    let popup = t.app.0.widgets.popup_node().expect("the list is open");
    assert!(t.ui.in_top_layer(popup));
    let retro = t.ui.select(".copy .retro").unwrap()[0];
    assert!(rf_widgets::tree::inside(&t.ui, popup, retro), "the list lies in the retro card");
    let look = |n, p: &str| t.ui.computed(n, p);
    const BLACK: Option<Value> = Some(Value::Color(0xFF11_1111));
    assert_eq!(look(popup, "background-color"), Some(Value::Color(0xFFFF_F6D6)), "the retro --rf-popup");
    assert_eq!(look(popup, "color"), BLACK);
    assert_eq!(look(popup, "border-color"), BLACK);
    assert_eq!(t.ui.layout(popup).unwrap().style.layout.border.left, 2.0, "the retro border");
    assert_eq!(look(popup, "font-family"), Some(Value::from("mono")));
    // the rows: the chosen one ("Solid") has the retro accent, both the mono font
    let rows = t.ui.context().node(popup).unwrap().children.clone();
    assert_eq!(rows.len(), 2);
    assert_eq!(look(rows[1], "background-color"), Some(Value::Color(0xFFFF_4F9A)), "the chosen row has the retro accent");
    assert_eq!(look(rows[1], "color"), BLACK, "the retro --rf-accent-fg");
    assert_eq!(look(rows[0], "color"), BLACK);
    for row in rows {
        let text = t.ui.context().node(row).unwrap().children[0];
        assert_eq!(look(text, "font-family"), Some(Value::from("mono")));
    }
    // the picture: cream inside the list, pink on the chosen row
    let (p, r) = (t.ui.screen_rect(popup).unwrap(), t.ui.screen_rect(rows_of(&t, popup)[1]).unwrap());
    let shot = t.screenshot();
    assert_eq!(shot.pixel((p.x + p.width - 6.0) as u32, (p.y + 6.0) as u32) & 0xFF_FFFF, 0xFF_F6D6, "the list is cream");
    assert_eq!(shot.pixel((r.x + r.width - 6.0) as u32, (r.y + 4.0) as u32) & 0xFF_FFFF, 0xFF_4F9A, "the chosen row is pink");
}

fn rows_of(t: &TestApp<App>, popup: renderfi::NodeId) -> Vec<renderfi::NodeId> {
    t.ui.context().node(popup).unwrap().children.clone()
}

/// Golden frames of a few widget demos in each skin (dark): the text of
/// the stage's nodes and a pixel hash.
#[test]
fn widget_golden_frames() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let golden = Golden::new(here.join("tests/golden"), here.join("../../out/golden/showcase"));
    for skin in Skin::ALL {
        let mut t = open_app_with(skin.name(), Scheme::Dark);
        for id in ["widgets/buttons", "widgets/checkbox", "widgets/select", "skinning/custom"] {
            open_demo(&mut t, id);
            t.advance(1.0);
            let mut dump = String::new();
            stage_text(&t.ui, t.app.0.copies().expect("the demo is on the stage"), 0, &mut dump);
            let shot = t.screenshot_of(&css("#stage"));
            golden.check(&format!("{}-{}", id.replace('/', "-"), skin.name())).text("txt", &dump).hash(&shot).finish();
        }
    }
}

/// Pictures of the widget demos in two skins, for people to look at
/// (out/showcase/widgets/*.png; never compared, never committed).
#[test]
fn widget_pictures() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = here.join("../../out/showcase/widgets");
    for (skin, scheme) in [("default", Scheme::Dark), ("harbor", Scheme::Light)] {
        let mut t = open_app_with(skin, scheme);
        for (i, d) in skinned_demos() {
            t.app.0.open(&mut t.ui, i);
            t.frame();
            t.advance(1.0);
            t.save_screenshot(&out.join(format!("{}-{skin}.png", d.id.replace('/', "-"))));
        }
    }
}

/// Pictures of the node graph demo in every skin and side: at rest, with
/// the pointer on a control, and with the focus on one; in the default
/// skin also zoomed with the wheel, with the zoom buttons, out to the
/// smallest zoom (zoom out is disabled there) and locked. For people to
/// look at (out/showcase/nodegraph/*.png; never compared, never committed).
#[test]
fn node_graph_pictures() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = here.join("../../out/showcase/nodegraph");
    let skins: Vec<&str> = Skin::ALL.iter().map(|s| s.name()).chain(["platform"]).collect();
    for skin in skins {
        for scheme in [Scheme::Dark, Scheme::Light] {
            let mut t = open_app_with(skin, scheme);
            // (tall enough that the whole graph is in the window)
            t.set_size(showcase::SIZE.0, showcase::SIZE.1 + 200.0);
            open_demo(&mut t, "widgets/node-graph");
            t.advance(1.0);
            let name = format!("{skin}-{scheme:?}").to_lowercase();
            let shot = |t: &mut TestApp<App>, what: &str| {
                let s = t.screenshot_of(&css("node-graph"));
                let _ = std::fs::create_dir_all(&out);
                s.save(&out.join(format!("{name}{what}.png"))).expect("the picture is saved");
            };
            let control = |n: usize| css(".graph-control").nth(n);
            // (a zoom glides for a short time; the animated wire never ends,
            // so no settle. A widget gets its next frame once a frame was
            // shown: each step is drawn, as in a window)
            let glide = |t: &mut TestApp<App>| {
                for _ in 0..30 {
                    t.advance(1.0 / 60.0);
                    t.ui.display_list();
                }
            };
            shot(&mut t, "");
            t.hover(control(1));
            t.advance(1.0);
            shot(&mut t, "-hover");
            // the focus on a control: its ring shows
            t.click(css("node-graph").offset(400.0, 300.0));
            t.focus(&control(2));
            t.advance(0.1);
            shot(&mut t, "-focus");
            if skin == "default" {
                let r = t.rect(&css("node-graph"));
                t.wheel(css("node-graph").offset(r.width * 0.3, r.height * 0.5), 0.0, -240.0);
                glide(&mut t);
                shot(&mut t, "-wheel");
                t.click(control(0));
                t.click(control(0));
                glide(&mut t);
                shot(&mut t, "-zoom-in");
                for _ in 0..40 {
                    t.click(control(1));
                }
                glide(&mut t);
                shot(&mut t, "-zoom-out");
                t.click(control(2));
                t.click(control(3));
                glide(&mut t);
                shot(&mut t, "-locked");
            }
        }
    }
}

/// The brightest green channel of `s` in the box x0..x1, y0..y1 (screen pixels).
fn brightest(s: &renderfi::Surface, x0: f32, x1: f32, y0: f32, y1: f32) -> u32 {
    let (x0, x1, y0, y1) = (x0.max(0.0) as u32, x1 as u32, y0.max(0.0) as u32, y1 as u32);
    (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| (s.pixel(x, y) >> 8) & 0xFF).max().unwrap_or(0)
}

/// The mask demo: the list keeps its own size (the showcase's own rules
/// do not reach into the stage), so its last lines fade out with the
/// mask; and the title is as wide as its text, so the shine sweeps over
/// the text. The demo once did neither: the showcase's `.list` rule made
/// the list grow (its lines all sat in the opaque part of the mask), and
/// the title was as wide as the stage (the shine was mostly past the text).
#[test]
fn the_mask_demo_fades_the_list_and_sweeps_the_shine() {
    let mut t = open_app();
    open_demo(&mut t, "effects/mask");
    let list = t.rect(&css(".copy .list"));
    assert_eq!((list.width, list.height), (300.0, 180.0), "the list has the size of the demo's CSS");
    let lines = t.ui.select(".copy .line").unwrap();
    let (first, last) = (t.ui.screen_rect(lines[0]).unwrap(), t.ui.screen_rect(lines[5]).unwrap());
    let start = t.now();
    let mut shines = Vec::new();
    // the mask is twice as wide as the title, and its middle moves by two
    // widths in 2 s: at these times it is at a quarter, a half and three
    // quarters of the title
    for at in [0.25, 0.5, 0.75] {
        let now = t.now();
        t.advance(start + at - now);
        let shot = t.screenshot();
        let top = brightest(&shot, first.x, first.x + first.width, first.y, first.y + first.height);
        let bottom = brightest(&shot, last.x, last.x + last.width, last.y, last.y + last.height);
        assert!(bottom * 2 < top, "the last line fades out: {bottom} of {top}");
        let title = t.rect(&css(".copy .shine"));
        let step = title.width / 8.0;
        let columns: Vec<u32> = (0..8).map(|i| brightest(&shot, title.x + step * i as f32, title.x + step * (i + 1) as f32, title.y, title.y + title.height)).collect();
        let best = columns.iter().enumerate().max_by_key(|(_, v)| **v).unwrap().0;
        assert!(best.abs_diff((at * 8.0) as usize) <= 1, "at {at} s the shine is at column {best}: {columns:?}");
        shines.push(best);
    }
    assert!(shines.windows(2).all(|w| w[0] < w[1]), "the shine moves to the right: {shines:?}");
}

/// What a frame of the parallax demo (a 3D scene with blurred planes, a
/// blend mode and a vignette) costs on Vulkan at 1280x800: at rest (it
/// animates), while the stage scrolls under the wheel, while the pointer
/// moves over the hover zones, both, and while the app replaces a drawing
/// that the scene does not show in every frame. CPU: update (with the app's
/// widgets) and the display list. GPU: the build, the recording, the submit
/// and the wait for the GPU. Then the layers drawn and reused, the effect
/// passes and the pixels drawn. Skipped without Vulkan.
/// `cargo test --release -p showcase parallax_scroll_costs -- --ignored --nocapture`
#[test]
#[ignore]
fn parallax_scroll_costs() {
    use renderfi::time::Instant;
    let Ok(mut gpu) = rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()) else {
        eprintln!("SKIPPED: no Vulkan device");
        return;
    };
    // `BENCH_SIZE=1270x1394`: another size
    let (w, h) = std::env::var("BENCH_SIZE").ok().and_then(|v| v.split_once('x').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))).unwrap_or((1280.0, 800.0));
    let mut t = open_app();
    t.set_size(w, h);
    open_demo(&mut t, "scrolling/parallax");
    t.set_step(1.0 / 120.0);
    let us = |t0: Instant| t0.elapsed().as_secs_f64() * 1e6;
    let frame = |t: &mut TestApp<App>, gpu: &mut rf_vulkan::VulkanRenderer| -> [f64; 6] {
        let t0 = Instant::now();
        t.tick();
        let update = us(t0);
        let t1 = Instant::now();
        let (list, fonts) = t.ui.prepare_frame(w, h);
        let list_us = us(t1);
        gpu.draw_offscreen(list, fonts, w as u32, h as u32, 1.0, 0xFF00_0000, false).expect("Vulkan draws");
        let s = gpu.stats();
        [update, list_us, s.build.micros as f64, s.record_micros as f64, s.submit_micros as f64, s.gpu_micros.saturating_sub(s.submit_micros) as f64]
    };
    for _ in 0..30 {
        frame(&mut t, &mut gpu);
    }
    let stage = t.rect(&css("#stage"));
    let view = t.rect(&css(".s-parallax .view"));
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    // `live`: the app replaces a drawing in every frame (a live chart, a
    // video frame). No node of this scene shows it.
    let run = |t: &mut TestApp<App>, gpu: &mut rf_vulkan::VulkanRenderer, name: &str, scroll: bool, hover: bool, live: bool| {
        let mut parts: [Vec<f64>; 7] = Default::default();
        let (mut drawn, mut reused, mut passes, mut texels, mut pixels) = (0, 0, 0, 0u64, 0u64);
        let n = 120;
        let stage_node = t.ui.find("stage").expect("the stage");
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for i in 0..n {
            let t0 = Instant::now();
            if hover {
                let k = (i % 40) as f32 / 40.0;
                t.move_to((view.x + 20.0 + k * (view.width - 40.0), view.y + 20.0 + k * (view.height - 40.0)));
            }
            if scroll && i % 4 == 0 {
                // a mouse wheel: a notch each 4 frames, and the view
                // glides; down for 5 notches, up for 5 (it stays in range)
                let dy = if (i / 20) % 2 == 0 { 50.0 } else { -50.0 };
                let (x, y) = if hover { t.ui.pointer().unwrap_or_default() } else { (stage.x + stage.width * 0.5, stage.y + stage.height * 0.5) };
                t.ui.input(Input::PointerMove { x, y });
                t.ui.input(Input::Scroll { dx: 0.0, dy, source: renderfi::ScrollSource::Wheel });
            }
            if live {
                let mut d = renderfi::canvas::Drawing::new();
                d.move_to(0.0, 0.0).line_to(40.0, (i % 30) as f32).stroke(0xFF88_CCFF, 1.0);
                t.ui.set_drawing("bench-live", &d);
            }
            let input = us(t0);
            let p = frame(t, gpu);
            let y = t.ui.scroll_offset(stage_node).1;
            (lo, hi) = (lo.min(y), hi.max(y));
            parts[0].push(input + p[0]);
            for k in 1..6 {
                parts[k].push(p[k]);
            }
            parts[6].push(p[2] + p[3] + p[4] + p[5]);
            let s = gpu.stats();
            drawn += s.build.layers_drawn;
            reused += s.build.layers_reused;
            passes += s.build.effect_passes;
            texels += s.build.effect_texels;
            pixels += s.drawn_pixels;
        }
        let [update, list, build, record, submit, wait, all] = parts.map(median);
        let s = gpu.stats();
        let per = |v: f64| v / n as f64;
        eprintln!(
            "parallax {name:>12} (scroll {lo:.0}..{hi:.0}): CPU update {update:.0} us, display list {list:.0} us | GPU build {build:.0}, record {record:.0}, submit {submit:.0}, wait {wait:.0} us (all {all:.0}) | a frame: {:.1} layers drawn, {:.1} reused, {:.1} effect passes ({:.2} Mtexels), {:.2} Mpixels drawn | last: {} kept, {} steps, {} draws, {} instances ({} kept), atlas {} B",
            per(drawn as f64),
            per(reused as f64),
            per(passes as f64),
            per(texels as f64) / 1e6,
            per(pixels as f64) / 1e6,
            s.build.layers_kept,
            s.build.steps,
            s.draws_recorded,
            s.build.instances,
            s.build.kept_instances,
            s.atlas_bytes,
        );
    };
    run(&mut t, &mut gpu, "rest", false, false, false);
    run(&mut t, &mut gpu, "scroll", true, false, false);
    run(&mut t, &mut gpu, "hover", false, true, false);
    run(&mut t, &mut gpu, "scroll+hover", true, true, false);
    run(&mut t, &mut gpu, "live drawing", false, false, true);
}

/// What a frame costs on the CPU (update, the widgets and the display
/// list) while a demo animates, for a few demos.
/// `cargo test --release -p showcase frame_costs -- --ignored --nocapture`
#[test]
#[ignore]
fn frame_costs() {
    use renderfi::time::Instant;
    let mut t = open_app();
    for id in ["keyframes/spinner", "scrolling/parallax", "widgets/tree-view", "widgets/time-ruler", "widgets/tabs", "widgets/code-editor"] {
        open_demo(&mut t, id);
        for _ in 0..10 {
            t.tick();
        }
        let mut v: Vec<f64> = (0..200)
            .map(|_| {
                let t0 = Instant::now();
                t.tick();
                t.ui.display_list();
                t0.elapsed().as_secs_f64() * 1e6
            })
            .collect();
        v.sort_by(f64::total_cmp);
        eprintln!("showcase {id}: {:.1} us per frame", v[v.len() / 2]);
    }
}

/// The tree demo: its three columns show with their cells under them, a
/// click on Name sorts one way and then the other at every click, and
/// Size sorts by the number of bytes, not by the text "12 kB".
/// The signals demo: a handler writes a signal, an input and a checkbox
/// write theirs (two-way), and the texts, the classes and the show
/// element follow. Only "Add" and "Remove" are actions of the app.
#[test]
fn the_state_demo_follows_its_signals() {
    let mut t = open_app();
    open_demo(&mut t, "app/state");
    let shown = |t: &TestApp<App>, sel: &str| -> Vec<String> {
        t.ui.select(sel).unwrap().iter().map(|&n| t.ui.get(n, "text").unwrap().as_str().unwrap_or("").to_string()).collect()
    };
    assert_eq!(shown(&t, ".a-state .big"), ["0"]);
    // the counter: no action reaches the app
    let plus = t.ui.select(".a-state .try").unwrap()[0];
    for _ in 0..3 {
        t.click(rf_testkit::node(plus));
    }
    t.frame();
    assert_eq!(shown(&t, ".a-state .big"), ["3"]);
    assert_eq!(t.ui.data("demo.count"), Some(&renderfi::Value::Int(3)));
    // the list: one of three tasks is done
    assert_eq!(shown(&t, ".a-state .todos > text.muted"), ["1 of 3 done"]);
    assert_eq!(t.ui.select(".a-state .todo.done").unwrap().len(), 1);
    // a checkbox writes the row's signal; the count and the class follow
    let boxes = t.ui.select(".a-state .todo checkbox").unwrap();
    t.click(rf_testkit::node(boxes[1]));
    t.click(rf_testkit::node(boxes[2]));
    t.frame();
    assert_eq!(shown(&t, ".a-state .todos > text.muted"), ["3 of 3 done"]);
    assert_eq!(t.ui.select(".a-state .todo.done").unwrap().len(), 3);
    assert_eq!(shown(&t, ".a-state .ok"), ["All done."], "the show element built its text");
    // typing writes the draft; "Add" is the app's action
    let draft = t.ui.select(".a-state .todos input").unwrap()[0];
    t.click(rf_testkit::node(draft));
    t.type_text("Ship it");
    t.frame();
    assert_eq!(t.ui.data("demo.draft").and_then(|v| v.as_str()), Some("Ship it"));
    t.click(text("Add"));
    t.frame();
    assert_eq!(shown(&t, ".a-state .todos > text.muted"), ["3 of 4 done"]);
    assert!(t.ui.select(".a-state .ok").unwrap().is_empty(), "not all are done: the show element removed its text");
    assert_eq!(shown(&t, ".a-state .todo .title").last().map(String::as_str), Some("Ship it"));
    assert_eq!(t.ui.get(draft, "text").unwrap().as_str(), Some(""), "the app cleared the draft signal, and the field followed");
    // the state of the component: closed, then open
    let head = t.ui.select(".a-state .more-head").unwrap()[0];
    assert_eq!(shown(&t, ".a-state .more-head .mark"), ["▸"]);
    t.click(rf_testkit::node(head));
    t.frame();
    assert_eq!(shown(&t, ".a-state .more-head .mark"), ["▾"]);
    assert_eq!(t.ui.take_warnings(), Vec::<String>::new());
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    t.advance(1.0); // (the check marks finish their transition)
    t.save_screenshot(&here.join("../../out/showcase/app-state.png"));
}

#[test]
fn the_tree_demo_shows_its_columns_and_sorts() {
    let mut t = open_app();
    open_demo(&mut t, "layout/tree");
    t.advance(0.5);
    let tree = t.ui.select(".l-tree tree-view").unwrap()[0];
    let cols = t.ui.select(".l-tree tree-column").unwrap();
    assert_eq!(cols.len(), 3);
    let view = t.ui.screen_rect(tree).unwrap();
    let check_columns = |t: &TestApp<App>| {
        let rects: Vec<_> = cols.iter().map(|&c| t.ui.screen_rect(c).unwrap()).collect();
        for r in &rects {
            assert!(r.width > 20.0 && r.x >= view.x && r.x + r.width <= view.x + view.width + 0.5, "{r:?} in {view:?}");
        }
        let w = &t.app.0.widgets;
        let rows: Vec<_> = w.tree_visible(tree).into_iter().filter_map(|i| w.tree_row(tree, i)).collect();
        assert!(rows.len() > 5);
        for row in rows {
            let cells = t.ui.context().node(row).unwrap().children.clone();
            assert_eq!(cells.len(), 3);
            for (cell, col) in cells.iter().zip(&rects) {
                let c = t.ui.screen_rect(*cell).unwrap();
                assert!((c.x - col.x).abs() < 0.5 && (c.width - col.width).abs() < 0.5, "cell {c:?} under {col:?}");
            }
        }
    };
    check_columns(&t);
    // the files of src, in the order of the model
    let src_files = |t: &TestApp<App>| {
        let m = t.app.0.widgets.tree_model(tree).unwrap();
        let src = m.preorder().into_iter().find(|&i| m.item(i).label == "src").unwrap();
        m.item(src).children().iter().map(|&i| m.item(i).label.clone()).filter(|l| l.ends_with(".rs")).collect::<Vec<_>>()
    };
    let center = |t: &TestApp<App>, k: usize| {
        let r = t.ui.screen_rect(cols[k]).unwrap();
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    };
    for k in 0..4 {
        let at = center(&t, 0);
        t.click(at);
        t.advance(0.1);
        let want = if k % 2 == 0 { ["lib.rs", "main.rs", "tree_view.rs"] } else { ["tree_view.rs", "main.rs", "lib.rs"] };
        assert_eq!(src_files(&t), want, "click {k} on Name");
        check_columns(&t);
    }
    // Size: 12 kB, 48 kB, 96 kB up; down the other way
    let at = center(&t, 2);
    t.click(at);
    t.advance(0.1);
    assert_eq!(src_files(&t), ["main.rs", "lib.rs", "tree_view.rs"]);
    t.click(at);
    t.advance(0.1);
    assert_eq!(src_files(&t), ["tree_view.rs", "lib.rs", "main.rs"]);
    check_columns(&t);
}

// ---- 3D demos, frame by frame, on every renderer ---------------------------------

/// Draws every frame of a demo three ways and compares them: the CPU
/// renderer on an empty surface, the CPU renderer on a surface it keeps
/// (it draws only what changed) and Vulkan (it keeps its textures from
/// frame to frame). Without a Vulkan device that part is left out.
struct Renderers {
    size: (u32, u32),
    /// The CPU renderer that draws in steps, and the surface that keeps
    /// its last frame.
    steps: rf_render::FatmapRenderer,
    kept: renderfi::Surface,
    gpu: Option<rf_vulkan::VulkanRenderer>,
    /// The largest part of a frame (0 to 1) where Vulkan and the CPU differ a lot.
    worst: f64,
    /// Frames with a plane drawn in parts (planes that cross).
    in_parts: usize,
    frames: usize,
}

impl Renderers {
    fn new(t: &mut TestApp<App>) -> Renderers {
        let size = (showcase::SIZE.0 as u32, showcase::SIZE.1 as u32);
        let mut steps = rf_render::FatmapRenderer::new(0);
        let mut kept = renderfi::Surface::new(size.0, size.1);
        let (list, fonts) = t.ui.prepare_frame(size.0 as f32, size.1 as f32);
        steps.render(list, fonts, &mut kept, 1.0, 0xFF00_0000);
        let gpu = match rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()) {
            Ok(gpu) => Some(gpu),
            Err(e) => {
                eprintln!("SKIPPED: no Vulkan device ({e})");
                None
            }
        };
        Renderers { size, steps, kept, gpu, worst: 0.0, in_parts: 0, frames: 0 }
    }

    /// Draw the frame the UI shows now. `marks`: pixels that must have the
    /// colour (0xRRGGBB) in every picture. Returns the CPU's picture.
    #[track_caller]
    fn frame(&mut self, t: &mut TestApp<App>, what: &str, marks: &[((u32, u32), u32)]) -> renderfi::Surface {
        let (w, h) = self.size;
        // (one list for all three: a widget moves on with every list that is made)
        let (list, fonts) = t.ui.prepare_frame(w as f32, h as f32);
        self.steps.render_changes(list, fonts, &mut self.kept, 1.0, 0xFF00_0000);
        fn parts(cmds: &[rf_render::Cmd]) -> usize {
            cmds.iter().map(|c| matches!(c, rf_render::Cmd::PushTransform3d { cut: Some(_), .. }) as usize + if let rf_render::Cmd::List { list, .. } = c { parts(&list.cmds) } else { 0 }).sum()
        }
        self.in_parts += (parts(&list.cmds) > 0) as usize;
        self.frames += 1;
        let mut whole = renderfi::Surface::new(w, h);
        rf_render::FatmapRenderer::new(0).render(list, fonts, &mut whole, 1.0, 0xFF00_0000);
        let gpu = self.gpu.as_mut().map(|gpu| gpu.render_to_surface(list, fonts, w, h, 1.0, 0xFF00_0000).expect("Vulkan renders"));
        let channel = |p: u32, q: u32, shift: u32| ((p >> shift) & 0xFF).abs_diff((q >> shift) & 0xFF);
        let far = |p: u32, q: u32, by: u32| (0..3).any(|c| channel(p, q, c * 8) > by);
        // drawn in steps: the very same pixels
        let differ = whole.rows().zip(self.kept.rows()).flat_map(|(a, b)| a.iter().zip(b)).filter(|(p, q)| p != q).count();
        assert_eq!(differ, 0, "{what}: the frame drawn in steps differs from the frame drawn whole in {differ} pixels");
        for (name, picture) in [("CPU", Some(&whole)), ("Vulkan", gpu.as_ref())] {
            let Some(picture) = picture else { continue };
            for &((x, y), color) in marks {
                assert!(!far(picture.pixel(x, y), color, 10), "{what}, {name}: pixel {x} {y} is {:06x}, not {color:06x}", picture.pixel(x, y) & 0xFF_FFFF);
            }
        }
        if let Some(gpu) = &gpu {
            let off = whole.rows().zip(gpu.rows()).flat_map(|(a, b)| a.iter().zip(b)).filter(|(p, q)| far(**p, **q, 64)).count();
            let part = off as f64 / (w * h) as f64;
            self.worst = self.worst.max(part);
            assert!(part < GPU_FAR, "{what}: Vulkan differs a lot from the CPU in {off} pixels");
        }
        whole
    }
}

/// The largest part of a frame where Vulkan may differ a lot from the CPU:
/// edges and text inside 3D transforms. One slide of the cover flow is 2 %
/// of the window.
const GPU_FAR: f64 = 0.006;

/// The arrows, the dots and the lit blob of the cover flow were not drawn
/// in the frames where two slides cross (the slides are then drawn in
/// parts, and what the carousel paints after its 3D space was dropped).
/// Here the arrows and the row of dots get a colour of their own, and
/// every frame of an animated page change and of a drag must show it.
#[test]
fn the_cover_flow_shows_its_arrows_and_dots_in_every_frame() {
    let mut t = open_app();
    open_demo(&mut t, "effects/coverflow");
    let (pink, cyan) = (0xFF_00FF, 0x00_FFFF);
    let mut marks = Vec::new();
    for (selector, color, count) in [(".copy carousel-arrow", pink, 2), (".copy carousel-dots", cyan, 1)] {
        let nodes = t.ui.select(selector).unwrap();
        assert_eq!(nodes.len(), count, "{selector}");
        for node in nodes {
            t.ui.set_style(node, &format!("background-color: #{color:06x}")).unwrap();
            t.frame();
            let r = t.ui.screen_rect(node).unwrap();
            // at the left edge, half way down: beside the arrow and the dots
            marks.push((((r.x + 3.0) as u32, (r.y + r.height / 2.0) as u32), color));
        }
    }
    let mut r = Renderers::new(&mut t);
    r.frame(&mut t, "at rest", &marks);
    // the demo goes to the next slide by itself every 1.5 s: two page changes
    for i in 0..240 {
        t.advance(1.0 / 60.0);
        r.frame(&mut t, &format!("autoplay, frame {i}"), &marks);
    }
    // (a page change is fast: the slides cross in a frame or two of it)
    assert!(r.in_parts >= 2, "slides cross on the way: {} frames with parts", r.in_parts);
    // a drag across a slide and a half, 3 pixels at a time
    let c = t.rect(&css(".copy carousel"));
    let (x, y) = (c.x + c.width / 2.0 + 60.0, c.y + c.height / 2.0);
    let before = r.in_parts;
    t.send(Input::PointerMove { x, y });
    t.send(Input::PointerDown { x, y, button: renderfi::PointerButton::Primary, mods: renderfi::Modifiers::default() });
    for i in 1..=80 {
        t.send(Input::PointerMove { x: x - 3.0 * i as f32, y });
        t.advance(1.0 / 120.0);
        r.frame(&mut t, &format!("drag, step {i}"), &marks);
    }
    t.send(Input::PointerUp { x: x - 240.0, y, button: renderfi::PointerButton::Primary });
    for i in 0..60 {
        t.advance(1.0 / 60.0);
        r.frame(&mut t, &format!("after the drag, frame {i}"), &marks);
    }
    assert!(r.in_parts > before, "slides cross in the drag");
    eprintln!("coverflow: {} frames, {} with parts, Vulkan far from the CPU in at most {:.4} of a frame", r.frames, r.in_parts, r.worst);
}

/// The cube and the card that flips: every frame is the same drawn whole
/// and drawn in steps, and Vulkan shows what the CPU shows.
#[test]
fn the_cube_and_the_flip_card_are_the_same_on_every_renderer() {
    for id in ["effects/cube", "effects/flip"] {
        let mut t = open_app();
        open_demo(&mut t, id);
        let mut r = Renderers::new(&mut t);
        let first = r.frame(&mut t, id, &[]).hash();
        let mut pictures = HashSet::from([first]);
        if let Some(button) = try_node(&t) {
            t.click(rf_testkit::node(button));
        }
        for i in 0..150 {
            t.advance(1.0 / 60.0);
            pictures.insert(r.frame(&mut t, &format!("{id}, frame {i}"), &[]).hash());
        }
        assert!(pictures.len() > 20, "{id} moves: {} pictures", pictures.len());
        eprintln!("{id}: {} frames, {} with parts, Vulkan far from the CPU in at most {:.4} of a frame", r.frames, r.in_parts, r.worst);
    }
}

/// (left edge, width) of a node on the screen.
fn span_of(t: &TestApp<App>, node: NodeId) -> (f32, f32) {
    let r = t.ui.layout(node).expect("laid out").rect;
    (r.x, r.width)
}

/// A demo that opens shows the thumb of a segmented control and the
/// indicator of tabs on the chosen item in its first frame: they do not
/// start at the left edge and slide there.
#[test]
fn a_demo_opens_with_its_indicators_in_place() {
    use rf_widgets::tree::children;
    let mut t = open_app();
    // "Theme variables": a segmented control with its second segment chosen
    open_demo(&mut t, "skinning/variables");
    let seg = t.ui.select(".copy segmented").unwrap()[0];
    let thumb = children(&t.ui, seg)[0];
    let chosen = t.ui.select(".copy segment").unwrap().into_iter().find(|&s| t.ui.get(s, "checked") == Ok(renderfi::Value::Bool(true))).expect("a chosen segment");
    assert_ne!(Some(&chosen), t.ui.select(".copy segment").unwrap().first(), "the demo chooses a segment that is not the first");
    assert_eq!(span_of(&t, thumb), span_of(&t, chosen), "the thumb is on the chosen segment in the first frame");
    // a later choice glides
    let first = t.ui.select(".copy segment").unwrap()[0];
    t.click(rf_testkit::node(first));
    t.advance(0.06);
    let x = span_of(&t, thumb).0;
    assert!(x > span_of(&t, first).0 && x < span_of(&t, chosen).0, "on its way: {x}");
    t.advance(0.5);
    assert_eq!(span_of(&t, thumb), span_of(&t, first));
    // open it again (the stage is built again): in place at once
    open_demo(&mut t, "widgets/radio");
    open_demo(&mut t, "skinning/variables");
    let seg = t.ui.select(".copy segmented").unwrap()[0];
    let chosen = t.ui.select(".copy segment").unwrap().into_iter().find(|&s| t.ui.get(s, "checked") == Ok(renderfi::Value::Bool(true))).unwrap();
    assert_eq!(span_of(&t, children(&t.ui, seg)[0]), span_of(&t, chosen), "opened again");
    // every segmented control and every tab strip of the widget demos
    for id in ["widgets/radio", "widgets/tabs", "skinning/custom", "effects/morph"] {
        open_demo(&mut t, id);
        for seg in t.ui.select(".copy segmented").unwrap() {
            let chosen = children(&t.ui, seg).iter().copied().find(|&s| t.ui.get(s, "checked") == Ok(renderfi::Value::Bool(true)));
            if let (Some(chosen), true) = (chosen, t.ui.layout(seg).is_some()) {
                assert_eq!(span_of(&t, children(&t.ui, seg)[0]), span_of(&t, chosen), "{id}: a thumb");
            }
        }
        for tabs in t.ui.select(".copy tabs").unwrap() {
            if t.ui.layout(tabs).is_none() {
                continue;
            }
            let strip = children(&t.ui, tabs)[0];
            let list = children(&t.ui, strip)[1];
            let kids = children(&t.ui, list).to_vec();
            let (ind, buttons) = kids.split_last().unwrap();
            let active = rf_widgets::tabs::active(&t.ui, tabs).min(buttons.len().saturating_sub(1));
            if let Some(&button) = buttons.get(active) {
                assert_eq!(span_of(&t, *ind), span_of(&t, button), "{id}: a tab indicator");
            }
        }
    }
}

/// The carousel demo: the slides of the autoplay carousel glide with the
/// time its CSS gives (900 ms), and the last one has `pause-on-hover`
/// off and its own time.
#[test]
fn the_carousel_demo_shows_the_css_glide_and_pause_on_hover() {
    use rf_widgets::carousel;
    let mut t = open_app();
    open_demo(&mut t, "widgets/carousel");
    let calm = t.ui.select(".copy carousel.calm").unwrap()[0];
    let quick = t.ui.select(".copy carousel.quick").unwrap()[0];
    assert_eq!(t.ui.get(quick, "pause-on-hover"), Ok(renderfi::Value::Bool(false)));
    let frames = |t: &mut TestApp<App>, seconds: f64| {
        for _ in 0..(seconds * 60.0).round() as usize {
            t.ui.display_list();
            t.advance(1.0 / 60.0);
        }
    };
    frames(&mut t, 1.5 + 0.45);
    let (pos, moving) = carousel::position(&mut t.ui, calm).unwrap();
    assert!(moving && pos > 0.3 && pos < 0.7, "half of the 900 ms glide after 450 ms: {pos}");
    frames(&mut t, 0.6);
    assert_eq!(carousel::position(&mut t.ui, calm), Some((1.0, false)));
    // the other one: every 2.5 s, 500 ms at an even speed
    frames(&mut t, 0.2);
    let (pos, moving) = carousel::position(&mut t.ui, quick).unwrap();
    assert!(moving && pos > 0.3 && pos < 0.7, "half of the 500 ms glide after 250 ms: {pos}");
    frames(&mut t, 0.5);
    assert_eq!(carousel::index(&mut t.ui, quick), Some(1));
}

/// The morph demo: every example has two shapes, a press goes from one to
/// the other in steps (a morph, not a jump), and with reduced motion the
/// change is there at once. Saves pictures of both states for people to
/// look at (out/showcase; never compared, never committed).
#[test]
fn the_morph_demo_morphs_each_example() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = here.join("../../out/showcase");
    let mut t = open_app();
    open_demo(&mut t, "effects/morph");
    assert!(!t.app.0.is_gated(), "the morph demo runs in this build: {:?}", t.app.0.problems());
    t.advance(0.5);
    t.save_screenshot(&out.join("effects-morph-closed.png"));
    // (what to press, what changes its width, about how wide it is closed and open)
    let cases = [(".copy .follow", ".copy .follow", 132.0, 116.0), (".copy .card", ".copy .card", 150.0, 250.0), (".copy .dots", ".copy .menu", 36.0, 190.0), (".copy .glass", ".copy .search", 38.0, 200.0)];
    let mut at_rest = Vec::new();
    for (press, shape, closed, open) in cases {
        // (from the layout: the last cells are below the fold of the stage)
        let width = |t: &TestApp<App>| t.ui.layout(t.ui.select(shape).unwrap()[0]).unwrap().rect.width;
        let start = width(&t);
        assert!((start - closed).abs() <= 2.0, "{shape} at rest: {start}");
        at_rest.push(start);
        t.click(css(press));
        t.advance(0.1);
        let mid = width(&t);
        t.advance(0.8);
        let end = width(&t);
        assert!((end - open).abs() <= 2.0, "{shape} open: {end}");
        assert!((mid - start).abs() > 0.5 && (mid - end).abs() > 0.5, "{shape}: between the two shapes after 100 ms: {start} {mid} {end}");
    }
    // the icons: the bars of the menu icon turn, the middle one goes away
    t.click(css(".copy .burger"));
    t.click(css(".copy .play"));
    t.click(css(".copy .plus"));
    t.advance(0.8);
    let bar = t.ui.select(".copy .b2").unwrap()[0];
    assert_eq!(t.ui.layout(bar).unwrap().style.paint.opacity, 0.0, "the middle bar of the cross");
    // the tab indicator slides to the tab that is pressed and takes its width
    let thumb = t.ui.select(".copy .mtabs segmented-thumb").unwrap()[0];
    let before = span_of(&t, thumb);
    t.click(text("Notes").within(css(".copy .mtabs")));
    t.advance(0.1);
    let mid = span_of(&t, thumb);
    t.advance(0.6);
    let after = span_of(&t, thumb);
    let notes = t.ui.select(".copy .mtabs segment").unwrap()[2];
    assert_eq!(after, span_of(&t, notes), "the indicator is under the pressed tab");
    assert!(mid.0 > before.0 && mid.0 < after.0, "it slides: {before:?} {mid:?} {after:?}");
    t.save_screenshot(&out.join("effects-morph-open.png"));
    assert!(t.app.0.problems().is_empty(), "{:?}", t.app.0.problems());
    assert_eq!(t.ui.take_warnings(), Vec::<String>::new());

    // reduced motion: a press changes the shape at once
    t.click(rf_testkit::id("reduced"));
    t.frame();
    assert!(t.ui.reduced_motion());
    for ((press, shape, ..), closed) in cases.into_iter().zip(at_rest) {
        t.click(css(press));
        t.frame();
        assert_eq!(t.ui.layout(t.ui.select(shape).unwrap()[0]).unwrap().rect.width, closed, "{shape}: closed at once with reduced motion");
    }
    let a = stage_hash(&mut t);
    t.advance(0.5);
    assert_eq!(stage_hash(&mut t), a, "nothing moves by itself with reduced motion");
}

/// The chain demo: a tab picks a film, the film ends in its resting state,
/// and "Play again" starts it from the beginning with the tab kept (the
/// `replay` action does not build the demo again).
#[test]
fn the_chain_demo_picks_a_film_and_plays_it_again() {
    let mut t = open_app();
    open_demo(&mut t, "keyframes/chain");
    t.click(text("An island grows"));
    // a point low in the island's box: black while the player is open,
    // the colours behind it while the clip-path makes it a pill
    let open = |t: &mut TestApp<App>| t.screenshot_of(&css("#stage .island")).pixel(200, 140) & 0x00FF_FFFF == 0;
    t.advance(0.2);
    assert!(!open(&mut t), "it starts as a pill");
    t.advance(1.8);
    assert!(open(&mut t), "the pill grows into the player");
    t.advance(4.0);
    assert!(!open(&mut t), "it folds back at the end");
    t.click(text("Play again"));
    t.advance(0.2);
    assert!(!open(&mut t), "the film starts again");
    t.advance(1.8);
    assert!(open(&mut t), "and plays to the open player");
    assert!(t.ui.has_class(on_stage(&t, ".tab.t2"), "on"), "the tab keeps its choice");
    let warnings = t.ui.take_warnings();
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// The first node of the stage that `selector` finds.
fn on_stage(t: &TestApp<App>, selector: &str) -> NodeId {
    t.ui.select(&format!("#stage {selector}")).ok().and_then(|v| v.first().copied()).unwrap_or_else(|| panic!("no {selector} on the stage"))
}

/// A property whose value is a word (an atom or a string).
fn word(t: &TestApp<App>, node: NodeId, prop: &str) -> String {
    match t.ui.get(node, prop).unwrap() {
        renderfi::Value::Atom(a) => t.ui.context().atom_name(a).unwrap_or_default().to_string(),
        v => v.as_str().unwrap_or_default().to_string(),
    }
}

/// What a text of the stage shows (in the language on show).
fn shown(t: &TestApp<App>, selector: &str) -> String {
    t.ui.shown_text(on_stage(t, selector))
}

/// Advance the test clock in small steps, with real time between them,
/// until the `.said` text of the stage has `part` (at most 3 seconds).
fn wait_for_said(t: &mut TestApp<App>, part: &str) -> String {
    for _ in 0..60 {
        if shown(t, ".said").contains(part) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        t.advance(0.05);
    }
    shown(t, ".said")
}

/// The demos of the app's parts do what their text says: the code behind
/// them (src/feature_demo.rs) answers their actions.
#[test]
fn the_demos_of_the_app_parts_work() {
    let mut t = open_app();

    // a form sent empty: its fields are user-invalid
    open_demo(&mut t, "input/forms");
    t.click(text("Sign up"));
    t.advance(0.3);
    let email = on_stage(&t, "#f-email");
    assert_eq!(word(&t, email, "validity"), "user-invalid");

    // the accessibility tree of the form, as text
    open_demo(&mut t, "app/accessibility");
    t.advance(0.3);
    let tree = shown(&t, ".a11y-out");
    for line in ["group \"Delivery\"", "slider \"Tip\" value=\"10\"", "checkbox", "button \"Read the tree again\""] {
        assert!(tree.contains(line), "{line} is not in the tree:\n{tree}");
    }

    // the sandbox: the action the policy does not list is dropped
    open_demo(&mut t, "app/sandbox");
    t.advance(0.3);
    assert!(shown(&t, ".said").contains("Loaded"), "{}", shown(&t, ".said"));
    let container = on_stage(&t, ".sandbox");
    let bad = t.ui.select_in(Some(container), ".bad", 1).unwrap()[0];
    t.click(rf_testkit::node(bad));
    t.advance(0.3);
    assert!(shown(&t, ".said").contains("did not get it"), "{}", shown(&t, ".said"));
    t.ui.take_warnings();

    // the store: a click on a task moves it to the done list
    open_demo(&mut t, "app/store");
    t.advance(0.3);
    let count = |t: &TestApp<App>, list: &str| t.ui.select(&format!("#stage {list} .task")).unwrap().len();
    assert_eq!((count(&t, ".todo"), count(&t, ".done")), (3, 0));
    t.click(rf_testkit::node(on_stage(&t, ".task")));
    t.click(text("Add a task"));
    t.advance(0.3);
    assert_eq!((count(&t, ".todo"), count(&t, ".done")), (3, 1));

    // the language switch, and back when the demo opens again
    open_demo(&mut t, "text/languages");
    t.click(text("Deutsch"));
    t.advance(0.3);
    assert_eq!(shown(&t, ".lang-card .title"), "Einstellungen");
    t.click(text("עברית"));
    t.advance(0.3);
    assert_eq!(word(&t, on_stage(&t, ".lang-card"), "dir"), "rtl");
    open_demo(&mut t, "text/languages");
    assert_eq!(shown(&t, ".lang-card .title"), "Settings");

    // the app's own widget sends its action
    open_demo(&mut t, "app/own-widget");
    t.click(rf_testkit::node(on_stage(&t, ".try")));
    t.advance(0.2);
    assert!(shown(&t, ".said").starts_with("rating.changed: the app got the value"), "{}", shown(&t, ".said"));

    // the render target is made
    open_demo(&mut t, "pictures/render-target");
    t.advance(0.5);
    assert_eq!(t.ui.target_size("live-view"), Some((240, 150)));

    // requests to the server in the program (it answers after 300 ms of real time)
    open_demo(&mut t, "app/net");
    t.click(text("GET api/planets"));
    assert_eq!(wait_for_said(&mut t, "items"), "GET api/planets: 200 OK, 5 items");
    assert_eq!(t.ui.select("#stage .planet").unwrap().len(), 5);
    t.click(text("GET api/moons (not there)"));
    assert!(wait_for_said(&mut t, "404").contains("404"), "{}", shown(&t, ".said"));
}

/// Press at `from`, move to `to` in `steps` moves of 10 ms each, release
/// at once: a fast drag, a throw.
fn throw(t: &mut TestApp<App>, from: (f32, f32), to: (f32, f32), steps: usize) {
    use renderfi::{Modifiers, PointerButton};
    t.send(Input::PointerMove { x: from.0, y: from.1 });
    t.send(Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods: Modifiers::default() });
    for i in 1..=steps {
        let k = i as f32 / steps as f32;
        t.ui.set_time(t.now() + 0.01);
        t.send(Input::PointerMove { x: from.0 + (to.0 - from.0) * k, y: from.1 + (to.1 - from.1) * k });
    }
    t.send(Input::PointerUp { x: to.0, y: to.1, button: PointerButton::Primary });
}

#[test]
fn the_swipe_demo_throws_cards_away_and_opens_rows() {
    let mut t = open_app();
    open_demo(&mut t, "input/swipe");
    let cards = t.ui.select(".copy .card").unwrap();
    let top = *cards.last().unwrap();
    let r = t.ui.screen_rect(top).unwrap();
    let mid = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    // a short, slow pull: the card comes back
    t.drag_steps(mid, (mid.0 + 40.0, mid.1), 4);
    t.advance(1.0);
    assert_eq!(t.ui.motion_value(top, renderfi::MotionChannel::TranslateX).0, 0.0);
    // a throw: it flies away and goes
    throw(&mut t, mid, (mid.0 + 120.0, mid.1), 4);
    t.advance(2.0);
    assert!(!t.ui.is_displayed(top), "the card is gone");
    // a row pulled to the left stays open and shows its buttons
    let front = t.ui.select(".copy .front").unwrap()[0];
    let r = t.ui.screen_rect(front).unwrap();
    let at = (r.x + r.width - 20.0, r.y + r.height / 2.0);
    t.drag_steps(at, (at.0 - 120.0, at.1), 6);
    t.advance(1.0);
    assert_eq!(t.ui.motion_value(front, renderfi::MotionChannel::TranslateX).0, -140.0);
    let said = t.ui.select(".copy .said").unwrap()[0];
    let archive = t.ui.select(".copy .act").unwrap()[0];
    t.click(rf_testkit::node(archive));
    assert_eq!(t.ui.get(said, "text").unwrap().as_str(), Some("Archive pressed."));
}

#[test]
fn the_kanban_demo_moves_cards_between_columns() {
    let mut t = open_app();
    open_demo(&mut t, "widgets/kanban");
    let columns = t.ui.select(".copy .column").unwrap();
    let first = rf_widgets::tree::children(&t.ui, columns[0])[0];
    let r = t.ui.screen_rect(first).unwrap();
    let done = t.ui.screen_rect(columns[2]).unwrap();
    t.drag_steps((r.x + 20.0, r.y + 10.0), (done.x + 40.0, done.y + 100.0), 6);
    t.advance(1.0);
    assert_eq!(rf_widgets::tree::children(&t.ui, columns[2]).len(), 2, "the card is in Done");
    assert_eq!(rf_widgets::tree::parent(&t.ui, first), Some(columns[2]));
    let said = t.ui.select(".copy .said").unwrap()[0];
    assert_eq!(t.ui.get(said, "text").unwrap().as_str(), Some("'Write the guide page' moved to Done (0 1 todo)."));
}

/// The text of the last "set the clipboard" request of the UI (the window
/// would give it to the system; the test never touches the system's).
fn copied(ui: &mut Ui) -> Option<String> {
    ui.take_clipboard_requests().into_iter().rev().find_map(|r| match r {
        renderfi::ClipboardRequest::Set { primary: false, clip } => Some(clip.text),
        _ => None,
    })
}

#[test]
fn the_copy_button_copies_the_css_of_each_skin() {
    let mut names: Vec<&str> = Skin::ALL.iter().map(|s| s.name()).collect();
    names.push("platform");
    for name in names {
        for scheme in [Scheme::Dark, Scheme::Light] {
            let mut t = open_app_with(name, scheme);
            let _ = copied(&mut t.ui);
            t.click(css("#copycss"));
            let skin = showcase::skin_named(name).unwrap();
            assert_eq!(copied(&mut t.ui).as_deref(), Some(skin.css()), "{name}");
            // the toast says what was copied
            t.advance(0.5);
            let said = format!("Copied {}.css ({} lines)", skin.name(), skin.css().lines().count());
            assert!(t.count(&text(&said)) >= 1, "toast for {name}: {said}");
        }
    }
}

#[test]
fn the_copy_button_follows_a_skin_switch_and_the_bar_stays_one_line() {
    let mut t = open_app();
    let _ = copied(&mut t.ui);
    for (width, height) in [(1280.0, 820.0), (1024.0, 700.0)] {
        t.set_size(width, height);
        for name in ["default", "tokyo", "harbor", "platform"] {
            assert!(t.app.0.set_skin(&mut t.ui, name, Scheme::Dark));
            t.settle();
            let bar = t.ui.screen_rect(t.node(&css("#bar"))).unwrap();
            let button = t.ui.screen_rect(t.node(&css("#copycss"))).unwrap();
            assert!(bar.height < 50.0, "{name} at {width}: the bar wraps ({} high)", bar.height);
            assert!(button.x + button.width <= bar.x + bar.width, "{name} at {width}: the button is cut off");
            t.click(css("#copycss"));
            let skin = showcase::skin_named(name).unwrap();
            assert_eq!(copied(&mut t.ui).as_deref(), Some(skin.css()));
        }
    }
}

/// The dialog demo in every skin and side. The dialog that is not modal
/// is a window in every skin: it has a title bar with a close button, and
/// a drag of the title bar moves it by the drag. The modal one is an alert
/// with the app icon: in the skins with a title bar the icon lies below it
/// and beside the message; in Liquid Glass the alert has no title bar and
/// the icon is on top. A drag does not move the modal dialog. Pictures of
/// both go to out/showcase/dialog (for people to look at; never compared,
/// never committed).
#[test]
fn the_dialog_demo_drags_by_its_title_bar_in_every_skin() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = here.join("../../out/showcase/dialog");
    let skins: Vec<&str> = Skin::ALL.iter().map(|s| s.name()).chain(["platform"]).collect();
    let mut failures = Vec::new();
    let child = |t: &TestApp<App>, n: NodeId, i: usize| t.ui.context().node(n).unwrap().children[i];
    for skin in skins {
        for scheme in [Scheme::Dark, Scheme::Light] {
            let what = format!("{skin} {}", scheme.class());
            let mut t = open_app_with(skin, scheme);
            open_demo(&mut t, "widgets/dialog");
            // closed dialogs take no room
            for n in t.ui.select("dialog").unwrap() {
                if t.ui.screen_rect(n).is_some_and(|r| r.width > 0.0) {
                    failures.push(format!("{what}: a closed dialog shows"));
                }
            }
            // the window: a title bar with a close button, a drag moves it
            t.click(text("Open a dialog"));
            t.advance(1.0);
            t.save_screenshot(&out.join(format!("window-{skin}-{}.png", scheme.class())));
            let dialog = t.ui.select("dialog.settings.open").unwrap()[0];
            let header = child(&t, dialog, 0);
            let close = child(&t, header, 1);
            let (d, h, c) = (t.ui.screen_rect(dialog).unwrap(), t.ui.screen_rect(header).unwrap(), t.ui.screen_rect(close).unwrap());
            if h.height < 20.0 || c.width < 8.0 {
                failures.push(format!("{what}: the window has no title bar {h:?} or no close button {c:?}"));
            }
            // press the title bar left of the middle (not on the close button)
            let from = (h.x + h.width * 0.3, h.y + h.height * 0.5);
            t.drag(from, (from.0 - 60.0, from.1 + 40.0));
            t.advance(1.0);
            let d2 = t.ui.screen_rect(dialog).unwrap();
            let moved = (d2.x - d.x, d2.y - d.y);
            if (moved.0 + 60.0).abs() > 0.5 || (moved.1 - 40.0).abs() > 0.5 {
                failures.push(format!("{what}: a drag of the title bar by (-60, 40) moved the dialog by {moved:?}"));
            }
            t.click(css("dialog.settings dialog-button[cancel]"));
            t.advance(1.0);
            if t.ui.screen_rect(dialog).is_some_and(|r| r.width > 0.0) {
                failures.push(format!("{what}: the window shows after it closed"));
            }
            // the alert with the app icon
            t.click(text("Open a modal dialog"));
            t.advance(1.0);
            t.save_screenshot(&out.join(format!("alert-{skin}-{}.png", scheme.class())));
            let dialog = t.ui.select("dialog.save.open").unwrap()[0];
            let header = child(&t, dialog, 0);
            let icon = t.ui.select("dialog.save.open > .dialog-icon").unwrap()[0];
            let message = t.ui.select("dialog.save.open > dialog-message").unwrap()[0];
            let r = |n| t.ui.screen_rect(n).unwrap();
            let (d, h, i, m) = (r(dialog), r(header), r(icon), r(message));
            if i.x < d.x || i.y < d.y || i.x + i.width > d.x + d.width || i.y + i.height > d.y + d.height {
                failures.push(format!("{what}: the icon {i:?} is outside the dialog {d:?}"));
            }
            if skin == "liquid-glass" {
                if i.y + i.height > h.y + 0.5 {
                    failures.push(format!("{what}: the icon {i:?} of the alert is not above its title {h:?}"));
                }
            } else {
                if i.y < h.y + h.height - 0.5 {
                    failures.push(format!("{what}: the icon {i:?} is not below the title bar {h:?}"));
                }
                if m.x < i.x + i.width || m.y > i.y + i.height {
                    failures.push(format!("{what}: the message {m:?} is not beside the icon {i:?}"));
                }
            }
            let from = (h.x + h.width * 0.3, h.y + h.height * 0.5);
            t.drag(from, (from.0 - 60.0, from.1 + 40.0));
            t.advance(1.0);
            if t.ui.screen_rect(dialog).unwrap() != d {
                failures.push(format!("{what}: a drag moved the modal dialog"));
            }
            assert!(t.ui.take_warnings().is_empty(), "{what}");
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
