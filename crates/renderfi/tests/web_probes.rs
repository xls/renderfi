//! Web probes: small pages that ports of web apps found to differ from
//! Chromium, kept as a regression suite. Each probe is a file in
//! `tests/web_probes/` (HTML preset) and one entry in `PROBES`: the window
//! size and the boxes Chromium gives. A number from Chromium is used when
//! it does not depend on the font; otherwise a check says the relation
//! Chromium shows ("as wide as the other span", "the same x").
//!
//! A check is one line of text:
//!
//! - `#a w = 187`: a value of the node the selector finds (exactly one
//!   node) is a number, within 0.05 px.
//! - `#a x = #b right`, `#a w = #b w + 10`: the left side is one value,
//!   the right side a number, or a value of a node with `+`, `-` or `*`
//!   and a number; such terms add up (`#a x = #b x + #b w * 0.25`).
//! - `<`, `>` in place of `=`: smaller or larger.
//! - A number may be a color, `0xRRGGBB` (for `color` and `bg`).
//! - `#a rect = 0 0 187 20`: the layout box (x y w h).
//! - `#a screen = 8 8 184 184`: the box of the tree dump, where it is on
//!   screen (scrolled, transformed, stuck).
//! - `pixel 118 3 = 0xffffff`: the color (0xRRGGBB) of the picture of the
//!   window at that pixel (the CPU renderer), for what only shows in paint.
//! - `pixel 118 3 ~ 0xffffff 4`: the same within 4 per channel, for soft
//!   paint (a blur, a shadow, a filter) that differs a little between
//!   engines.
//! - `mean 20 40 160 120 ~ 0x808080 6`: the mean colour of a rectangle of
//!   the picture (x y w h), within 6 per channel: for noise, which is not
//!   the same pixel for pixel in two engines.
//! - `no warnings`: the page gave no warning (an unknown value, a refused
//!   argument).
//! - `top 20 30 = #pic`: the topmost node at that point of the window is
//!   the node or a node inside it (the paint order).
//! - `hit 150 50 = .scrim`: the node a press at that point reaches
//!   (`Ui::hit_test`: the pointer, with `pointer-events`, `inert` and the
//!   focus scopes) is the node or a node inside it; `hit 150 50 = none`:
//!   no node takes it.
//!
//! Values: `x y w h right bottom mid` (the layout box; `mid` is the
//! middle in x), `sx sy sw sh smid` (the box of the dump; `smid` is its middle in x), `lines` (lines of
//! text; of a box with no text of its own: of the texts in it), `twide`
//! (the width of its widest line), `color` (the text color, 0xRRGGBB),
//! `bg` (the background color, 0xRRGGBB), `bl` and `pl` (the width of
//! the left border and the left padding), `fs` (the font size),
//! `scrollw scrollh` (the scroll size, as `scrollWidth` and `scrollHeight`).
//!
//! A probe may run a step after the page is laid out (`.then`): input, as
//! a user gives it, and what the app does with the actions.
//!
//! A probe whose gap is still open in renderfi is marked `.open("...")`:
//! its failures are printed, not fatal. When it passes, the test says so:
//! remove the mark then. `RF_PROBE=<file>` runs one probe and prints its
//! tree dump; with `RF_PROBE_PNG=<file.png>` it also writes the picture.

use renderfi::{NodeId, Row, Ui};

/// Input after the first layout, and what the app does with it: the UI and the window size.
type Step = fn(&mut Ui, (f32, f32));

/// One probe: a file of `tests/web_probes`, the window and the checks.
struct Probe {
    file: &'static str,
    size: (f32, f32),
    checks: &'static [&'static str],
    setup: Option<fn(&mut Ui)>,
    /// A step after the first layout: input and the app's answer.
    step: Option<Step>,
    open: Option<&'static str>,
}

const fn probe(file: &'static str, w: f32, h: f32, checks: &'static [&'static str]) -> Probe {
    Probe { file, size: (w, h), checks, setup: None, step: None, open: None }
}

impl Probe {
    /// Data the page needs, set before the first update.
    const fn with(mut self, setup: fn(&mut Ui)) -> Self {
        self.setup = Some(setup);
        self
    }

    /// Input after the first layout (and what the app does with it).
    const fn then(mut self, step: Step) -> Self {
        self.step = Some(step);
        self
    }

    /// The gap is still open in renderfi: the failures are not fatal.
    /// (Unused while every probe passes.)
    #[allow(dead_code)]
    const fn open(mut self, why: &'static str) -> Self {
        self.open = Some(why);
        self
    }
}

/// The three runs of text of the paragraph probes, as a list.
/// The number of the flex text run probe.
/// The rows of the blocks then inline content probe: two paragraphs, then
/// the call to action.
fn story_rows(ui: &mut Ui) {
    ui.set_list("rows", ["1", "2", "3"].iter().map(|n| Row::new(*n).with("n", *n)).collect());
}

/// The classes of transition-added-with-the-value.rfml before the change.
fn classes_before(ui: &mut Ui) {
    ui.set_data("a", "");
    ui.set_data("b", "go");
    ui.set_data("c", "");
}

/// The classes change in one update; then a frame 50 ms later (of a
/// transition of 100 ms).
fn classes_change(ui: &mut Ui, (w, h): (f32, f32)) {
    ui.set_time(1.0);
    ui.update(w, h);
    ui.set_data("a", "go");
    ui.set_data("b", "");
    ui.set_data("c", "far");
    ui.update(w, h);
    ui.set_time(1.05);
    ui.update(w, h);
}

/// The empty list `none` of the probe of gap 608.
fn no_rows(ui: &mut Ui) {
    ui.set_list("none", Vec::new());
}

/// The shows of the empty flex shows probe: off.
fn shows_off(ui: &mut Ui) {
    ui.set_data("shown", false);
}

fn count(ui: &mut Ui) {
    ui.set_data("count", "120");
}

/// The dates of the date input probe.
fn dates(ui: &mut Ui) {
    ui.set_data("d", "1996-01-02");
    ui.set_data("d2", "1996-01-02");
}

/// Gap 592: a tap on the date field of 592-date-text-input.rfml. The
/// keys go to its inner field, but the focus is the input's, as in
/// Chromium: `:focus` and `:focus-visible` match `#d`, and no rule of the
/// page matches its inner part (the page's `:focus-visible` ring is not
/// drawn round it). Typing still edits the date.
fn tap_date(ui: &mut Ui, size: (f32, f32)) {
    use renderfi::PointerPhase::{Down, Up};
    let d = node(ui, "#d").unwrap();
    let r = ui.screen_rect(d).unwrap();
    let (x, y) = (r.x + 40.0, r.y + r.height / 2.0);
    // the inner field starts where the padding ends, as the text of #t
    // does, with 1 px above and below its line (Chromium: 52 = 24 + 2 + 24 + 2)
    let inner = node(ui, "#d date-input").unwrap();
    let f = ui.layout(inner).unwrap().rect;
    assert_eq!((f.x, f.y, f.height), (23.0, 83.0, 26.0), "the inner field");
    touch(ui, size, Down, x, y);
    touch(ui, size, Up, x, y);
    assert_eq!(ui.focused(), Some(inner), "the keys go to the inner field");
    assert!(ui.matches(d, ":focus").unwrap() && ui.matches(d, ":focus-visible").unwrap(), "the date input has the focus");
    assert!(!ui.matches(inner, ":focus").unwrap() && !ui.matches(inner, ":focus-visible").unwrap(), "its inner part does not match :focus");
    let shadow = |ui: &Ui, n| match ui.computed(n, "box-shadow") {
        Some(renderfi::Value::String(s)) => s.to_string(),
        Some(v) => ui.format_value(&v),
        None => String::new(),
    };
    let ring = shadow(ui, inner);
    assert!(ring.is_empty() || ring == "none", "no ring round the inner part: {ring}");
    // the page's inset ring is on the field (teal: 0 150 160)
    let field = shadow(ui, d);
    assert!(field.contains("inset"), "the page's ring on the field: {field}");
    // typing edits the date
    let key = |key| renderfi::Input::Key { key, pressed: true, mods: renderfi::Modifiers::default() };
    ui.input(key(renderfi::Key::End));
    ui.input(key(renderfi::Key::Backspace));
    ui.input(renderfi::Input::Text("5".into()));
    ui.update(size.0, size.1);
    assert_eq!(ui.get(inner, "text").unwrap().as_str(), Some("1996-01-05"));
}

/// A finger drags 80 px down from the list at its top, in 8 moves; the
/// app moves the panel by the pan (`transform`), as the port's drawer does.
fn pull_panel(ui: &mut Ui, (w, h): (f32, f32)) {
    use renderfi::{Input, PointerEvent, PointerKind, PointerPhase};
    let finger = |phase, y: f32| Input::Pointer(PointerEvent { phase, x: 200.0, y, kind: PointerKind::Touch, id: 1, ..Default::default() });
    let mut acts = ui.input(finger(PointerPhase::Down, 450.0));
    for i in 1..=8 {
        ui.set_time(i as f64 * 0.016);
        acts.extend(ui.input(finger(PointerPhase::Move, 450.0 + 10.0 * i as f32)));
    }
    acts.extend(ui.input(finger(PointerPhase::Up, 530.0)));
    let dy = acts.iter().rev().find(|a| &*a.name == "panel.pan").map_or(0.0, |a| a.dy);
    let panel = ui.find("panel").unwrap();
    ui.set_style(panel, &format!("transform: translateY({dy}px)")).unwrap();
    ui.set_time(5.0);
    ui.update(w, h);
}

/// One input of a finger, then a frame 16 ms later. The actions.
fn touch(ui: &mut Ui, (w, h): (f32, f32), phase: renderfi::PointerPhase, x: f32, y: f32) -> Vec<renderfi::Action> {
    use renderfi::{Input, PointerEvent, PointerKind};
    let acts = ui.input(Input::Pointer(PointerEvent { phase, x, y, kind: PointerKind::Touch, id: 1, ..Default::default() }));
    ui.set_time(ui.now() + 0.016);
    ui.update(w, h);
    acts
}

/// A finger drags by (dx, dy) from the middle of `id` in 12 moves, rests
/// (no fling) and lifts. The actions.
fn touch_drag(ui: &mut Ui, size: (f32, f32), id: &str, (dx, dy): (f32, f32)) -> Vec<renderfi::Action> {
    use renderfi::PointerPhase::{Down, Move, Up};
    let r = ui.screen_rect(ui.find(id).unwrap()).unwrap();
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let mut acts = touch(ui, size, Down, x, y);
    for i in 1..=12 {
        let k = i as f32 / 12.0;
        acts.extend(touch(ui, size, Move, x + dx * k, y + dy * k));
    }
    for _ in 0..10 {
        acts.extend(touch(ui, size, Move, x + dx, y + dy));
    }
    acts.extend(touch(ui, size, Up, x + dx, y + dy));
    acts
}

/// Gap 533: a finger drags 200 px up from each box: the page scrolls
/// 200 px less the slop, and nothing is clicked. Then a drag of 200 px
/// to the left on a card: the sideways list scrolls, the page stays (the
/// step checks each drag itself: the dump does not show a scroll offset).
fn drag_from_each(ui: &mut Ui, size: (f32, f32)) {
    let list = ui.find("list").unwrap();
    for id in ["plain", "button", "link", "press", "input", "video", "button-video", "card"] {
        ui.set_scroll_offset(list, 0.0, 0.0);
        ui.update(size.0, size.1);
        let acts = touch_drag(ui, size, id, (0.0, -200.0));
        assert_eq!(ui.scroll_offset(list).1, 200.0 - renderfi::TOUCH_SLOP, "a finger drags up from #{id}");
        let events: Vec<String> = acts.iter().map(|a| format!("{}:{}", a.name, a.event)).collect();
        assert!(!events.iter().any(|e| e.ends_with(":click")), "a scroll from #{id} is not a click: {events:?}");
        if id == "press" {
            assert_eq!(events, ["p.press:press", "p.release:cancel"], "the press ends with a cancel (pointercancel)");
        }
    }
    ui.set_scroll_offset(list, 0.0, 0.0);
    ui.update(size.0, size.1);
    touch_drag(ui, size, "card", (-200.0, 0.0));
    let rail = ui.find("rail").unwrap();
    assert_eq!((ui.scroll_offset(rail), ui.scroll_offset(list)), ((200.0 - renderfi::TOUCH_SLOP, 0.0), (0.0, 0.0)), "a finger drags a card sideways");
}

/// Gap 605: a finger pushes 80 px up on the list at its top; the panel
/// claims the drag (`gesture-claim="up"`) and the app makes it taller by
/// the pan. The list does not scroll.
fn push_panel(ui: &mut Ui, size: (f32, f32)) {
    let acts = touch_drag(ui, size, "list", (0.0, -80.0));
    let dy = acts.iter().rev().find(|a| &*a.name == "panel.pan").map_or(0.0, |a| a.dy);
    assert_eq!(ui.scroll_offset(ui.find("list").unwrap()), (0.0, 0.0), "the list stays");
    let panel = ui.find("panel").unwrap();
    ui.set_style(panel, &format!("position: absolute; left: 0; right: 0; bottom: 0; height: {}px; background: #333; display: flex; flex-direction: column", 300.0 - dy)).unwrap();
    ui.update(size.0, size.1);
}

/// Gap 532: a flick up on the list, and while it still flings a swipe of
/// 200 px to the left on the box; the app moves the box by the pan.
fn swipe_during_fling(ui: &mut Ui, size: (f32, f32)) {
    use renderfi::PointerPhase::{Down, Move, Up};
    touch(ui, size, Down, 200.0, 700.0);
    for i in 1..=4 {
        touch(ui, size, Move, 200.0, 700.0 - 40.0 * i as f32);
    }
    touch(ui, size, Up, 200.0, 540.0);
    for _ in 0..5 {
        ui.set_time(ui.now() + 0.016);
        ui.update(size.0, size.1);
    }
    assert!(ui.is_scrolling(), "the list flings on");
    let acts = touch_drag(ui, size, "swipe", (-200.0, 0.0));
    let pans: Vec<&str> = acts.iter().filter(|a| &*a.name == "swipe.pan").map(|a| a.event).collect();
    assert!(pans.first() == Some(&"pan-start") && pans.last() == Some(&"pan-end"), "the swipe pans: {pans:?}");
    let dx = acts.iter().rev().find(|a| &*a.name == "swipe.pan").map_or(0.0, |a| a.dx);
    let swipe = ui.find("swipe").unwrap();
    ui.set_style(swipe, &format!("height: 200px; background: #36c; touch-action: pan-y; transform: translateX({dx}px)")).unwrap();
    ui.update(size.0, size.1);
}

/// The styles of the component style probe: one with a value, one with none.
fn chip_styles(ui: &mut Ui) {
    ui.set_data("chip.red", "color: rgb(255, 0, 0)");
}

fn runs(ui: &mut Ui) {
    let texts = ["Jack ended things. If you missed it, ", "we covered the plan for Jack", " after episode 15."];
    ui.set_list("runs", texts.iter().enumerate().map(|(i, t)| Row::new(i.to_string()).with("text", *t)).collect());
}

/// The files of the probes (this folder) as assets, and `can.png`: 40x40,
/// opaque red in x 10..30, made here (picture files stay out of git).
struct ProbeFiles(Vec<u8>);

impl renderfi::AssetSource for ProbeFiles {
    fn read(&self, path: &str) -> Option<std::borrow::Cow<'_, [u8]>> {
        if path == "can.png" {
            return Some(std::borrow::Cow::Borrowed(&self.0));
        }
        std::fs::read(format!("{}/tests/web_probes/{path}", env!("CARGO_MANIFEST_DIR"))).ok().map(std::borrow::Cow::Owned)
    }
}

/// The poster of the video probe, for its binding.
fn poster_pic(ui: &mut Ui) {
    probe_files(ui);
    ui.set_data("pic", "can.png");
}

fn probe_files(ui: &mut Ui) {
    let px: Vec<u32> = (0..40 * 40).map(|i| if (10..30).contains(&(i % 40)) { 0xFFFF_0000 } else { 0 }).collect();
    let image = renderfi::rf_image::ImageBuf::new(40, 40, px).unwrap();
    let png = ui.image_codecs().encode(&image, "png", &Default::default()).unwrap();
    ui.set_assets(ProbeFiles(png));
}

/// Gap 619: min(), max(), clamp() and calc() with a percentage on absolute and fixed boxes whose
/// containing block is sized by its content, and static boxes in a shrink-to-fit parent. The parents
/// #f to #mg are 132 x 36 (Chromium); #w to #w13 are as wide as their words (a text with the box as a
/// child). Fixed boxes are of the 400 x 2100 window.
const PROBE_619: Probe = probe(
    "abs-math-percent-shrink.rfml",
    400.0,
    2100.0,
    &[
        "#f w = 132", "#f h = 36", "#f::after x = #f x", "#f::after y = #f y", "#f::after w = 132", "#f::after h = 44",
        "#b w = 132", "#b::after x = #b x", "#b::after y = #b y", "#b::after w = 132", "#b::after h = 44",
        "#fi w = 132", "#fi::after w = 132", "#fi::after h = 44",
        "#gi w = 132", "#gi::after w = 132", "#gi::after h = 44",
        "#tb w = 132", "#tb::after w = 132", "#tb::after h = 44",
        "#ce::after x = #ce x + 66", "#ce::after y = #ce y + 18", "#ce::after w = 132", "#ce::after h = 44",
        "#bf::before w = 132", "#bf::before h = 44",
        "#chi x = #ch x", "#chi w = 132", "#chi h = 44",
        "#c::after w = 134", "#c::after h = 20",
        "#cl::after w = 66", "#cl::after h = 44",
        "#mn::after w = 132", "#mn::after h = 44",
        "#mx::after w = 66", "#mx::after h = 18",
        "#in::after x = #in x + 33", "#in::after y = #in y + 18",
        "#rb::after x = #rb x + 89", "#rb::after y = #rb y + 8",
        "#st::after x = #st x + 13.2", "#st::after y = #st y + 9", "#st::after w = 105.6", "#st::after h = 18",
        "#mg::after x = #mg x + 33", "#mg::after y = #mg y + 33",
        "#fx::after x = 0", "#fx::after y = 0", "#fx::after w = 200", "#fx::after h = 210",
        "#fx2::after w = 200", "#fx2::after h = 210", "#fx3::after w = 200", "#fx3::after h = 210",
        "#w w > 100", "#w::after x = #w x", "#w::after w = #w w", "#w::after h = 44",
        "#w2::after w = #w2 w + 2", "#w2::after h = 20",
        "#w3::after w = #w3 w", "#w3::after h = 44",
        "#w4::after w = #w4 w", "#w4::after h = 44",
        "#w5::after w = #w5 w * 0.5", "#w5::after h = 18",
        "#w6::after w = #w6 w", "#w6::after h = 44",
        "#w7::after w = #w7 w * 0.5", "#w7::after h = 44",
        "#w8::after x = #w8 x + #w8 w * 0.1", "#w8::after w = #w8 w * 0.8", "#w8::after y = #w8 y + 9", "#w8::after h = 18",
        "#w9::after x = #w9 x + #w9 w * 0.25", "#w9::after y = #w9 y + #w9 w * 0.25",
        "#w10::after right = #w10 right - #w10 w * 0.25", "#w10::after y = #w10 y + 8",
        "#w11::after w = 200", "#w11::after h = 210",
        "#w12i x = #w12 x", "#w12i w = #w12 w", "#w12i h = 44",
        "#w13::after x = #w13 x + #w13 w * 0.5", "#w13::after y = #w13 y + 18", "#w13::after w = #w13 w", "#w13::after h = 44",
        "#s w = 132", "#s1 w = 100", "#s2 w = 150", "#s3 w = 60",
        "#sf w = 132", "#sf1 w = 100", "#sf2 w = 150",
    ],
);

/// Gap 616: five tags, four displays (f: flex, if: inline-flex, g: grid, ig: inline-grid), four kinds of
/// generated content (::before, ::after, both also absolute), and an inline-flex box with a gap.
const PROBE_616: Probe = probe(
    "616-generated-content-items.rfml",
    400.0,
    2500.0,
    &[
        "#a-f-before w = #ref w + 32", "#a-f-before h = 36", "#a-f-after w = #ref w + 32", "#a-f-after h = 36", "#a-f-abs-before w = #ref w + 32", "#a-f-abs-before h = 36", "#a-f-abs-after w = #ref w + 32", "#a-f-abs-after h = 36",
        "#a-if-before w = #ref w + 32", "#a-if-before h = 36", "#a-if-after w = #ref w + 32", "#a-if-after h = 36", "#a-if-abs-before w = #ref w + 32", "#a-if-abs-before h = 36", "#a-if-abs-after w = #ref w + 32", "#a-if-abs-after h = 36",
        "#a-g-before w = #ref w + 32", "#a-g-before h = 36", "#a-g-after w = #ref w + 32", "#a-g-after h = 36", "#a-g-abs-before w = #ref w + 32", "#a-g-abs-before h = 36", "#a-g-abs-after w = #ref w + 32", "#a-g-abs-after h = 36",
        "#a-ig-before w = #ref w + 32", "#a-ig-before h = 36", "#a-ig-after w = #ref w + 32", "#a-ig-after h = 36", "#a-ig-abs-before w = #ref w + 32", "#a-ig-abs-before h = 36", "#a-ig-abs-after w = #ref w + 32", "#a-ig-abs-after h = 36",
        "#a-gap w = #ref w + 48",
        "#span-f-before w = #ref w + 32", "#span-f-before h = 36", "#span-f-after w = #ref w + 32", "#span-f-after h = 36", "#span-f-abs-before w = #ref w + 32", "#span-f-abs-before h = 36", "#span-f-abs-after w = #ref w + 32", "#span-f-abs-after h = 36",
        "#span-if-before w = #ref w + 32", "#span-if-before h = 36", "#span-if-after w = #ref w + 32", "#span-if-after h = 36", "#span-if-abs-before w = #ref w + 32", "#span-if-abs-before h = 36", "#span-if-abs-after w = #ref w + 32", "#span-if-abs-after h = 36",
        "#span-g-before w = #ref w + 32", "#span-g-before h = 36", "#span-g-after w = #ref w + 32", "#span-g-after h = 36", "#span-g-abs-before w = #ref w + 32", "#span-g-abs-before h = 36", "#span-g-abs-after w = #ref w + 32", "#span-g-abs-after h = 36",
        "#span-ig-before w = #ref w + 32", "#span-ig-before h = 36", "#span-ig-after w = #ref w + 32", "#span-ig-after h = 36", "#span-ig-abs-before w = #ref w + 32", "#span-ig-abs-before h = 36", "#span-ig-abs-after w = #ref w + 32", "#span-ig-abs-after h = 36",
        "#span-gap w = #ref w + 48",
        "#div-f-before w = #ref w + 32", "#div-f-before h = 36", "#div-f-after w = #ref w + 32", "#div-f-after h = 36", "#div-f-abs-before w = #ref w + 32", "#div-f-abs-before h = 36", "#div-f-abs-after w = #ref w + 32", "#div-f-abs-after h = 36",
        "#div-if-before w = #ref w + 32", "#div-if-before h = 36", "#div-if-after w = #ref w + 32", "#div-if-after h = 36", "#div-if-abs-before w = #ref w + 32", "#div-if-abs-before h = 36", "#div-if-abs-after w = #ref w + 32", "#div-if-abs-after h = 36",
        "#div-g-before w = #ref w + 32", "#div-g-before h = 36", "#div-g-after w = #ref w + 32", "#div-g-after h = 36", "#div-g-abs-before w = #ref w + 32", "#div-g-abs-before h = 36", "#div-g-abs-after w = #ref w + 32", "#div-g-abs-after h = 36",
        "#div-ig-before w = #ref w + 32", "#div-ig-before h = 36", "#div-ig-after w = #ref w + 32", "#div-ig-after h = 36", "#div-ig-abs-before w = #ref w + 32", "#div-ig-abs-before h = 36", "#div-ig-abs-after w = #ref w + 32", "#div-ig-abs-after h = 36",
        "#div-gap w = #ref w + 48",
        "#button-f-before w = #ref w + 32", "#button-f-before h = 36", "#button-f-after w = #ref w + 32", "#button-f-after h = 36", "#button-f-abs-before w = #ref w + 32", "#button-f-abs-before h = 36", "#button-f-abs-after w = #ref w + 32", "#button-f-abs-after h = 36",
        "#button-if-before w = #ref w + 32", "#button-if-before h = 36", "#button-if-after w = #ref w + 32", "#button-if-after h = 36", "#button-if-abs-before w = #ref w + 32", "#button-if-abs-before h = 36", "#button-if-abs-after w = #ref w + 32", "#button-if-abs-after h = 36",
        "#button-g-before w = #ref w + 32", "#button-g-before h = 36", "#button-g-after w = #ref w + 32", "#button-g-after h = 36", "#button-g-abs-before w = #ref w + 32", "#button-g-abs-before h = 36", "#button-g-abs-after w = #ref w + 32", "#button-g-abs-after h = 36",
        "#button-ig-before w = #ref w + 32", "#button-ig-before h = 36", "#button-ig-after w = #ref w + 32", "#button-ig-after h = 36", "#button-ig-abs-before w = #ref w + 32", "#button-ig-abs-before h = 36", "#button-ig-abs-after w = #ref w + 32", "#button-ig-abs-after h = 36",
        "#button-gap w = #ref w + 48",
        "#label-f-before w = #ref w + 32", "#label-f-before h = 36", "#label-f-after w = #ref w + 32", "#label-f-after h = 36", "#label-f-abs-before w = #ref w + 32", "#label-f-abs-before h = 36", "#label-f-abs-after w = #ref w + 32", "#label-f-abs-after h = 36",
        "#label-if-before w = #ref w + 32", "#label-if-before h = 36", "#label-if-after w = #ref w + 32", "#label-if-after h = 36", "#label-if-abs-before w = #ref w + 32", "#label-if-abs-before h = 36", "#label-if-abs-after w = #ref w + 32", "#label-if-abs-after h = 36",
        "#label-g-before w = #ref w + 32", "#label-g-before h = 36", "#label-g-after w = #ref w + 32", "#label-g-after h = 36", "#label-g-abs-before w = #ref w + 32", "#label-g-abs-before h = 36", "#label-g-abs-after w = #ref w + 32", "#label-g-abs-after h = 36",
        "#label-ig-before w = #ref w + 32", "#label-ig-before h = 36", "#label-ig-after w = #ref w + 32", "#label-ig-after h = 36", "#label-ig-abs-before w = #ref w + 32", "#label-ig-abs-before h = 36", "#label-ig-abs-after w = #ref w + 32", "#label-ig-abs-after h = 36",
        "#label-gap w = #ref w + 48",
    ],
);


const PROBES: &[Probe] = &[
    // the Subgrid demo of the showcase on a phone: the tracks share the room, a card's column is as
    // wide as its widest part (wider than the card, as in Chromium), the ::before of an item is in its
    // line, a button grows with its wrapped text
    probe(
        "subgrid-cards-narrow.rfml",
        400.0,
        400.0,
        &[
            "#team w = 110.67",
            "#team x = 144.66",
            "#studio x = 271.33",
            "#tag w = #foot w",
            "#foot w > 72.7",
            "#every h = 16.25",
            "#sync h = 32.5",
            "#b2 lines = 2",
            "#b2 h > 34",
            "#b2 x = #price right + 8",
            "#b2 right = #foot right",
            "#b3 lines = 3",
            "#b3 h > 50",
        ],
    ),
    // an inline ::before or ::after of a block is a piece of its line (Chromium: one line each)
    probe(
        "before-in-line-of-block.rfml",
        400.0,
        300.0,
        &[
            "#a h = 16.25",
            "#p h = 16.25",
            "#l h = 16.25",
            "#d h = 16.25",
            "#bold x = 44.72",
            "#e h = 16.25",
            "#h h = 32.5",
            "#i h = 32.5",
            "#j h = 32.5",
            "#kb x = 59.88",
            "#mb x = 62",
        ],
    ),
    // `justify-content: start` does not stretch the auto columns of a grid; `normal` does (Chromium)
    probe("grid-justify-content-start.rfml", 500.0, 100.0, &["#nb x = 36.19", "#ob x = 53.08", "#sb x = 116", "#sb w = 104.36"]),
    // ::placeholder takes the text properties: a code input's placeholder
    // without the input's text-transform and letter-spacing (Chromium's
    // values, see the file)
    probe(
        "placeholder-text-style.rfml",
        400.0,
        300.0,
        &["no warnings", "#typed w = #typedref w", "#ph w = #phref w", "#ph w < #typed w", "#ph2 w = #ph2ref w", "#ph2 h = #ph2ref h", "#ph6 w = 200", "pixel 20 8 = 0x0000ff", "pixel 20 15 = 0x0000ff"],
    ),
    // a page's `input` rules reach every <input>, whatever widget shows it (gap 604; Chromium's values, see the file)
    probe(
        "604-input-rules-every-type.rfml",
        400.0,
        400.0,
        &[
            "no warnings",
            "#text bl = 2",
            "#text pl = 10",
            "#text fs = 16",
            "#date bl = 2",
            "#date pl = 10",
            "#date fs = 16",
            "#date color = 0x008000",
            "#date bg = 0xffff00",
            "#time bl = 2",
            "#time pl = 10",
            "#time fs = 16",
            "#num bl = 2",
            "#num pl = 10",
            "#num color = 0x0000ff",
            "#num h = #text h",
            "#list bl = 2",
            "#list pl = 10",
            "#list h = #text h",
            "#date h = #text h + 2",
            "#range bl = 2",
            "#range pl = 10",
            "#range fs = 16",
            "#date y = #text bottom",
            "#time y = #date bottom",
        ],
    ),
    // a page's button does not cut what stands out of it (gap 610, the Litty port's probe; Chromium: the ring and
    // the dot whole, above the button's top at y 10)
    probe("610-button-overflow-visible.rfml", 300.0, 200.0, &["#b rect = 20 10 32 32", "#ring screen = 15 5 42 42", "#dot screen = 48 4 10 10", "pixel 36 6 = 0x0000ff", "pixel 53 6 = 0xff0000"]),
    // Enter in a field sends nothing when the form's default button is disabled (gap 611, the Litty port's probe;
    // Chromium: no submit event)
    probe("611-enter-past-a-disabled-submit.rfml", 300.0, 120.0, &["no warnings"]).then(enter_in_each_form),
    // Enter in a form with no submit button submits it only when it has one text field (HTML's implicit submission)
    probe("implicit-submission.rfml", 400.0, 200.0, &["no warnings"]).then(enter_without_a_button),
    // Enter in a form with an <input type="email"> submits it with no warning: the type's own pattern is no rule
    // of the page (gap 603, the Litty port's probe; Chromium: no console message)
    probe("603-form-submit-email-type-warns.rfml", 320.0, 120.0, &["no warnings"]).then(submit_email),
    // the web's phone rule `input:not([type="range"]):not([type="checkbox"]) { font-size: 16px }` reaches a date
    // field (gap 604, the Litty port's probe; Chromium: #t 280x50, #d 280x52, both 16 px)
    probe("604-date-input-type-selector.rfml", 320.0, 300.0, &["#t fs = 16", "#d fs = 16", "#t w = 280", "#t h = 50", "#d w = 280", "#d h = 52"]),
    // the checkbox (appearance: auto) leaves out the page's border and padding in Chromium; the range input is
    // its track, padding and border high (gap 604)
    probe(
        "604-checkbox-range-box.rfml",
        400.0,
        200.0,
        &["#cb rect = 0 0 13 13", "#cb bl = 0", "#cb pl = 0", "#cbn w = 24", "#cbn h = 24", "#cbn bl = 2", "#cbn pl = 10", "#rn w = 13", "#rn h = 13", "#rn bl = 0", "#rnn w = 24", "#rnn h = 24", "#range bl = 2", "#range pl = 10", "#range h = 40", "#range w = 153", "#range y = #cb bottom", "#r2 w = 129", "#r2 h = 16", "#r2 x = 2"],
    )
    .then(range_thumb_in_content),
    // form controls with display: block keep their own width (fit-content); a column flex box stretches them
    probe("form-control-block-width.rfml", 400.0, 300.0, &["#t x = 0", "#t w = #ti w", "#n w = #ni w", "#d w = #di w", "#s w = #si w", "#ta w = #tai w", "#t w < 300", "#fx w = 300"]),
    // a meter keeps low, high and optimum, and its bar has the colour of the region its value is in (Chromium's colours)
    probe(
        "meter-regions.rfml",
        300.0,
        300.0,
        &["pixel 10 10 = 0x107c10", "pixel 195 10 = 0xefefef", "pixel 10 34 = 0xffb900", "pixel 10 58 = 0xd83b01", "pixel 10 82 = 0x107c10", "pixel 10 106 = 0xffb900", "pixel 10 130 = 0xd83b01", "#a w = 200", "#j w = 80", "#j h = 16"],
    ),
    // a modal dialog stays open on a press outside it (showModal; only closedby="any" closes it so)
    probe("dialog-press-outside.rfml", 400.0, 300.0, &["#keep w > 0", "#keep h > 0"]).then(press_outside_dialog),
    // a button has Chromium's 2 px border: thin and gray in the theme, outset when the page gives a background
    probe(
        "button-border.rfml",
        300.0,
        100.0,
        &["#b bl = 2", "#b pl = 6", "#b w = #bt w + 16", "#b h = #bt h + 6", "#bt x = 8", "#bt y = 3", "#c bl = 2", "#c w = #b w", "pixel 0 10 = 0x767676", "pixel 1 10 = 0xefefef", "pixel 3 10 = 0xefefef", "pixel 1 31 ~ 0xccddff 200"],
    ),
    // in the dark color scheme a button has Chromium's dark ButtonFace, ButtonBorder and ButtonText
    probe("button-dark.rfml", 300.0, 100.0, &["#b bg = 0x6b6b6b", "#b color = 0xffffff", "#b bl = 2", "pixel 0 10 = 0x6b6b6b", "pixel 4 10 = 0x6b6b6b"]),
    // a number input takes the font of a text input, not the widget's small monospace one (Chromium: the same size, 13.333px)
    probe("number-input-page-font.rfml", 500.0, 100.0, &["#n fs = #t fs", "#n fs = 13.3333"]),
    // a number input shows its value as written ("5"), its text starts at the padding as in a text input
    // a number input with no width is as wide as a text input, and a click on its text starts typing
    probe("number-input-default-width.rfml", 400.0, 100.0, &["#n w > #t w - 1", "#n w < #t w + 1", "#n x = #t x"]).then(click_number_text),
    probe("number-input-value-text.rfml", 500.0, 100.0, &["#n h = #t h", "#n fs = 16", "#q x > #n right"]).then(number_texts),
    // in the dark color scheme every field is dark with light text, as the text input (Chromium: 0x3b3b3b, white)
    // (with the default skin, which gives the text input its field color)
    probe(
        "dark-scheme-fields.rfml",
        600.0,
        200.0,
        &[
            "#t bg < 0x404040", "#t color > 0xc0c0c0", "#tm bg = #t bg", "#tm color = #t color", "#l bg = #t bg", "#l color = #t color", "#d bg = #t bg", "#d color = #t color", "#n bg = #t bg", "#n color = #t color",
            "#ta bg = #t bg", "#ta color = #t color", "#s bg < 0x707070", "#s color = #t color",
        ],
    )
    .with(default_skin),
    // the fields of a page have :valid, :invalid and :user-invalid as in Chromium (green: valid, red: invalid)
    probe(
        "form-validity.rfml",
        600.0,
        300.0,
        &[
            "#req bg = 0xff0000", "#req color = 0x000000", "#reqok bg = 0x008000", "#pat bg = 0x008000", "#email bg = 0xff0000", "#url bg = 0x008000", "#num bg = 0xff0000", "#step bg = 0x008000", "#short bg = 0x008000",
            "#cb bg = 0xff0000",
        ],
    )
    .then(type_in_fields),
    // a bound class on the root keeps the class of the scheme: the fields follow `color-scheme: dark` once the
    // binding drops `theme-light` (gap 612, the Litty port's probe; Chromium: 0x3b3b3b and 0x6b6b6b, white text)
    probe("612-bound-root-class-keeps-the-scheme.rfml", 600.0, 200.0, &["#t bg < 0x404040", "#t color > 0xc0c0c0", "#d bg = #t bg", "#d color = #t color", "#s bg < 0x707070", "#s color = #t color"])
        .with(light_theme)
        .then(theme_to_dark),
    // a checkbox and a radio have the margins of Chromium's built-in sheet (3px 3px 3px 4px, 3px 3px 0 5px)
    probe("checkbox-radio-margin.rfml", 500.0, 200.0, &["#cb x = 4", "#rd x = 25", "#cb2 x = 4", "#cb w = 13", "#rd h = 13", "#cb y = #rd y", "#cb y > 54.9", "#cb2 y > #cb bottom + 5.9"]),
    // type="email" and type="url" have the rules of HTML and Chromium; a stopped submit shows the message of the
    // first wrong field in a bubble under it (gap 613, the Litty port's probe)
    probe("613-email-and-url-rules.rfml", 600.0, 400.0, &["no warnings", "validation-bubble sx = #b sx", "validation-bubble sy > #b sy"]).then(email_and_url_rules),
    // A page's own `--accent` (here an RGB triple for rgb(var(--accent)))
    // is not read by the built-in checkbox: its theme variables are
    // --rf-*. No warning; the box keeps the light skin's accent.
    probe("562-checkbox-reads-page-accent.rfml", 200.0, 60.0, &["no warnings", "pixel 6 6 = 0x2f6fe0", "pixel 11 5 = 0x2f6fe0"]),
    // SVG files in url(): a mask (style attribute, class, data URL) and a
    // background draw the picture, as a PNG does; nothing else asks for the files
    probe(
        "svg-in-css-url.rfml",
        320.0,
        60.0,
        &[
            "no warnings",
            "pixel 30 30 = 0x00a000",
            "pixel 30 16 = 0xffffff",
            "pixel 12 12 = 0xffffff",
            "pixel 80 30 = 0x00a000",
            "pixel 80 16 = 0xffffff",
            "pixel 130 30 = 0x00a000",
            "pixel 113 30 = 0xffffff",
            "pixel 180 30 = 0x00a000",
            "pixel 162 12 = 0xffffff",
            "pixel 230 30 = 0x000000",
            "pixel 230 16 = 0xffffff",
            "pixel 280 30 = 0xff0000",
            "pixel 263 30 = 0xffffff",
        ],
    )
    .with(probe_files),
    // a finger that pulls down from a list at its top pans the drawer around it (Chromium: 300 -> 380, the list stays)
    probe("pan-around-scroller.rfml", 400.0, 600.0, &["#panel sy = 380", "#content sy = #list sy", "#list sy = 420"]).then(pull_panel),
    // a finger that starts on any element scrolls the page, and a card of a sideways list scrolls the list
    // (gap 533; Chromium: 185 from every box with its slop of 15 px, renderfi 190 with its 10 px)
    probe("533-touch-drag-from-any-element.rfml", 400.0, 800.0, &["#list sy = 0", "#rail sx = 0"]).then(drag_from_each),
    // a recognizer that claims a push up takes it from its list (gap 605; Chromium: the panel 300 -> 380, the list stays)
    probe("605-pan-claims-from-scroller.rfml", 400.0, 600.0, &["no warnings", "#panel h = 380", "#panel sy = 220", "#content sy = #list sy"]).then(push_panel),
    // a swipe that starts while the page still flings pans (gap 532): the touch stops the fling
    probe("532-swipe-during-fling.rfml", 400.0, 800.0, &["#swipe sx = -200"]).then(swipe_during_fling),
    // a flex: 1 item keeps its min-content width (Chromium 186, 190 + 190)
    probe("flex1-min-content-floor.rfml", 412.0, 300.0, &["#a x = 0", "#a w = 186", "#b x = 190", "#b w = 190"]),
    // a leading space of a text that is its own flex item collapses
    probe("flex-text-item-leading-space.rfml", 412.0, 300.0, &["#a w = #b w"]),
    // a span that holds only an inline svg keeps its line's strut (Chromium .e 40x48, .f 48 high)
    probe("inline-svg-strut.rfml", 1280.0, 400.0, &[".e w = 40", ".e h = 48", ".f h = 48"]),
    // spans next to each other in a block share a line; a leading space stays
    probe("spans-in-a-block-share-a-line.rfml", 412.0, 300.0, &[".b2 x = .a2 right", ".b2 y = .a2 y", ".b2 w = .b1 w", ".d h = .p h", ".b3 x = .a3 right", ".b3 w = .b1 w", ".t h = .p h"]),
    // width and height attributes give an img its ratio before it loads
    probe("img-size-attributes-ratio.rfml", 412.0, 400.0, &["#a rect = 0 0 145.6 145.6", "#b rect = 0 145.6 145.6 145.6"]),
    // gap 615: a replaced element with width: auto in a block takes its width from its height and
    // ratio (else its natural width), and auto margins center it; also with min and max sizes,
    // percentages, padding, in a line, absolute, in a grid (Chromium 2026-12-08, rects in the 300 px block)
    probe(
        "615-replaced-auto-width.rfml",
        400.0,
        2400.0,
        &[
            "#t rect = 78 0 144 72",
            "#u rect = 120.5 72 59 72",
            "#v rect = 78 144 144 72",
            "#n rect = 120 216 60 30",
            "#w rect = 100 246 100 50",
            "#mw rect = 125 296 50 25",
            "#hmw rect = 100 321 100 72",
            "#mh rect = 50 393 200 100",
            "#xh rect = 130 493 40 20",
            "#mnw rect = 105 513 90 45",
            "#mxwh rect = 130 558 40 30",
            "#pw rect = 75 588 150 75",
            "#pmw rect = 75 663 150 75",
            "#pb rect = 90 738 120 72",
            "#pc rect = 66 810 168 96",
            "#ua rect = 120.5 906 59 72",
            "#ub rect = 120.5 978 59 72",
            "#r rect = 0 1050 300 150",
            "#rh rect = 78 1200 144 72",
            "#ml rect = 156 1272 144 72",
            "#st rect = 0 1344 144 72",
            "#c1 rect = 0 1416 144 72",
            "#c2 rect = 0 1488 144 72",
            "#c3 rect = 0 1560 300 150",
            "#v1 rect = 0 1710 300 72",
            "#v2 rect = 0 1782 60 72",
            "#s1 rect = 0 1854 144 72",
            "#s2 rect = 0 1926 60 30",
            "#s3 rect = 0 1956 300 150",
            "#a1 rect = 0 2106 144 72",
            "#a2 rect = 110 2106 80 40",
            "#a3 rect = 241 2106 59 36",
            "#a4 rect = 100 2106 100 10",
            "#a5 rect = 0 2136 10 20",
            "#g1 rect = 0 2186 144 72",
            "#g2 rect = 0 2258 60 30",
            "#g3 rect = 0 2288 300 20",
            "#i1 rect = 0 2308 144 72",
            "#i2 x = 144",
            "#i2 w = 59",
            "#i2 h = 36",
        ],
    )
    .with(probe_files),
    // a z-index: -1 child of an isolated box paints over its background, also in a button
    probe("negative-z-in-button.rfml", 300.0, 300.0, &["top 80 60 = #pic1", "top 80 160 = #pic2"]),
    // an absolute img with z-index: 1 in a bare <show> is drawn (Chromium: the img at 9 9 34x34, red in its middle)
    probe("abs-z-in-show.rfml", 100.0, 60.0, &["#pic screen = 9 9 34 34", "pixel 26 26 = 0xff0000", "pixel 26 10 = 0xff0000", "pixel 12 26 = 0x000000", "top 26 26 = #pic"]).with(probe_files),
    // pre-line text sized to fit is as wide as its widest line
    probe("pre-line-fit-content.rfml", 412.0, 300.0, &["#h w = #h twide", "#h w < 390", "#h lines = 2", "#h mid = 206"]),
    // spans in a display: contents box flow in the paragraph's lines
    probe("spans-in-contents-box-flow.rfml", 300.0, 400.0, &["#p2 h = #p1 h", "#a2 x = #a1 x", "#b2 x = #b1 x", "#b2 w = #b1 w", "#c2 x = #c1 x", "#c2 w = #c1 w", "#p2 lines = #p1 lines"]),
    // spans of a bare <repeat> flow in the paragraph's lines
    probe("spans-of-repeat-in-paragraph.rfml", 300.0, 400.0, &["#p2 h = #p1 h", "#p2>.r:nth-child(1) x = #a1 x", "#p2>.r:nth-child(2) x = #b1 x", "#p2>.r:nth-child(2) w = #b1 w", "#p2>.r:nth-child(3) x = #c1 x"])
        .with(runs),
    // texts side by side in a flex or grid box are one item: no gap between them (gap 81; Chromium 63.08 for #a, #b, #c)
    probe("flex-text-run.rfml", 412.0, 400.0, &["#b w = #a w", "#c w = #a w", "#d w = #a w", "#e w = #a w"]).with(count),
    // the same beside an element: the run of text is one item, the element another
    probe("flex-text-run-beside-box.rfml", 412.0, 400.0, &["#g x = #a right + 20"]).with(count).open("gap 81: pieces of text beside an element in a flex box are items each"),
    // the box of an svg shape is its fill geometry (Chromium [8 8 184x184], [8 208 184x184])
    probe("svg-shape-box.rfml", 412.0, 500.0, &[".c1 screen = 8 8 184 184", ".c2 screen = 8 208 184 184"]),
    // page rules on the shapes inside an inline svg: display: none, a CSS
    // transform with transform-box: view-box (Chromium .hid [0 0 0x0], .mv
    // [20 40 20x20], .painted [60 60 20x20])
    probe("svg-css-rules.rfml", 412.0, 300.0, &[".hid screen = 0 0 0 0", ".mv screen = 20 40 20 20", ".painted screen = 60 60 20 20"]),
    // shapes in defs, clipPath and mask have zero boxes; a text's box is
    // its glyphs (the advance, the font's ascent and descent), anchored by
    // text-anchor, and its group goes around it and a rect (Chromium:
    // .bt [127.2 6 45.6x20], .beta [120 4 60x24]; the text's width and
    // height depend on the font: with renderfi's sans-serif (Noto Sans,
    // taller than Arial) the text reaches 1 px over the rect)
    probe(
        "svg-defs-text-box.rfml",
        412.0,
        300.0,
        &[".in-defs screen = 0 0 0 0", ".in-clip screen = 0 0 0 0", ".in-mask screen = 0 0 0 0", ".br screen = 120 4 60 24", ".bt smid = 150", ".bt sx > 120", ".bt sx < 135", ".bt sy > 2", ".bt sy < 8", ".bt sh > 16", ".bt sh < 26", ".beta sx = 120", ".beta sw = 60", ".beta sy = .bt sy"],
    ),
    // vector-effect: non-scaling-stroke from a page rule, as from an
    // attribute: a 3 px line on screen in a picture scaled by 0.1
    // (Chromium: rows 9 to 11 of both top edges are white; renderfi
    // covers 8.5 to 11.5, so rows 9 and 10 are white and 8 and 11 half)
    probe("svg-rule-vector-effect.rfml", 300.0, 140.0, &["pixel 60 9 = 0xffffff", "pixel 60 10 = 0xffffff", "pixel 60 14 = 0x444444", "pixel 180 9 = 0xffffff", "pixel 180 10 = 0xffffff", "pixel 180 14 = 0x444444"]),
    // transforms with calc() and var() move each box 100 px
    probe("transform-calc-var.rfml", 412.0, 500.0, &["#a sx = 110", "#b sx = 110", "#c sx = 110", "#d sx = 110", "#e sx = 110", "#f sx = 110", "#g sx = 110", "#h sx = 110", "#i sx = 110", "#j sx = 110"]),
    // words in a flex box that is a span lay out (gap 55)
    probe(
        "words-in-flex-span.rfml",
        412.0,
        700.0,
        &[
            "#a w = #a0 w + 36",
            "#c x = 16",
            "#c w = 280",
            "#c1 x = 16",
            "#c1 w > 40",
            "#c2 right = 296",
            "#c2 w > 80",
            "#d1 h > 10",
            "#d2 y = #d1 bottom",
            "#d2 w > 60",
            "#bs-name w = #bd-name w",
            "#bs-name h = #bd-name h",
            "#bs-name h > 100",
            "#bs-tag w = #bd-tag w",
            "#bs-tag h = #bd-tag h",
            "#bs-tag h > 40",
        ],
    ),
    // <address> is a block (Chromium 392 px wide at x 10, three lines)
    probe("address-element.rfml", 412.0, 300.0, &["#a x = 10", "#a y = 10", "#a w = 392", "#a lines = 3"]),
    // custom properties and colors from :where() rules
    // clip-path: polygon() with calc() in a point (the slant of the cast sheet tab)
    probe("clip-polygon-calc.rfml", 140.0, 140.0, &["no warnings", "pixel 40 20 = 0x000000", "pixel 120 9 = 0xffffff", "pixel 120 30 = 0x000000", "pixel 110 9 = 0x000000", "pixel 40 52 = 0x000000", "pixel 120 41 = 0xffffff", "pixel 120 62 = 0x000000", "pixel 110 41 = 0x000000", "pixel 40 84 = 0x000000", "pixel 120 73 = 0xffffff", "pixel 120 94 = 0x000000", "pixel 110 73 = 0x000000", "pixel 40 116 = 0x000000", "pixel 120 105 = 0xffffff", "pixel 120 126 = 0x000000", "pixel 110 105 = 0x000000"]),
    // an inline element's box is its border box: margins outside, the height of its own font's
    // content area (Chromium: 12.41 x 15 for the b)
    probe("inline-margin-box.rfml", 300.0, 300.0, &["#a h = #plain h", "#b h = #plain h", "#c h = #plain h", "#a w = #b w", "#b w = #c w + 1.56", "#c w < #c w + 6", "#b x = 0", "#c x = 0", "#d w = #plain w + 8", "#d h = #plain h + 6", "#e h = #plain h", "#e w = #plain w", "#f h = #plain h", "#g h > #plain h", "#g x = 0", "#g2 right = 100", "#k right = #kref right", "#g2 x = #gpre right + 11", "#g2 h > #plain h"]),
    // an absolute picture with insets and 100% sizes from a rule is no piece of a line when text
    // or an element is beside it: its box is the positioned holder's (Chromium: 64 x 64, gap 92)
    probe(
        "abs-img-with-sibling.rfml",
        600.0,
        200.0,
        &[
            "#a sx = #ha sx",
            "#a sy = #ha sy",
            "#a sw = 64",
            "#a sh = 64",
            "#b sx = #hb sx",
            "#b sy = #hb sy",
            "#b sw = 64",
            "#b sh = 64",
            "#c sx = #hc sx",
            "#c sy = #hc sy",
            "#c sw = 64",
            "#c sh = 64",
            "#d sx = #hd sx",
            "#d sy = #hd sy",
            "#d sw = 64",
            "#d sh = 64",
            "#e sx = #he sx",
            "#e sy = #he sy",
            "#e sw = 64",
            "#e sh = 64",
            "#f sx = #hf sx",
            "#f sy = #hf sy",
            "#f sw = 64",
            "#f sh = 64",
            "#g sx = #hg sx",
            "#g sy = #hg sy",
            "#g sw = 64",
            "#g sh = 64",
        ],
    )
    .with(probe_files),
    // an absolute picture sized in percent in a bare <show>: of the positioned div (Chromium 44 x 44, gap 94)
    probe("abs-pct-in-show.rfml", 300.0, 100.0, &["#i1 sx = #a1 sx + 2", "#i1 sy = #a1 sy + 2", "#i1 sw = 44", "#i1 sh = 44", "#i2 sx = #a2 sx + 2", "#i2 sy = #a2 sy + 2", "#i2 sw = 44", "#i2 sh = 44"]).with(probe_files),
    // an absolute box sized by its insets, or a picture of 100% x 100%, in a <show> among words (gap 94)
    probe("abs-inset-in-line.rfml", 300.0, 400.0, &["#a sx = 10", "#a sy = 10", "#a sw = 250", "#a sh = 180", "#c sx = 0", "#c sy = 200", "#c sw = 270", "#c sh = 150"]).with(probe_files),
    // a box whose children are all out of the flow (through shows or not) has no line box, no strut:
    // the avatar of litty's leaderboard, the two shows true and false in turn (gap 94)
    probe(
        "abs-only-line.rfml",
        300.0,
        300.0,
        &[
            "#r1 sx = #v1 sx",
            "#r1 sy = #v1 sy",
            "#r1 sw = 40",
            "#r1 sh = 40",
            "#s1 sx = #v1 sx",
            "#s1 sy = #v1 sy",
            "#t1 y = #v1 y",
            "#v1 h = 40",
            "#r2 sx = #v2 sx",
            "#r2 sy = #v2 sy",
            "#r2 sw = 40",
            "#r2 sh = 40",
            "#s2 sx = #v2 sx",
            "#s2 sy = #v2 sy",
            "#t2 y = #v2 y",
            "#v2 h = 40",
            "#r3 sx = #v3 sx",
            "#r3 sy = #v3 sy",
            "#r3 sw = 40",
            "#r3 sh = 40",
            "#s3 sx = #v3 sx",
            "#s3 sy = #v3 sy",
            "#t3 y = #v3 y",
            "#v3 h = 40",
            "#r4 sx = #v4 sx",
            "#r4 sy = #v4 sy",
            "#r4 sw = 40",
            "#r4 sh = 40",
            "#s4 sx = #v4 sx",
            "#s4 sy = #v4 sy",
            "#t4 y = #v4 y",
            "#v4 h = 40",
            "#p1 sx = #v1 sx",
            "#p1 sy = #v1 sy",
            "#p1 sw = 40",
            "#p1 sh = 40",
            "#p2 sx = #v2 sx",
            "#p2 sy = #v2 sy",
            "#p2 sw = 40",
            "#p2 sh = 40",
            "#n1 sx = #v1 sx + 2.5",
            "#n1 sy = #v1 sy + 2.5",
            "#n1 sw = 35",
            "#n1 sh = 35",
            "#n3 sx = #v3 sx + 2.5",
            "#n3 sy = #v3 sy + 2.5",
            "#n3 sw = 35",
            "#n3 sh = 35",
        ],
    )
    .with(probe_files),
    // -webkit-line-clamp over text in inline children (a span, a bold span): two lines (Chromium: 200 x 39.19; the tail is cut off)
    probe("clamp-inline-children.rfml", 300.0, 300.0, &["#d w = 200", "#d h = #one h * 2"]),
    // a mask with a calc() with a var(), clamp(), min(), max() in its size or position paints as one with px; its url() is relative to the stylesheet (gap 95)
    probe("mask-url-relative.rfml", 480.0, 80.0, &["no warnings", "pixel 10 10 = 0xffffff", "pixel 30 10 = 0x000000", "pixel 50 10 = 0xffffff", "pixel 10 30 = 0x000000", "pixel 90 10 = 0xffffff", "pixel 110 10 = 0x000000", "pixel 130 10 = 0xffffff", "pixel 90 30 = 0x000000", "pixel 170 10 = 0x000000", "pixel 190 10 = 0xffffff", "pixel 250 10 = 0xffffff", "pixel 270 10 = 0x000000", "pixel 290 10 = 0xffffff", "pixel 250 30 = 0x000000", "pixel 330 10 = 0xffffff", "pixel 350 10 = 0x000000", "pixel 370 10 = 0xffffff", "pixel 330 30 = 0x000000", "pixel 410 10 = 0xffffff", "pixel 430 10 = 0x000000", "pixel 450 10 = 0xffffff", "pixel 410 30 = 0x000000"]).with(probe_files),
    // a z-index that is a calc() with a var() counts: the box with 89 is over the one with 88 (gap 135)
    probe("z-index-calc-var.rfml", 200.0, 100.0, &["no warnings", "top 100 50 = #b", "pixel 100 50 = 0x008000", "pixel 10 10 = 0xff0000"]),
    probe("custom-property-in-where.rfml", 412.0, 200.0, &["#a color = #white color", "#b color = #white color", "#c color = #white color", "#d color = #white color", "#e color = #white color", "#red color < #white color"]),
    // textarea rows (6, and 2 by default) and cols, and a bound maxlength; the soft
    // keyboard attributes give no warning
    probe("form-attrs.rfml", 412.0, 600.0, &["no warnings", "#t h > #t2 h", "#t w = #t2 w", "#t3 w = 306", "#t3 h = 114", "#t4 w = 306", "#t4 h = 42", "#c w = 135", "#c h = 90", "#i2 w = #i w"]),
    // a date input bound with text={bind d} or value={bind d}: the date-picker takes it
    // (typing and picking: rf-widgets/tests/html.rs)
    probe("date-input-bind.rfml", 412.0, 300.0, &["no warnings", "#d w = 200", "#d2 w = 200"]).with(dates),
    // gap 592: a date input with the padding and border of a text input is as tall as one
    // (Chromium: the text field 280 x 50, the date field 280 x 52); a tap focuses the input,
    // not its inner field: the page's focus rules match the date field, never its inner part
    probe("592-date-text-input.rfml", 320.0, 200.0, &["no warnings", "#t w = 280", "#t h = 50", "#d w = 280", "#d h = 52"]).then(tap_date),
    // a ::before is no child for selectors: `.s > :not(.pic)` leaves it absolute over the box,
    // its gradient red at the bottom (Chromium: the ::before 280 x 160; gap 130)
    probe(
        "child-not-skips-before.rfml",
        300.0,
        300.0,
        &[".s::before rect = 0 0 280 160", "pixel 270 156 = 0xff0000", "pixel 270 10 = 0x222222", "pixel 140 40 = 0xff0000", "top 270 156 = #s", "#t bottom = 160", ".u::after color = #u color", "#u1 color > #u color", "#k1 color = #u1 color", "pixel 17 192 = 0x0000ff"],
    )
    .with(probe_files),
    // text, <br> and text in a grid or flex box are one anonymous item with two lines (Chromium: lines
    // at y 42 and 60 in the 120 px box); in a span the <br> breaks the line too (gap 131)
    probe("grid-br-text.rfml", 300.0, 700.0, &["#a lines = 2", "#bs lines = 2", "#c lines = 2", "#d lines = 2", "#es lines = 2", "#f lines = 2", "#bs mid = 80", "#bs h > 40", "#bs y > 140", "#bs bottom < 220", "#es h = #bs h"]),
    // three bubbles cut out of a rect by a mask (Chromium's pixels: white
    // in the front bubble, the page's blue outside the bubbles)
    probe("kindmark.rfml", 300.0, 170.0, KINDMARK),
    // the same with the mask's id and the rect's mask attribute written by
    // expressions (gap 110)
    probe("svg-bound-id.rfml", 300.0, 170.0, KINDMARK),
    // a grid span in a span that is a flex item: a block box of the item,
    // as wide as it (gap 111; Chromium 277 in all three rows)
    probe("grid-in-flex-item-span.rfml", 412.0, 400.0, &["#g1 w = 277", "#g2 w = 277", "#g3 w = 277", "#g1 x = 0", "#l1 h = #g1 h", "#l2 h = #g2 h", "#g1 y = #l1 y", "#g2 y = #l2 y"]),
    // the same for a flex span in a flex item span, a grid or flex span in a
    // grid item span, and in a flex row item with a width (Chromium)
    probe(
        "box-span-in-item-span.rfml",
        412.0,
        400.0,
        &["#l1 rect = 0 0 277 20", "#f1 rect = 0 0 277 20", "#l2 rect = 0 24 277 26", "#g2 rect = 3 27 271 20", "#l3 rect = 0 60 130 20", "#g3 rect = 0 60 130 20", "#l4 rect = 136 60 130 20", "#f4 rect = 136 60 130 20", "#l5 rect = 0 90 200 20", "#g5 rect = 0 90 200 20"],
    ),
    // (the probe scroll-shrink-fixed.rs of gap 112 scrolls and presses: it
    // is a test of its own, tests/scroll_clamp.rs)
    // an inline-flex or inline-grid box whose first child is a <show> that
    // shows nothing: its baseline is its first item's, as with no show
    // (gap 120; Chromium: each row as the row below it, 30 px up)
    probe(
        "inline-flex-show.rfml",
        412.0,
        400.0,
        &["#b1 y = #b2 y - 30", "#f1 y = #f2 y - 30", "#f1 h = #f2 h", "#f1 w = #f2 w", "#b3 y = #b4 y - 30", "#f3 y = #f4 y - 30", "#f3 h = #f4 h", "#f3 w = #f4 w"],
    ),
    // a path's `d` and an svg's `viewBox` bound to data: three black squares
    // in each box, as when written (gaps 170, 171; Chromium)
    probe("svg-bound-path.rfml", 400.0, 140.0, SQUARES).with(qr),
    // an empty span in a flex row with align-items: baseline: its bottom on
    // the words' baseline (gap 172; Chromium #dots [62.4 31 155x2], the
    // words at y 16; the exact baseline: tests/show_items.rs)
    probe("flex-baseline-empty.rfml", 300.0, 80.0, &["#dots h = 2", "#dots y > #a y + 10", "#dots bottom < #a bottom", "#a y = 16", "#b y = 16"]),
    // grid tracks that are calc() with a var(), also minmax() and repeat() with math (gap 191): columns 24, 32, 116, 96, 48
    probe("grid-track-calc.rfml", 316.0, 60.0, &["no warnings", "#bar x = 172", "#bar w = 96", "#bar right = 268"]),
    // -webkit-box-decoration-break is box-decoration-break: no warning, each line box has its own padding (gap 190)
    probe("webkit-box-decoration-break.rfml", 300.0, 200.0, &["no warnings"]),
    // `aria-modal` on a drawer's panel does not hold the pointer: a press
    // on the scrim beside the panel reaches the scrim (gap 181; Chromium,
    // document.elementFromPoint)
    probe("aria-modal-scrim.rfml", 300.0, 300.0, &["hit 150 50 = .scrim", "hit 150 250 = .ok"]),
    // an absolute box with `top: 0` in a parent that is not positioned (a
    // flex row, a block, an inline span): at the top of its containing
    // block, the nearest positioned ancestor (gap 180; Chromium: y 0, 200,
    // 400, right: 12)
    probe("abs-in-flex.rfml", 400.0, 600.0, &[".e1 y = 0", ".e2 y = 200", ".e3 y = 400", ".e1 right = 288", ".e2 right = 288", ".e3 right = 288", ".e1 h = 32"]),
    // an inline element followed by an inline-flex box: its box (and its
    // background) ends at its own letters (gap 182; Chromium: .b1 as wide
    // as .b2, .f1 right after .b1)
    probe("inline-b-before-inline-flex.rfml", 400.0, 120.0, &[".b1 w = .b2 w", ".b1 x = 0", ".f1 x < .b1 right + 1", ".f1 x > .b1 right - 1", ".who right < .f1 right + 1", ".who right > .f1 right - 1", "pixel 140 15 = 0xffffff", "pixel 50 15 = 0xffcc00"]),
    // a span with display: block in a span that is a flex item and does
    // not wrap (nowrap): as wide as that span (gap 183; Chromium: .name
    // 104.3, .ep 104.3 x 19.59)
    probe("block-in-flex-item-span.rfml", 300.0, 80.0, &[".ep w = .name w", ".ep x = .name x", ".ep y > .name y + 10"]),
    // a video whose poster is a binding shows the poster, like one with a
    // literal poster, cut by the video's object-fit (gap 290; Chromium:
    // the picture fills both boxes of 140 x 78.75, `cover`: the red band
    // of can.png is 70 px wide, from 35 px into the box)
    probe("video-bound-poster.rfml", 400.0, 120.0, &["pixel 48 47 = 0xff0000", "pixel 196 47 = 0xff0000", "pixel 110 47 = 0xff0000", "pixel 258 47 = 0xff0000"]).with(poster_pic),
    // a "more" tail on a line past a line clamp has its real size, below the box (gap 231; Chromium .t 52.13 x 16 at x 0, y 79.38)
    probe("clamp-tail-width.rfml", 300.0, 200.0, &["no warnings", "#d w = 200", "#t w > 40", "#t w < 70", "#t y > #d bottom"]),
    // the style of a use of a component with no node joins the style of
    // the root only when both are there: a style with no value adds no
    // `; ` and no warning (the port's ui/parts/pic.rfml with
    // style={item.art}; as the same spans written out in Chromium)
    probe("component-style-merge.rfml", 300.0, 200.0, &[".a color = 16711680", ".b color = 255", ".c color = 16711680", ".d color = 255", ".c h > .a h + 3", ".d h = .c h", ".b h = .a h"]).with(chip_styles),
    // a span made a centred fit-content block (display: block; width: fit-content; margin: 0 auto) in a
    // bare <show> between blocks is a block of its own, in the middle (Chromium: x 109.6, 80.7 wide in the
    // 300 px box, right under the heading, the list 24 px under it; gap 150)
    probe("show-block-span-centred.rfml", 300.0, 200.0, &["#r mid = 150", "#r w < 120", "#r y = #h bottom", "#l y = #r bottom + 24", "#l w = 300"]),
    // an inline span that starts with an inline svg has the svg in its box, and the text before it does
    // not take the svg's room (Chromium: .c x 23.25, 45.4 wide: the svg 12, its margin 4 and the words; gap 151)
    probe("inline-span-leading-svg.rfml", 300.0, 100.0, &["#c x > #s sx - 0.5", "#c x < #s sx + 0.5", "top 27 7 = #c", "#c w = #ref w + 16", "#c right = #d right"]),
    // an element with `hidden` (an input that is a widget too) is display: none: no line, no strut, no room
    // in a line (Chromium: #a, #b, #c 200 x 40; gap 200)
    probe("hidden-input.rfml", 300.0, 400.0, &["#a h = 40", "#b h = 40", "#c h = 40", "#boxA y = #a y", "#boxB y = #b y", "#d h = 40", "#e h = #f h", "#e2 x = #f2 x", "#e2 y = #e1 y", "#g1 w > 10"]),
    // a flex box whose only children are shows that are off, with spaces between them, has no items: 0 x 0,
    // centred in its row, as the box with no children (gap 291; Chromium: both 0 x 0 at y 18)
    probe("empty-flex-shows.rfml", 300.0, 100.0, &["#shows w = 0", "#shows h = 0", "#none h = 0", "#shows y = 18", "#none y = 18"]).with(shows_off),
    // a <show> holding a button in a preserve-3d parent keeps the 3D of
    // its children, shown or not (gap 300; Chromium: #b and #d turned,
    // 104.53 high at y 17.74 as #a and #c, each spine 6.94 wider than the
    // one before; the widths themselves differ: #a 3.34 in Chromium)
    probe("show-in-3d.rfml", 400.0, 200.0, &["#a sy = 17.74", "#a sh = 104.53", "#b sy = 17.74", "#b sh = 104.53", "#c sy = 17.74", "#c sh = 104.53", "#d sy = 17.74", "#d sh = 104.53", "#b sw = #a sw + 6.94", "#c sw = #b sw + 6.94", "#d sw = #c sw + 6.94"]),
    // an absolute box with `left: calc(<percent> + <length>)`, also with a
    // var(): placed by it, as by a plain percent (gap 271; Chromium: x
    // 137.7 in the 372 px box, right at 360)
    probe("abs-left-calc-pct-var.rfml", 400.0, 320.0, &[".a x = 137.703", ".b x = 137.703", ".c x = 137.703", ".a right = 360", ".c right = 360", "no warnings"]),
    // an inline-flex button with negative block margins and its label in
    // spans: the line is as high as the strut, the button's margin box on
    // its baseline (gap 272; Chromium: #wrap 24 high, #b's top at 11.5; boxes in
    // text stand on whole pixels)
    probe("inline-flex-negative-margin.rfml", 300.0, 120.0, &["#wrap h = 24", "#b y > 11", "#b y < 12.5", "#b h = 44"]),
    // a video whose poster is a binding shows the poster, like one with a
    // literal poster, cut by the video's object-fit (gap 290; Chromium:
    // the picture fills both boxes of 140 x 78.75, `cover`: the red band
    // of can.png is 70 px wide, from 35 px into the box)
    probe("video-bound-poster.rfml", 400.0, 120.0, &["pixel 48 47 = 0xff0000", "pixel 196 47 = 0xff0000", "pixel 110 47 = 0xff0000", "pixel 258 47 = 0xff0000"]).with(poster_pic),
    // a "more" tail on a line past a line clamp has its real size, below the box (gap 231; Chromium .t 52.13 x 16 at x 0, y 79.38)
    probe("clamp-tail-width.rfml", 300.0, 200.0, &["no warnings", "#d w = 200", "#t w > 40", "#t w < 70", "#t y > #d bottom"]),
    // the style of a use of a component with no node joins the style of
    // the root only when both are there: a style with no value adds no
    // `; ` and no warning (the port's ui/parts/pic.rfml with
    // style={item.art}; as the same spans written out in Chromium)
    probe("component-style-merge.rfml", 300.0, 200.0, &[".a color = 16711680", ".b color = 255", ".c color = 16711680", ".d color = 255", ".c h > .a h + 3", ".d h = .c h", ".b h = .a h"]).with(chip_styles),
    // gap 320: the style attribute's border-color over a sheet's `border: 2px solid`, which a
    // `border-top` rule elsewhere made the engine split into sides (Chromium: #a draws nothing)
    probe("320-inline-border-color-lost.rfml", 140.0, 80.0, &["pixel 32 9 = 0x000000", "pixel 96 9 = 0xff0000"]),
    // gap 363: a select with padding is as tall as an input with the same rule: its line,
    // the padding and the border (Chromium: 43 for both with Arial)
    probe("363-select-padding-height.rfml", 300.0, 200.0, &["#a h = #b h", "#c h = #b h", "#a w = 200", "#a h > 40"]),
    // gap 364: a select with width: 100% adds nothing to the min-content width of its
    // 1fr grid cell (a compressible form control): both cells are 184 wide, as in Chromium
    probe("364-grid-fr-input-pct-width.rfml", 420.0, 100.0, &["#a w = 184", "#b w = 184", "#c w = 184", "#d w = 184", "#d x = 204"]),
    // a bound text in an svg <text> is drawn with its value (gap 380; Chromium,
    // the 6 written in: both squares have a pink 6 cut out of them; the
    // second square is at x 84, after the space between the two)
    probe("380-svg-text-bound.rfml", 200.0, 100.0, &["no warnings", "pixel 5 5 = 0x000000", "pixel 89 5 = 0x000000", "pixel 29 40 = 0xed9ee5", "pixel 113 40 = 0xed9ee5", "pixel 40 30 = 0xed9ee5", "pixel 124 30 = 0xed9ee5"]).with(n_is_6),
    // the color attribute of an svg loses to any rule, as a presentation
    // attribute (gap 322; Chromium: #a rgb(255, 255, 255) from the rule,
    // #b rgb(120, 120, 120) from the attribute)
    probe("322-svg-color-attribute-beats-css.rfml", 60.0, 60.0, &["#a color = 16777215", "#b color = 7895160", "pixel 9 9 = 0xffffff", "pixel 9 27 = 0x787878"]),
    // an empty text (a bound value that is "") in an inline-flex box is no item: no gap after it (gap 321;
    // Chromium: #a 40 x 20, as #b with no text)
    // a flex or grid box with words and a ::before or ::after (static or absolute) is as wide as its words
    // and its padding: the words are an item (gap 616; Chromium: each box 32 wider than #ref, the words in
    // an inline-block; with a gap of 10 and a 6 px wide ::after, 48 wider)
    PROBE_616,
    // a grid text with words of its own and a ::after with text: two items, each in a row (gap 616, open:
    // renderfi lays them out as one line; Chromium: #d and #a 146.5 x 36, 32 wider than #ref)
    probe("616-grid-words-and-content.rfml", 400.0, 200.0, &["#d w = #ref w + 32", "#d h = 36", "#a w = #ref w + 32", "#a h = 36"])
        .open("616: a grid text with words and generated text"),
    probe("321-empty-text-flex-item.rfml", 300.0, 80.0, &["#a w = 40", "#a h = 20", "#b w = 40"]),
    // an absolute span that holds only an inline-flex chip is as high as the chip, the chip at its top
    // (gap 360; Chromium: #a and #c [14 14 31.39x26])
    probe("360-abs-span-inline-flex-line.rfml", 300.0, 200.0, &["#c h = 26", "#a h = 26", "#c y = #a y", "#a y = 14"]),
    // an absolute chip after a block is drawn also when a <show> (off or on) follows it (gap 361; Chromium:
    // the three chips are white over the grey blocks)
    probe("361-show-after-block-hides-line.rfml", 300.0, 330.0, &["pixel 20 20 = 0xffffff", "pixel 20 128 = 0xffffff", "pixel 20 236 = 0xffffff", "pixel 150 60 = 0x333333"]),
    // a one-line clamp keeps the whole line when the "..." fits after it (gap 403)
    probe("403-line-clamp-ellipsis-cut.rfml", 340.0, 80.0, &["no warnings", "#a w = 295.36", "#a lines = 1"]),
    // text-wrap: pretty moves the breaks of the last lines (gap 401); here with the default font: the lines are as many as the plain ones
    probe("401-text-wrap-pretty.rfml", 400.0, 500.0, &["no warnings", "#t w = 380", "#p w = 380"]),
    // blocks in a <repeat> with inline content after them stay blocks: the inline content is a line of its
    // own after them, and the first block's margin collapses through its parent (gap 400; Chromium: #a
    // [0 16 140x92], #cta at y 88; the height of the last line depends on the font: renderfi's is 2 px
    // deeper under the baseline)
    // a form control has its own font: not the parent's size, line height, weight, style, letter spacing or case
    // (gap 617; Chromium: font-size 13.3333, line-height normal, display inline-block also for `display: inline`;
    // #b and #c 15 high in a paragraph with line-height 1.6)
    probe(
        "617-form-control-font-reset.rfml",
        700.0,
        400.0,
        &[
            "#x1 fs = 13.3333", "#x2 fs = 13.3333", "#x3 fs = 13.3333", "#x4 fs = 13.3333", "#x5 fs = 13.3333",
            "#x1 w = #y1 w", "#x1 h = #y1 h", "#x2 w = 100", "#x2 h = 30", "#x3 w = #y3 w", "#x3 h = #y3 h",
            "#x4 w = #y4 w", "#x4 h = #y4 h", "#x5 w = #y5 w", "#x5 h = #y5 h",
            "#b fs = 13", "#b h < 20", "#c h < 20", "#b h = #c h",
        ],
    ),
    // a button with display: flex, block or grid is as wide as its content, and the line of a span after it (or
    // before it) has the strut: the paragraph's line height (gap 591; Chromium: each button 37.34 wide, #a1 to
    // #a4 50 high, #b2 at y 74, #a5 and #a6 26, #a7 24, #s1 at y 33; the button's width depends on the font)
    probe(
        "591-button-then-inline-span.rfml",
        400.0,
        300.0,
        &[
            "#b1 w < 60",
            "#b1 w = #b5 w",
            "#b2 w = #b5 w",
            "#b3 w = #b5 w",
            "#b4 w = #b5 w",
            "#b6 w = #b5 w",
            "#b1 h = 26",
            "#a1 h = 50",
            "#a2 h = 50",
            "#b2 y = 74",
            "#a3 h = 50",
            "#a4 h = 50",
            "#a5 h = 26",
            "#a6 h = 26",
            "#a7 h = 24",
            "#s1 y > 31",
            "#s1 y < 34",
        ],
    ),
    // two full-width inline-flex buttons with no space between them are two lines (gap 602, the port's probe;
    // Chromium: #f [0 0 300x80], #b2 [0 40 300x40], #g [0 160 300x48], #s2 [0 184 180x20])
    probe(
        "602-adjacent-inline-flex-wrap.rfml",
        400.0,
        300.0,
        &[
            "#f rect = 0 0 300 80",
            "#b1 rect = 0 0 300 40",
            "#b2 rect = 0 40 300 40",
            "#h h = 80",
            "#b4 x = 0",
            "#g rect = 0 160 300 48",
            "#s1 rect = 0 160 180 20",
            "#s2 rect = 0 184 180 20",
        ],
    ),
    // a line breaks before and after an atomic inline also with no space there: inline-blocks next to
    // each other and next to letters, icons, nowrap (gap 602; Chromium: see the file; the lines of icons
    // depend on the font)
    probe(
        "602-atomic-inline-breaks.rfml",
        400.0,
        600.0,
        &[
            "#f h = 80",
            "#b1 rect = 0 0 300 40",
            "#b2 rect = 0 40 300 40",
            "#g h = 80",
            "#c2 x = 0",
            "#c2 y = #c1 bottom",
            "#t2 x = 0",
            "#t3 x = 0",
            "#t h = 60",
            "#t2 y = #t1 bottom",
            "#t3 y = #t2 bottom",
            "#u h = 40",
            "#u1 x = 0",
            "#u1 y = #u y + 20",
            "#v h = 40",
            "#v1 x = 0",
            "#v1 y = #v y",
            "#n h = 20",
            "#n2 x = 60",
            "#n3 x = 120",
            "#n2 y = #n1 y",
            "#n3 y = #n1 y",
            "#i2 x = 32",
            "#i3 x = 64",
            "#i4 x = 0",
            "#i5 x = 32",
            "#i2 y = #i1 y",
            "#i4 y > #i1 bottom - 0.01",
            "#i5 y = #i4 y",
            "#p h = 40",
            "#p1 x = 0",
            "#p1 y = #p y + 20",
            "#p lines = 2",
            "#q h = 40",
            "#q2 x = 0",
            "#q2 y = #q1 bottom",
        ],
    ),
    // a run with no words in it is a line too: empty inline-blocks, pictures, a mix; two 40 px boxes on
    // a line of 100 px, a space of the font between them where the markup has white space, the line
    // 40 px and the strut under the baseline (gap 602; Chromium: see the file; the line is 45 px there,
    // the space 4.45 px)
    probe(
        "602-wordless-inline-line.rfml",
        400.0,
        600.0,
        &[
            "#a y = 0",
            "#a1 rect = 0 0 40 40",
            "#a2 rect = 40 0 40 40",
            "#a3 x = 0",
            "#a3 y > 43",
            "#a3 y < 46",
            "#a h > 86",
            "#a h < 92",
            "#s y = #a bottom",
            "#s1 x = 0",
            "#s2 x > 43",
            "#s2 x < 46",
            "#s2 y = #s1 y",
            "#s3 x = 0",
            "#s3 y > #s1 bottom + 3",
            "#s3 y < #s1 bottom + 6",
            "#s h = #a h",
            "#c h = #a h",
            "#c2 x = 40",
            "#c2 y = #c1 y",
            "#c3 x = 0",
            "#c3 y > #c1 bottom + 3",
            "#m h = #a h",
            "#m2 x = 40",
            "#m2 y = #m1 y",
            "#m3 x = 0",
            "#m3 y > #m1 bottom + 3",
            "#x h = #a h",
            "#x2 x = 40",
            "#x2 y = #x1 y",
            "#x3 x = 0",
            "#x3 y > #x1 bottom + 3",
            "#e h = 0",
            "#z h = 0",
            "#z y = #e y",
            "#o y = #e y",
            "#o h > 43",
            "#o h < 46",
            "#o1 y = #o y",
            "#o1 x = 0",
            "#o1 w = 40",
        ],
    ),
    // white space next to a template that shows nothing (a false `<show>`, an empty `<repeat>`, nested
    // ones; in block, flex and grid containers) collapses as if the template were not there: no line
    // (gap 608, the port's probe; Chromium: the page with those parts left out)
    probe(
        "608-space-after-a-false-show.rfml",
        400.0,
        800.0,
        &[
            "#a rect = 8 8 56 56",
            "#d rect = 8 72 56 56",
            "#c rect = 8 136 56 56",
            "#e rect = 8 200 56 56",
            "#g rect = 8 264 56 56",
            "#n rect = 8 328 56 56",
            "#fl rect = 8 392 20 56",
            "#gd rect = 8 456 56 56",
            "#bl rect = 8 520 56 56",
            "#w x = 8",
            "#w y = 584",
            "#p rect = 8 648 56 56",
        ],
    )
    .with(no_rows),
    // collapsible white space next to a block with `height: 100%` makes no line box: the block takes the
    // full height of its container; before it, after it, between blocks, after a newline, a picture, two
    // empty spans; in a flex and a grid container the white space is no item; an inline-block and a block
    // beside words (gap 607, the port's probe; Chromium: the boxes below)
    probe(
        "607-block-then-space-percent-height.rfml",
        400.0,
        800.0,
        &[
            "#a rect = 8 8 56 56",
            "#pa rect = 8 8 56 56",
            "#b rect = 8 72 56 56",
            "#pb rect = 8 72 56 56",
            "#c rect = 8 136 56 56",
            "#pc rect = 8 136 56 56",
            "#d rect = 8 200 56 56",
            "#e1 rect = 8 264 56 56",
            "#e2 rect = 8 320 56 56",
            "#n rect = 8 328 56 56",
            "#pn rect = 8 328 56 56",
            "#i rect = 8 392 56 56",
            "#cf rect = 8 456 56 56",
            "#fl rect = 8 456 0 56",
            "#gr rect = 8 520 56 28",
            "#m rect = 8 584 56 56",
            "#ib rect = 8 648 20 56",
            "#y rect = 8 712 56 56",
        ],
    ),
    probe("400-inline-after-blocks-wraps-them.rfml", 300.0, 200.0, &["#a x = 0", "#a y = 16", "#a w = 140", "#a h > 91.9", "#a h < 95", "#cta y = 88", "#cta h = 20"]).with(story_rows),
    // a box moved by a transform counts where it is drawn in the scroll width (gap 531; Chromium: #page
    // scrollWidth 400, scrollHeight 2040)
    probe("531-transform-in-scroll-width.rfml", 400.0, 400.0, &["#page scrollw = 400", "#page scrollh = 2040", "#hit sx = 353.5"]),
    // what else goes into the scroll size (gap 531; the values of Chromium, see the file)
    probe(
        "531-scrollable-overflow-parts.rfml",
        400.0,
        1100.0,
        &[
            "#absend scrollw = 300",
            "#absend scrollh = 200",
            "#flowpad scrollw = 320",
            "#flowpad scrollh = 220",
            "#inflowx scrollw = 260",
            "#inflowx scrollh = 100",
            "#clip scrollw = 200",
            "#clip scrollh = 100",
            "#clip2 scrollw = 200",
            "#clip2 scrollh = 100",
            "#fixed scrollw = 200",
            "#fixed scrollh = 100",
            "#vis scrollw = 500",
            "#vis scrollh = 300",
            "#rot scrollw = 200",
            "#rot scrollh = 160",
            "#menu scrollw = 393",
            "#sheet scrollw = 368",
            "#sheet scrollh = 100",
        ],
    ),
    // an absolute box whose containing block is above a box with `overflow: hidden` is not clipped by that
    // box (gap 560; Chromium: the red circle shows at the left of the row, and a press there reaches it)
    probe("560-abs-child-clipped-by-overflow-parent.rfml", 400.0, 120.0, &["pixel 44 40 = 0xff0000", "top 44 40 = #n", "hit 44 40 = #n"]),
    // the clip chain: which boxes clip which (gap 560; the values of Chromium, see the file). #sc is scrolled
    // by 50 px: the green band of #tall moves up to y 480, #e7 stays at y 490.
    probe(
        "560-clip-chain.rfml",
        400.0,
        600.0,
        &[
            "pixel 25 25 = 0xff0000",
            "top 25 25 = #e1",
            "hit 25 25 = #e1",
            "pixel 25 105 = 0xeeeeee",
            "pixel 25 185 = 0xeeeeee",
            "pixel 25 265 = 0xff0000",
            "hit 25 265 = #e4",
            "pixel 25 345 = 0xeeeeee",
            "pixel 25 425 = 0xff0000",
            "hit 25 425 = #e6",
            "#sc scrollw = 100",
            "#sc scrollh = 200",
            "pixel 150 485 = 0x00a000",
            "pixel 150 535 = 0xffffff",
            "pixel 265 505 = 0xff0000",
            "pixel 265 460 = 0xeeeeee",
            "top 265 505 = #e7",
            "hit 265 505 = #e7",
        ],
    )
    .then(scroll_sc),
    // SVG filters, `filter: url(#id)` and `backdrop-filter: url(#id)`
    // (Chromium 155, `--headless=new --screenshot`): soft paint is checked
    // within a few steps per channel, noise by its mean
    probe("svg-filter-drop-shadow.rfml", 400.0, 160.0, &["no warnings", "pixel 60 60 ~ 0x2260c0 3", "pixel 100 96 ~ 0x8c8c8c 6", "pixel 156 96 ~ 0x979797 8", "pixel 156 60 ~ 0x8c8c8c 6", "pixel 146 101 ~ 0xb9b9b9 10", "pixel 160 100 ~ 0xcbcbcb 10", "pixel 40 95 ~ 0xd3d3d3 10", "pixel 290 60 ~ 0x2260c0 3", "pixel 290 96 ~ 0xff7575 6", "pixel 346 96 ~ 0xff8282 8", "pixel 230 95 ~ 0xffcbcb 10", "pixel 346 40 ~ 0xffcdcd 10"]),
    probe("svg-filter-duotone.rfml", 400.0, 100.0, &["no warnings", "pixel 2 20 ~ 0x1c1b65 3", "pixel 50 20 ~ 0x533952 3", "pixel 100 20 ~ 0x8c593f 3", "pixel 150 20 ~ 0xc6792c 3", "pixel 197 20 ~ 0xfc971a 3", "pixel 220 20 ~ 0x6f4949 3", "pixel 260 20 ~ 0x8c593f 3", "pixel 300 20 ~ 0x895740 3", "pixel 2 70 ~ 0x5858aa 3", "pixel 50 70 ~ 0x6a63a7 3", "pixel 100 70 ~ 0x947e9c 3", "pixel 150 70 ~ 0xc7a286 3", "pixel 197 70 ~ 0xfcc95c 3", "pixel 220 70 ~ 0x8f7a9e 3", "pixel 260 70 ~ 0x9c8499 3", "pixel 300 70 ~ 0x97809b 3", "pixel 360 20 = 0xffffff"]),
    probe("svg-filter-goo.rfml", 400.0, 140.0, &["no warnings", "pixel 70 70 ~ 0xe0326a 3", "pixel 138 70 ~ 0xe0326a 3", "pixel 104 70 ~ 0xdf3269 3", "pixel 104 55 = 0xffffff", "pixel 104 48 = 0xffffff", "pixel 270 70 ~ 0x3260e0 3", "pixel 238 70 = 0xffffff", "pixel 210 70 = 0xffffff", "pixel 180 70 = 0xffffff", "pixel 70 42 ~ 0xe0326a 3", "pixel 70 38 = 0xffffff", "pixel 300 70 = 0xffffff"]),
    probe("svg-filter-fe-image-element.rfml", 400.0, 260.0, &["no warnings", "pixel 45 40 = 0x00a000", "pixel 25 40 = 0xffffff", "pixel 65 40 = 0xffffff", "pixel 100 100 = 0xffffff", "pixel 285 70 = 0x00a000", "pixel 245 40 = 0xffffff", "pixel 305 70 = 0xffffff", "pixel 70 190 = 0xff0000", "pixel 70 165 = 0xffffff", "pixel 325 210 = 0x00a000", "pixel 305 205 = 0xffffff", "pixel 245 165 = 0xffffff"]),
    probe("svg-filter-user-space.rfml", 300.0, 150.0, &["no warnings", "pixel 105 55 = 0xffffff", "pixel 115 65 = 0x00ff00", "pixel 155 85 = 0x00ff00", "pixel 165 95 = 0xffffff", "pixel 25 25 = 0xffffff"]),
    // an element that holds only text clips its own text with `overflow: hidden` or `auto`, as a div does
    // (Chromium: right of each box the page is white)
    probe("text-element-clips-its-text.rfml", 300.0, 200.0, &["mean 10 10 60 20 ~ 0xff0000 2", "mean 75 12 120 16 ~ 0xffffff 2", "mean 75 42 120 16 ~ 0xffffff 2", "mean 75 72 120 16 ~ 0xffffff 2", "mean 75 102 120 16 ~ 0xffffff 2"]),
    // an empty input sits on the baseline as one with text (Chromium: #a and #b at y 8, 21 high)
    probe("empty-input-baseline.rfml", 300.0, 100.0, &["#a y = #b y", "#a h = #b h"]),
    // a brace in the text of an HTML page is text (Chromium: #a as wide as #b, #c as #d)
    probe("html-braces-are-text.rfml", 400.0, 200.0, &["no warnings", "#a w = #b w", "#c w = #d w", "#a w > 100", "#e w > 30"]),
    // a class that adds a transition and the new value in one update starts that transition (Chromium:
    // #a [50 0], #b [0 30], #c [50 60] at 50 ms of 100 ms)
    probe("transition-added-with-the-value.rfml", 300.0, 200.0, &["#a sx = 50", "#a sy = 0", "#b sx = 0", "#b sy = 30", "#c sx = 50", "#c sy = 60"]).with(classes_before).then(classes_change),
    // `min-width: max-content` wins over `max-width`, and the max-content size is not cut by the box's
    // own max (Chromium: 238 wide, 248 with the padding)
    probe("abs-min-max-content-beats-max-width.rfml", 400.0, 200.0, &["#a rect = 0 0 238 10", "#b rect = 0 20 248 10", "#c rect = 0 40 238 10", "#d rect = 0 60 238 10", "#f rect = 0 80 238 10"]),
    // gap 88: the static place of an absolute box in a button follows the button's `text-align`
    // (Chromium: .a [0 50], .b [100 0], .c [216 50])
    probe("abs-static-in-left-button.rfml", 300.0, 200.0, &[".a x = 0", ".a y = 50", ".b x = 100", ".b y = 0", ".c x = 216", ".c y = 50", "#s x = 7", "#t x = 173"]),
    // an absolute box placed against a grid or flex box above its parent: the alignment between both
    // insets, a percent of the containing block, no clip by the parent (Chromium, see the file)
    probe(
        "abs-both-insets-in-far-block.rfml",
        400.0,
        400.0,
        &["#a rect = 140 190 40 20", "#b rect = 20 40 150 10", "#c rect = 270 70 30 10", "#d rect = 270 260 40 20", "#e rect = 10 220 75 50", "pixel 160 200 = 0xff0000", "top 160 200 = #a", "pixel 100 45 = 0x0000ff"],
    ),
    PROBE_619,
    probe("svg-filter-liquid-glass.rfml", 440.0, 200.0, &["no warnings", "pixel 10 10 = 0x1040a0", "pixel 30 100 = 0xf0c020", "pixel 50 100 = 0xf0c020", "pixel 70 100 = 0xf0c020", "pixel 90 100 = 0x1040a0", "pixel 100 100 = 0xf0c020", "pixel 110 100 = 0xf0c020", "pixel 130 100 = 0x1040a0", "pixel 150 100 = 0x1040a0", "pixel 170 100 = 0x1040a0", "pixel 175 100 = 0x1040a0", "mean 20 40 160 120 ~ 0x7d7e62 4", "mean 240 40 160 120 ~ 0x949674 4", "mean 250 50 60 40 ~ 0x949572 6", "mean 330 110 60 40 ~ 0x788581 6"]),
    // gap 618: `display: table` on one element is a block-level box as wide as its content (shrink-to-fit),
    // also on a span; auto margins center it; wide content caps it at the room; `inline-table` sits in a
    // line (Chromium, see the file)
    probe(
        "618-display-table-shrinks.rfml",
        400.0,
        600.0,
        &[
            "#t rect = 141.5 50 71 23",
            "#after y = 89",
            "#d rect = 141.5 129 71 23",
            "#after2 y = 168",
            "#b rect = 138.5 208 77 29",
            "#x rect = 254 253 100 15",
            "#m rect = 94 268 166 28",
            "#w rect = 0 312 354 28",
            "#mw rect = 44 356 266 28",
            "#wt x = 0",
            "#wt y = 400",
            "#wt w = 354",
            "#wt lines > 1",
            "#it w = 71",
            "#it h = 23",
            "#it y = #p y",
            "#it x > 20",
            "#its x = 0",
            "#its w = 59",
            "#its h = 19",
        ],
    ),
    probe("svg-filter-liquid-glass.rfml", 440.0, 200.0,&["no warnings", "pixel 10 10 = 0x1040a0", "pixel 30 100 = 0xf0c020", "pixel 50 100 = 0xf0c020", "pixel 70 100 = 0xf0c020", "pixel 90 100 = 0x1040a0", "pixel 100 100 = 0xf0c020", "pixel 110 100 = 0xf0c020", "pixel 130 100 = 0x1040a0", "pixel 150 100 = 0x1040a0", "pixel 170 100 = 0x1040a0", "pixel 175 100 = 0x1040a0", "mean 20 40 160 120 ~ 0x7d7e62 4", "mean 240 40 160 120 ~ 0x949674 4", "mean 250 50 60 40 ~ 0x949572 6", "mean 330 110 60 40 ~ 0x788581 6"]),
];

/// A press outside the modal dialog of dialog-press-outside.rfml: it stays open.
fn press_outside_dialog(ui: &mut Ui, size: (f32, f32)) {
    use renderfi::PointerPhase::{Down, Up};
    let mut acts = touch(ui, size, Down, 2.0, 2.0);
    acts.extend(touch(ui, size, Up, 2.0, 2.0));
    assert!(!acts.iter().any(|a| a.event == "close"), "a press outside closes the dialog: {acts:?}");
}

/// Typing in form-validity.rfml: "12" into #pat is valid at once (no
/// :user-invalid while it has the focus); #req typed in and emptied shows
/// :user-invalid only once the focus left it.
fn type_in_fields(ui: &mut Ui, (w, h): (f32, f32)) {
    let key = |key| renderfi::Input::Key { key, pressed: true, mods: renderfi::Modifiers::default() };
    let (pat, req) = (node(ui, "#pat").unwrap(), node(ui, "#req").unwrap());
    ui.focus(Some(pat));
    ui.input(key(renderfi::Key::End));
    ui.input(key(renderfi::Key::Backspace));
    ui.input(key(renderfi::Key::Backspace));
    ui.input(renderfi::Input::Text("12".into()));
    ui.update(w, h);
    assert!(ui.matches(pat, ":valid").unwrap() && !ui.matches(pat, ":invalid").unwrap(), "#pat turns valid as the user types");
    ui.focus(Some(req));
    ui.input(renderfi::Input::Text("a".into()));
    ui.update(w, h);
    assert!(ui.matches(req, ":valid").unwrap(), "#req with text is valid");
    ui.input(key(renderfi::Key::Backspace));
    ui.update(w, h);
    assert!(ui.matches(req, ":invalid").unwrap() && !ui.matches(req, ":user-invalid").unwrap(), "no :user-invalid while the user is in the field");
    ui.focus(Some(pat));
    ui.update(w, h);
    assert!(ui.matches(req, ":user-invalid").unwrap(), "#req shows :user-invalid once the user left it");
    assert!(!ui.matches(node(ui, "#email").unwrap(), ":user-invalid").unwrap(), "a field the user did not touch is not :user-invalid");
}

/// The default skin and `theme` of 612-bound-root-class-keeps-the-scheme.rfml.
fn light_theme(ui: &mut Ui) {
    default_skin(ui);
    ui.set_data("theme", "theme-light");
}

/// The root's class: light with `theme-light` (the class of the scheme
/// beside it), then dark when the binding writes "" (and only `dark`),
/// light again, and dark at the end.
fn theme_to_dark(ui: &mut Ui, (w, h): (f32, f32)) {
    let root = node(ui, "html").unwrap();
    let class = |ui: &Ui| ui.get(root, "class").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    assert_eq!(class(ui), "theme-light light");
    for (theme, want, scheme) in [("", "dark", "dark"), ("theme-light", "theme-light light", "light"), ("", "dark", "dark")] {
        ui.set_data("theme", theme);
        for _ in 0..3 {
            ui.update(w, h);
        }
        assert_eq!(class(ui).split_whitespace().collect::<Vec<_>>().join(" "), want, "theme {theme:?}");
        assert_eq!(ui.computed_text(root, "color-scheme").as_deref(), Some(scheme), "theme {theme:?}");
    }
}

/// The default skin of rf-widgets (it gives `input` and `textarea` their look).
fn default_skin(ui: &mut Ui) {
    rf_widgets::skin::set(ui, rf_widgets::skin::Skin::Default).unwrap();
}

/// A click in the middle of `#n` and of the narrow `#w` of
/// number-input-default-width.rfml: it starts typing (the editor shows,
/// with the number), and the value stays.
fn click_number_text(ui: &mut Ui, (w, h): (f32, f32)) {
    let mut widgets = rf_widgets::Widgets::new(ui).unwrap();
    for sel in ["#n", "#w"] {
        let n = node(ui, sel).unwrap();
        let r = ui.layout(n).unwrap().rect;
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        let left = renderfi::PointerButton::Primary;
        for event in [renderfi::Input::PointerMove { x, y }, renderfi::Input::PointerDown { x, y, button: left, mods: renderfi::Modifiers::default() }, renderfi::Input::PointerUp { x, y, button: left }] {
            widgets.input(ui, event);
            ui.update(w, h);
            widgets.frame(ui);
        }
        assert_eq!(rf_widgets::number::value(ui, n), 5.0, "{sel}: a click on the text changes no value");
        assert_eq!(rf_widgets::number::editor_text(ui, n).as_deref(), Some("5"), "{sel}: a click on the text starts typing");
        // (Escape: the field shows its number again)
        widgets.input(ui, renderfi::Input::Key { key: renderfi::Key::Escape, pressed: true, mods: renderfi::Modifiers::default() });
        ui.update(w, h);
        widgets.frame(ui);
    }
}

/// The shown numbers of number-input-value-text.rfml: as written, not with
/// three digits after the point, and not shortened (`2.50`).
fn number_texts(ui: &mut Ui, _: (f32, f32)) {
    for (sel, want) in [("#n number-value", "5"), ("#q number-value", "0.25"), ("#z number-value", "2.50")] {
        let n = node(ui, sel).unwrap();
        assert_eq!(ui.get(n, "text").unwrap().as_str(), Some(want), "{sel}");
        // (the text starts at the padding: 1 px border and 4 px padding)
        let field = ui.context().node(n).unwrap().parent.unwrap();
        assert_eq!(ui.layout(n).unwrap().rect.x, ui.layout(field).unwrap().rect.x + 5.0, "{sel} starts at the padding");
    }
    // the form sends the value as written too
    let form = node(ui, "#form").unwrap();
    assert_eq!(ui.form_data(form), [("z".to_string(), "2.50".to_string())]);
}

/// The thumb of `#range` in 604-checkbox-range-box.rfml moves in the
/// content box (inside the 2 px border and the 10 px padding), as in
/// Chromium, at the lowest and at the highest value.
fn range_thumb_in_content(ui: &mut Ui, (w, h): (f32, f32)) {
    let range = node(ui, "#range").unwrap();
    let r = ui.layout(range).unwrap().rect;
    let (left, top, right, bottom) = (r.x + 12.0, r.y + 12.0, r.x + r.width - 12.0, r.y + r.height - 12.0);
    for (value, at_end) in [(0.0, false), (100.0, true)] {
        rf_widgets::slider::set_value(ui, range, value).unwrap();
        ui.update(w, h);
        let thumb = node(ui, "#range slider-thumb").unwrap();
        let t = ui.layout(thumb).unwrap().rect;
        assert!(t.x >= left - 0.01 && t.x + t.width <= right + 0.01 && t.y >= top - 0.01 && t.y + t.height <= bottom + 0.01, "value {value}: the thumb {t:?} is inside the content box {left} {top} {right} {bottom}");
        let edge = if at_end { t.x + t.width - right } else { t.x - left };
        assert!(edge.abs() < 0.01, "value {value}: the thumb {t:?} touches the end of the content box {left}..{right}");
    }
}

/// Enter in each first field of implicit-submission.rfml: a submit only in
/// the forms with one field that blocks implicit submission, or a submit
/// button.
fn enter_without_a_button(ui: &mut Ui, size: (f32, f32)) {
    enter_and_expect(ui, size, &[("#one", Some("one")), ("#a1", None), ("#c1", Some("three")), ("#n1", None), ("#b1", Some("five"))]);
}

/// Focus each field, press Enter, and check the submit it sends.
fn enter_and_expect(ui: &mut Ui, (w, h): (f32, f32), cases: &[(&str, Option<&str>)]) {
    for &(sel, want) in cases {
        let field = node(ui, sel).unwrap();
        ui.focus(Some(field));
        ui.update(w, h);
        let mut a = ui.input(renderfi::Input::Key { key: renderfi::Key::Enter, pressed: true, mods: renderfi::Modifiers::default() });
        a.extend(ui.input(renderfi::Input::Key { key: renderfi::Key::Enter, pressed: false, mods: renderfi::Modifiers::default() }));
        ui.update(w, h);
        a.extend(ui.take_actions());
        let sent: Vec<&str> = a.iter().filter(|a| a.event == "submit").map(|a| &*a.name).collect();
        assert_eq!(sent, want.into_iter().collect::<Vec<_>>(), "Enter in {sel}: {a:?}");
    }
}

/// Enter in `#email` of 603-form-submit-email-type-warns.rfml: the form's submit.
fn submit_email(ui: &mut Ui, (w, h): (f32, f32)) {
    let email = node(ui, "#email").unwrap();
    ui.focus(Some(email));
    let a = ui.input(renderfi::Input::Key { key: renderfi::Key::Enter, pressed: true, mods: renderfi::Modifiers::default() });
    assert!(a.iter().any(|a| &*a.name == "go" && a.event == "submit"), "{a:?}");
    ui.update(w, h);
}

/// Enter in each field of 611-enter-past-a-disabled-submit.rfml: no
/// submit past a disabled default button; a submit in the other forms.
fn enter_in_each_form(ui: &mut Ui, size: (f32, f32)) {
    enter_and_expect(ui, size, &[("#f", None), ("#f2", Some("sent2")), ("#f3", Some("sent3"))]);
}

/// The fields of 613-email-and-url-rules.rfml are valid as in Chromium;
/// Enter in #a stops the submit at #b, with Chromium's message under it.
fn email_and_url_rules(ui: &mut Ui, (w, h): (f32, f32)) {
    let valid = |ui: &Ui, s: &str| ui.matches(node(ui, s).unwrap(), ":valid").unwrap();
    let got: Vec<bool> = ["#a", "#b", "#c", "#d", "#e", "#f", "#u1", "#u2", "#u3", "#u4", "#u5", "#u6", "#u7", "#u8"].iter().map(|s| valid(ui, s)).collect();
    assert_eq!(got, [true, false, false, false, false, false, true, true, true, true, false, false, false, false]);
    let a = node(ui, "#a").unwrap();
    ui.focus(Some(a));
    let sent = ui.input(renderfi::Input::Key { key: renderfi::Key::Enter, pressed: true, mods: renderfi::Modifiers::default() });
    assert!(!sent.iter().any(|a| a.event == "submit"), "{sent:?}");
    ui.update(w, h);
    let b = node(ui, "#b").unwrap();
    assert_eq!(ui.focused(), Some(b));
    let bubble = node(ui, "validation-bubble").unwrap();
    assert_eq!(ui.get(bubble, "text").unwrap().as_str(), Some("'.' is used at a wrong position in 'b..com'."));
    let (f, r) = (ui.screen_rect(b).unwrap(), ui.screen_rect(bubble).unwrap());
    assert_eq!(r.y, (f.y + f.height + 4.0).round(), "4 px under the field");
}

/// Scroll `#sc` of 560-clip-chain.rfml down by 50 px.
fn scroll_sc(ui: &mut Ui, (w, h): (f32, f32)) {
    let sc = node(ui, "#sc").unwrap();
    ui.set_scroll_offset(sc, 0.0, 50.0);
    ui.update(w, h);
    assert_eq!(ui.scroll_offset(sc), (0.0, 50.0));
}

/// The data of the probe of gap 380 (`--set n=6`).
fn n_is_6(ui: &mut Ui) {
    ui.set_data("n", 6);
}

/// The pixels of svg-bound-path.rfml (Chromium): in each box the square at
/// the top left and the one in the middle are black, between them white.
const SQUARES: &[&str] = &["no warnings", "pixel 50 50 = 0x000000", "pixel 80 50 = 0xffffff", "pixel 70 70 = 0x000000", "pixel 180 50 = 0x000000", "pixel 210 50 = 0xffffff", "pixel 200 70 = 0x000000", "pixel 310 50 = 0x000000", "pixel 340 50 = 0xffffff", "pixel 330 70 = 0x000000"];

/// The data of svg-bound-path.rfml: the path of the squares and the viewBox.
fn qr(ui: &mut Ui) {
    ui.set_data("d", "M1 1h2v2h-2zM5 1h2v2h-2zM3 3h2v2h-2z");
    ui.set_data("vb", "0 0 8 6");
}

/// The pixels of the KindMark probes (Chromium, 300 x 170). The marks with
/// the same mask id (3 and 4) are checked away from the count: Chromium
/// takes the first mask of the page for both.
const KINDMARK: &[&str] = &["no warnings", "pixel 17 52 = 0xffffff", "pixel 18 52 = 0xffffff", "pixel 23 52 = 0xffffff", "pixel 36 141 = 0xffffff", "pixel 37 139 = 0xffffff", "pixel 36 138 = 0xffffff", "pixel 14 22 = 0xffffff", "pixel 25 25 = 0x2a2acc", "pixel 10 12 = 0x2a2acc", "pixel 27 55 = 0x2a2acc", "pixel 11 44 = 0x2a2acc", "pixel 14 111 = 0xff66cc", "pixel 25 115 = 0x2a2acc", "pixel 48 146 = 0x2a2acc", "pixel 36 133 = 0x2a2acc"];

/// The page of a probe, laid out, its pictures loaded.
fn load(p: &Probe) -> Ui {
    let path = format!("{}/tests/web_probes/{}", env!("CARGO_MANIFEST_DIR"), p.file);
    let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut ui = Ui::with_threads(1);
    // the form controls of HTML are widgets, as in an app
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    if let Some(setup) = p.setup {
        setup(&mut ui);
    }
    let root = ui.load_markup(&src).unwrap_or_else(|e| panic!("{}: {e:?}", p.file));
    ui.set_root(root).unwrap();
    let (w, h) = p.size;
    ui.set_time(0.0);
    ui.update(w, h);
    // the widgets make their parts (a select's text), as in an app
    let _widgets = rf_widgets::Widgets::new(&mut ui).unwrap();
    ui.update(w, h);
    // pictures decode on worker threads: frames until all are in (5 s at most)
    for _ in 0..5000 {
        if ui.assets_pending() == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
        ui.update(w, h);
    }
    ui.update(w, h);
    if let Some(step) = p.step {
        step(&mut ui, p.size);
    }
    ui
}

fn node(ui: &Ui, sel: &str) -> Result<NodeId, String> {
    let found = ui.select(sel).map_err(|e| format!("{sel}: {e:?}"))?;
    match found[..] {
        [n] => Ok(n),
        _ => Err(format!("{sel} finds {} nodes, not one", found.len())),
    }
}

/// The box `dump_tree` gives the node of `sel`: found by its id. A shape
/// inside an inline svg is no node: it is found in the dump by `sel`
/// itself (its class, `.ring`).
fn dumped(ui: &Ui, sel: &str) -> Result<[f32; 4], String> {
    let id = node(ui, sel).ok().and_then(|n| ui.get(n, "id").ok()).and_then(|v| v.as_str().map(str::to_string)).filter(|s| !s.is_empty());
    let key = id.map_or(sel.to_string(), |id| format!("#{id}"));
    let dump = ui.dump_tree();
    let line = dump.lines().find(|l| l.split_whitespace().any(|w| w == key)).ok_or_else(|| format!("{sel}: no line with {key} in the dump"))?;
    let inner = &line[line.find('[').ok_or("no box")? + 1..line.find(']').ok_or("no box")?];
    let v: Vec<f32> = inner.split([' ', 'x']).filter_map(|v| v.parse().ok()).collect();
    match v[..] {
        [x, y, w, h] => Ok([x, y, w, h]),
        _ => Err(format!("{sel}: no box in {line:?}")),
    }
}

fn value(ui: &Ui, sel: &str, prop: &str) -> Result<f32, String> {
    if let Some(i) = ["sx", "sy", "sw", "sh"].iter().position(|p| *p == prop) {
        return Ok(dumped(ui, sel)?[i]);
    }
    if prop == "smid" {
        let b = dumped(ui, sel)?;
        return Ok(b[0] + b[2] / 2.0);
    }
    let n = node(ui, sel)?;
    let l = ui.layout(n).ok_or_else(|| format!("{sel} has no layout"))?;
    let r = l.rect;
    // (a box with no text of its own: the lines of the texts in it, loose
    // text in a block is an anonymous text, which no selector finds)
    let lines: Option<Vec<(f32, ())>> = match &l.text {
        Some(t) => Some(t.lines.iter().map(|l| (l.width, ())).collect()),
        None => {
            let kids = ui.context().node(n).map(|k| k.children.clone()).unwrap_or_default();
            let texts: Vec<(f32, ())> = kids.iter().filter_map(|&c| ui.layout(c)?.text.as_ref().map(|t| t.lines.iter().map(|l| (l.width, ())).collect::<Vec<_>>())).flatten().collect();
            (!texts.is_empty()).then_some(texts)
        }
    };
    let lines = lines.as_ref();
    Ok(match prop {
        "x" => r.x,
        "y" => r.y,
        "w" => r.width,
        "h" => r.height,
        "right" => r.x + r.width,
        "bottom" => r.y + r.height,
        "mid" => r.x + r.width / 2.0,
        "lines" => lines.map_or(0, |l| l.len()) as f32,
        "twide" => lines.ok_or_else(|| format!("{sel} has no text"))?.iter().map(|l| l.0).fold(0.0, f32::max),
        // 0xRRGGBB, exact in an f32 (the alpha is left out)
        "color" => (l.style.text.color & 0xff_ffff) as f32,
        "bg" => (l.style.paint.background & 0xff_ffff) as f32,
        "bl" => l.style.layout.border.left,
        "pl" => match l.style.layout.padding.left {
            rf_layout::Dimension::Px(v) => v,
            d => return Err(format!("{sel}: padding-left is {d:?}")),
        },
        "fs" => l.style.text.font_size,
        // the scroll size, as `scrollWidth` and `scrollHeight` (what the
        // box scrolls over, and at least its padding box)
        "scrollw" => l.content_size.0.max(r.width - l.style.layout.border.left - l.style.layout.border.right),
        "scrollh" => l.content_size.1.max(r.height - l.style.layout.border.top - l.style.layout.border.bottom),
        _ => return Err(format!("unknown value {prop:?}")),
    })
}

/// The right side: a number, or `<sel> <prop> [+|-|* <number>]`, or
/// `<sel> <prop> +|- <right side>` (`#b x + #b w * 0.25`).
fn rhs(ui: &Ui, words: &[&str]) -> Result<f32, String> {
    match words {
        // (a color as 0xRRGGBB)
        [n] if n.starts_with("0x") => u32::from_str_radix(&n[2..], 16).map(|v| v as f32).map_err(|_| format!("not a number: {n}")),
        [n] => n.parse().map_err(|_| format!("not a number: {n}")),
        [sel, prop] => value(ui, sel, prop),
        [sel, prop, op, n] => {
            let (v, n) = (value(ui, sel, prop)?, n.parse::<f32>().map_err(|_| format!("not a number: {n}"))?);
            match *op {
                "+" => Ok(v + n),
                "-" => Ok(v - n),
                "*" => Ok(v * n),
                _ => Err(format!("unknown operator {op}")),
            }
        }
        [sel, prop, op @ ("+" | "-"), rest @ ..] if rest.len() > 1 => {
            let (v, r) = (value(ui, sel, prop)?, rhs(ui, rest)?);
            Ok(if *op == "+" { v + r } else { v - r })
        }
        _ => Err("cannot read the right side".into()),
    }
}

const TOLERANCE: f32 = 0.05;

/// Runs one check: `Err` says what Chromium gives and what renderfi gives.
fn check(ui: &mut Ui, line: &str, size: (f32, f32)) -> Result<(), String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let near = |a: f32, b: f32| (a - b).abs() <= TOLERANCE;
    match words[..] {
        ["no", "warnings"] => {
            let w = ui.take_warnings();
            if w.is_empty() { Ok(()) } else { Err(format!("warnings: {w:?}")) }
        }
        ["pixel", x, y, "=", rgb] => {
            let (x, y) = (x.parse::<u32>().unwrap(), y.parse::<u32>().unwrap());
            let want = u32::from_str_radix(rgb.trim_start_matches("0x"), 16).unwrap();
            let got = ui.render(size.0 as u32, size.1 as u32, 1.0).pixel(x, y) & 0xFF_FFFF;
            if got == want { Ok(()) } else { Err(format!("got 0x{got:06x}, want 0x{want:06x}")) }
        }
        ["pixel", x, y, "~", rgb, n] => {
            let (x, y) = (x.parse::<u32>().unwrap(), y.parse::<u32>().unwrap());
            let got = ui.render(size.0 as u32, size.1 as u32, 1.0).pixel(x, y);
            near_color(rgb_of(got), rgb, n)
        }
        ["mean", x, y, w, h, "~", rgb, n] => {
            let [x, y, w, h] = [x, y, w, h].map(|v| v.parse::<u32>().unwrap());
            let shot = ui.render(size.0 as u32, size.1 as u32, 1.0);
            let mut sum = [0u64; 3];
            for py in y..y + h {
                for px in x..x + w {
                    let c = rgb_of(shot.pixel(px, py));
                    sum.iter_mut().zip(c).for_each(|(s, c)| *s += c as u64);
                }
            }
            let count = (w * h).max(1) as u64;
            near_color(sum.map(|s| ((s + count / 2) / count) as i32), rgb, n)
        }
        ["top", x, y, "=", sel] => {
            let (x, y) = (x.parse::<f32>().unwrap(), y.parse::<f32>().unwrap());
            let want = node(ui, sel)?;
            let mut at = ui.node_at(x, y);
            let got = at;
            while let Some(n) = at {
                if n == want {
                    return Ok(());
                }
                at = ui.context().node(n).and_then(|n| n.parent);
            }
            let got = got.map_or("nothing".to_string(), |n| format!("{n:?} ({:?})", ui.get(n, "class").ok()));
            Err(format!("the topmost node at {x}, {y} is {got}"))
        }
        ["hit", x, y, "=", sel] => {
            let (x, y) = (x.parse::<f32>().unwrap(), y.parse::<f32>().unwrap());
            let hit = ui.hit_test(x, y);
            let want = if sel == "none" { None } else { Some(node(ui, sel)?) };
            let mut at = hit;
            while let (Some(n), Some(w)) = (at, want) {
                if n == w {
                    return Ok(());
                }
                at = ui.context().node(n).and_then(|n| n.parent);
            }
            if want.is_none() && hit.is_none() {
                return Ok(());
            }
            let got = hit.map_or("nothing".to_string(), |n| format!("{n:?} ({:?})", ui.get(n, "class").ok()));
            Err(format!("a press at {x}, {y} reaches {got}"))
        }
        [sel, kind @ ("rect" | "screen"), "=", ..] => {
            let want: Vec<f32> = words[3..].iter().map(|v| v.parse().unwrap()).collect();
            let got = if kind == "rect" {
                let r = ui.layout(node(ui, sel)?).ok_or("no layout")?.rect;
                [r.x, r.y, r.width, r.height]
            } else {
                dumped(ui, sel)?
            };
            if want.len() == 4 && got.iter().zip(&want).all(|(a, b)| near(*a, *b)) {
                Ok(())
            } else {
                Err(format!("got {got:?}"))
            }
        }
        [sel, prop, op @ ("=" | "<" | ">"), ..] => {
            let (a, b) = (value(ui, sel, prop)?, rhs(ui, &words[3..])?);
            let ok = match op {
                "=" => near(a, b),
                "<" => a < b,
                _ => a > b,
            };
            match (ok, prop) {
                (true, _) => Ok(()),
                (false, "color" | "bg") => Err(format!("got #{:06x}, want #{:06x}", a as u32, b as u32)),
                (false, _) => Err(format!("got {a}, want {op} {b}")),
            }
        }
        _ => Err("cannot read the check".into()),
    }
}

/// The red, green and blue of a pixel (0xAARRGGBB).
fn rgb_of(p: u32) -> [i32; 3] {
    [16, 8, 0].map(|s| ((p >> s) & 0xFF) as i32)
}

/// `Ok` when each channel of `got` is within `n` of the colour `want` (0xRRGGBB).
fn near_color(got: [i32; 3], want: &str, n: &str) -> Result<(), String> {
    let want = rgb_of(u32::from_str_radix(want.trim_start_matches("0x"), 16).unwrap());
    let n: i32 = n.parse().unwrap();
    let off = got.iter().zip(want).map(|(g, w)| (g - w).abs()).max().unwrap_or(0);
    let hex = |c: [i32; 3]| format!("0x{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
    if off <= n { Ok(()) } else { Err(format!("got {}, want {} (off by {off})", hex(got), hex(want))) }
}

#[test]
fn web_probes_match_chromium() {
    let only = rf_util::env::text("RF_PROBE");
    let mut failed = Vec::new();
    for p in PROBES.iter().filter(|p| only.as_deref().is_none_or(|o| p.file.contains(o))) {
        let mut ui = load(p);
        if only.is_some() {
            println!("{}:\n{}", p.file, ui.dump_tree());
            if let Some(png) = rf_util::env::text("RF_PROBE_PNG") {
                ui.render_to_image(std::path::Path::new(&png), &renderfi::ImageOptions::new(p.size.0 as u32, p.size.1 as u32)).unwrap();
            }
        }
        let errors: Vec<String> = p.checks.iter().filter_map(|c| check(&mut ui, c, p.size).err().map(|e| format!("  {c}: {e}"))).collect();
        match (p.open, errors.is_empty()) {
            (None, false) => failed.push(format!("{}:\n{}", p.file, errors.join("\n"))),
            (Some(gap), false) => println!("open ({gap}): {}:\n{}", p.file, errors.join("\n")),
            (Some(gap), true) => println!("{} passes now: remove its open mark ({gap})", p.file),
            (None, true) => {}
        }
    }
    assert!(failed.is_empty(), "web probes that differ from Chromium:\n{}", failed.join("\n"));
}
