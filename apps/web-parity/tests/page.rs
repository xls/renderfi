//! The web parity page, headless: it loads with no warnings, no page rule
//! reaches a widget's parts, it fits a phone, and the key boxes of each
//! section have the sizes Chromium gives the same HTML. The numbers come
//! from renderfi's web probes (crates/renderfi/tests/web_probes, named
//! with each check); the page keeps the probes' sizes.
//!
//! `RF_PAGE_DUMP=1` prints the tree; `RF_PAGE_PNG=<file.png>` writes the
//! picture of the whole page at the phone's width (`RF_PAGE_DARK=1`: in
//! the dark scheme), for a look. There are no goldens.

use renderfi::{BundleAssets, ColorScheme, CssEnv, NodeId, Rect, Ui};

/// A phone: every check runs at this width.
const PHONE: (f32, f32) = (390.0, 844.0);
/// The phone's width and a window high enough for the whole page, so
/// nothing scrolls and a box is on the screen where its layout is.
const TALL: (f32, f32) = (390.0, 9000.0);

/// The page in a UI of `size`, in the light scheme, with the part report
/// on, laid out and its widgets made.
fn page(size: (f32, f32)) -> Ui {
    page_in(size, ColorScheme::Light)
}

fn page_in(size: (f32, f32), scheme: ColorScheme) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_assets(BundleAssets::new(web_parity::ASSETS));
    ui.set_preferred_color_scheme(Some(scheme));
    ui.set_part_reach_report(true);
    ui.set_time(0.0);
    web_parity::build(&mut ui);
    for _ in 0..3 {
        ui.update(size.0, size.1);
    }
    if flag("RF_PAGE_DUMP") {
        println!("{}", ui.dump_tree());
    }
    ui
}

fn flag(name: &str) -> bool {
    rf_util::env::flag(name) == Some(true)
}

fn node(ui: &Ui, id: &str) -> NodeId {
    ui.find(id).unwrap_or_else(|| panic!("no #{id}"))
}

/// The border box of `#id` (page coordinates, not scrolled).
fn rect(ui: &Ui, id: &str) -> Rect {
    ui.layout(node(ui, id)).unwrap_or_else(|| panic!("#{id} has no layout")).rect
}

/// The border box of `#id` from the top left corner of `#of`: x y w h.
fn rel(ui: &Ui, id: &str, of: &str) -> [f32; 4] {
    let (r, o) = (rect(ui, id), rect(ui, of));
    [r.x - o.x, r.y - o.y, r.width, r.height]
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 0.05
}

#[track_caller]
fn same(got: [f32; 4], want: [f32; 4], what: &str) {
    assert!(got.iter().zip(want).all(|(a, b)| near(*a, b)), "{what}: got {got:?}, want {want:?}");
}

#[track_caller]
fn eq(got: f32, want: f32, what: &str) {
    assert!(near(got, want), "{what}: got {got}, want {want}");
}

#[track_caller]
fn between(got: f32, lo: f32, hi: f32, what: &str) {
    assert!(got > lo && got < hi, "{what}: got {got}, want between {lo} and {hi}");
}

/// The red, green and blue of a pixel (0xAARRGGBB).
fn rgb(p: u32) -> [i32; 3] {
    [16, 8, 0].map(|s| ((p >> s) & 0xFF) as i32)
}

/// The pixel at `x`, `y` from the top left corner of `#of` is the colour
/// `want` (0xRRGGBB), within `tol` per channel.
#[track_caller]
fn pixel(ui: &mut Ui, of: &str, x: f32, y: f32, want: u32, tol: i32) {
    let o = rect(ui, of);
    let (px, py) = ((o.x + x).round() as u32, (o.y + y).round() as u32);
    let got = rgb(ui.render(TALL.0 as u32, TALL.1 as u32, 1.0).pixel(px, py));
    let off = got.iter().zip(rgb(want)).map(|(g, w)| (g - w).abs()).max().unwrap();
    assert!(off <= tol, "pixel {x} {y} of #{of}: got {got:?}, want 0x{want:06x} (off by {off})");
}

/// The topmost node and the node a press reaches at the middle of `#id`
/// are `#id` (or a node inside it).
#[track_caller]
fn on_top(ui: &Ui, id: &str) {
    let r = rect(ui, id);
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let want = node(ui, id);
    let inside = |mut at: Option<NodeId>| {
        while let Some(n) = at {
            if n == want {
                return true;
            }
            at = ui.context().node(n).and_then(|n| n.parent);
        }
        false
    };
    assert!(inside(ui.node_at(x, y)), "#{id} is not on top at its middle");
    assert!(inside(ui.hit_test(x, y)), "a press at the middle of #{id} does not reach it");
}

#[test]
fn the_page_loads_with_no_warnings_and_no_rule_reaches_a_part() {
    for (size, scheme) in [(PHONE, ColorScheme::Light), (PHONE, ColorScheme::Dark), ((900.0, 900.0), ColorScheme::Light), (TALL, ColorScheme::Light)] {
        let mut ui = page_in(size, scheme);
        let warnings = ui.take_warnings();
        assert!(warnings.is_empty(), "{size:?}: warnings: {warnings:#?}");
        let parts: Vec<String> = ui.rules_reaching_parts().iter().map(|p| p.to_string()).collect();
        assert!(parts.is_empty(), "{size:?}: rules that reach widget parts:\n{}", parts.join("\n"));
    }
}

#[test]
fn the_page_fits_a_phone() {
    for width in [360.0, 390.0, 412.0] {
        let ui = page((width, 800.0));
        let html = ui.select("html").unwrap()[0];
        let l = ui.layout(html).unwrap();
        assert!(l.content_size.0 <= width + 0.05, "{width}: the page scrolls sideways ({} wide)", l.content_size.0);
        for section in ["clip", "blocks", "sizing", "strut", "wrap", "percent", "inputs", "details", "stacking", "scroll", "filters", "parts", "keyboard"] {
            let r = rect(&ui, section);
            assert!(r.x >= 0.0 && r.x + r.width <= width + 0.05, "{width}: #{section} is not in the window: {r:?}");
        }
    }
}

/// Gap 560 (560-abs-child-clipped-by-overflow-parent, 560-clip-chain):
/// Chromium draws the badge whose containing block is above the clip, and a
/// press reaches it; the badge of the positioned line is clipped.
#[test]
fn absolute_boxes_escape_a_clip_below_their_containing_block() {
    let mut ui = page(TALL);
    same(rel(&ui, "clip-badge", "clip-card"), [10.0, 8.0, 28.0, 28.0], "the badge against the card");
    pixel(&mut ui, "clip-card", 24.0, 22.0, 0xe0306a, 0);
    on_top(&ui, "clip-badge");
    same(rel(&ui, "clip-badge2", "clip-card2"), [10.0, 18.0, 28.0, 28.0], "the badge against its line");
    pixel(&mut ui, "clip-card2", 24.0, 22.0, 0xffffff, 0);
}

/// Gap 590 (abs_containing_block.rs): a filter, container-type and
/// will-change make a containing block; a `:has()` rule that turns the
/// drawer's body static gives the layer the frame's box at once.
#[test]
fn filters_containers_and_will_change_hold_absolute_boxes() {
    let mut ui = page(TALL);
    // (the inner box has a 1 px border: the tag sits in its padding box's corner)
    for kind in ["filter", "container", "will"] {
        let (tag, inner) = (rect(&ui, &format!("tag-{kind}")), rect(&ui, &format!("cb-{kind}")));
        eq(tag.x + tag.width, inner.x + inner.width - 1.0, &format!("{kind}: the tag's right"));
        eq(tag.y + tag.height, inner.y + inner.height - 1.0, &format!("{kind}: the tag's bottom"));
    }
    // no containing block in between: the frame's corner
    let (tag, frame) = (rect(&ui, "tag-none"), ui.layout(ui.context().node(node(&ui, "cb-none")).unwrap().parent.unwrap()).unwrap().rect);
    eq(tag.x + tag.width, frame.x + frame.width, "none: the tag's right");
    eq(tag.y + tag.height, frame.y + frame.height, "none: the tag's bottom");

    same(rel(&ui, "has-layer", "has-frame"), [0.0, 40.0, 280.0, 140.0], "the layer fills the body");
    let check = node(&ui, "has-full");
    ui.set(check, "checked", true).unwrap();
    ui.update(TALL.0, TALL.1);
    same(rel(&ui, "has-layer", "has-frame"), [0.0, 0.0, 280.0, 180.0], ":has(): the layer fills the frame");
    ui.set(check, "checked", false).unwrap();
    ui.update(TALL.0, TALL.1);
    same(rel(&ui, "has-layer", "has-frame"), [0.0, 40.0, 280.0, 140.0], "the body is positioned again");
}

/// The preset's box-sizing: HTML elements and a text input are content
/// boxes, a button is a border box (as in Chromium).
#[test]
fn box_sizing_is_a_browsers() {
    let ui = page(TALL);
    eq(rect(&ui, "bs-content").width, 242.0, "content-box div");
    eq(rect(&ui, "bs-border").width, 200.0, "border-box div");
    eq(rect(&ui, "bs-button").width, 140.0, "button");
    eq(rect(&ui, "bs-input").width, 152.0, "text input: 140 + 2 x 5 + 2 x 1");
}

/// Gap 591 (591-button-then-inline-span; Chromium: a button 37.34 x 26,
/// the article with a flex or block button 50 high, with an inline-flex
/// button 26, a line of small text alone 24; the small text at y 33).
#[test]
fn buttons_fit_their_content_and_lines_have_the_strut() {
    let ui = page(TALL);
    let b5 = rect(&ui, "st-b5");
    for b in ["st-b1", "st-b3"] {
        eq(rect(&ui, b).width, b5.width, &format!("#{b} is as wide as the inline-flex button"));
        eq(rect(&ui, b).height, 26.0, &format!("#{b} height"));
    }
    assert!(b5.width < 60.0, "the button fits its content: {}", b5.width);
    eq(rect(&ui, "st-a1").height, 50.0, "a flex button, then a line of 24");
    eq(rect(&ui, "st-a3").height, 50.0, "a block button, then a line of 24");
    eq(rect(&ui, "st-a5").height, 26.0, "an inline-flex button in the line");
    eq(rect(&ui, "st-a7").height, 24.0, "small text alone: the strut");
    between(rel(&ui, "st-s1", "st-a1")[1], 31.0, 34.0, "the small text on the strut's baseline");
}

/// Gap 602 (602-adjacent-inline-flex-wrap, 602-wordless-inline-line;
/// Chromium: two 100% buttons are two lines of 40, two 60% inline-blocks
/// two lines of 24; three 40 px boxes in 100 px make lines of 45, and the
/// white space between two boxes is a space of the font, 4.45 px).
#[test]
fn inline_blocks_wrap_with_no_space_between_them() {
    let ui = page(TALL);
    same(rel(&ui, "wr-f", "wr-f"), [0.0, 0.0, 300.0, 80.0], "#f");
    same(rel(&ui, "wr-b1", "wr-f"), [0.0, 0.0, 300.0, 40.0], "#b1");
    same(rel(&ui, "wr-b2", "wr-f"), [0.0, 40.0, 300.0, 40.0], "#b2");
    same(rel(&ui, "wr-s1", "wr-g"), [0.0, 0.0, 180.0, 20.0], "#s1");
    same(rel(&ui, "wr-s2", "wr-g"), [0.0, 24.0, 180.0, 20.0], "#s2");
    eq(rect(&ui, "wr-g").height, 48.0, "#g");
    same(rel(&ui, "wr-a1", "wr-a"), [0.0, 0.0, 40.0, 40.0], "#a1");
    same(rel(&ui, "wr-a2", "wr-a"), [40.0, 0.0, 40.0, 40.0], "#a2");
    eq(rel(&ui, "wr-a3", "wr-a")[0], 0.0, "#a3 x");
    between(rel(&ui, "wr-a3", "wr-a")[1], 43.0, 46.0, "#a3 y");
    between(rect(&ui, "wr-a").height, 86.0, 92.0, "#a h");
    between(rel(&ui, "wr-t2", "wr-s")[0], 43.0, 46.0, "#s2 x: a space after #s1");
    eq(rel(&ui, "wr-t3", "wr-s")[0], 0.0, "#s3 x");
}

/// Gaps 607 and 608 (607-block-then-space-percent-height,
/// 608-space-after-a-false-show; Chromium: each block fills its 56 px box;
/// before a word it fills it too, and the word is a line below).
#[test]
fn percent_heights_fill_boxes_with_white_space_and_hidden_elements() {
    let ui = page(TALL);
    for (block, box_) in [("pc-a", "pc-ca"), ("pc-c", "pc-cc"), ("pc-d", "pc-cd"), ("pc-h", "pc-ch"), ("pc-n", "pc-cn"), ("pc-y", "pc-cy")] {
        same(rel(&ui, block, box_), [0.0, 0.0, 56.0, 56.0], &format!("#{block} in #{box_}"));
    }
}

/// The value of `#id`'s padding-left in px.
fn padding_left(ui: &Ui, id: &str) -> f32 {
    match ui.layout(node(ui, id)).unwrap().style.layout.padding.left {
        rf_layout::Dimension::Px(v) => v,
        d => panic!("#{id}: padding-left is {d:?}"),
    }
}

/// Gaps 604 and 592 (604-input-rules-every-type, 592-date-text-input,
/// placeholder-text-style), accent-color and :autofill.
#[test]
fn inputs_follow_the_page() {
    let mut ui = page(TALL);
    // 604: the page's `input` rules reach every input
    for id in ["in-text", "in-date", "in-time", "in-num", "in-list", "in-range"] {
        let l = ui.layout(node(&ui, id)).unwrap();
        eq(l.style.layout.border.left, 2.0, &format!("#{id} border"));
        eq(padding_left(&ui, id), 10.0, &format!("#{id} padding"));
        eq(l.style.text.font_size, 16.0, &format!("#{id} font-size"));
    }
    let color = |ui: &Ui, id: &str| ui.layout(node(ui, id)).unwrap().style.text.color & 0xFF_FFFF;
    assert_eq!(color(&ui, "in-date"), 0x008000, "input[type=date] color");
    assert_eq!(color(&ui, "in-num"), 0xe0306a, "input[type=number] color");
    let bg = ui.layout(node(&ui, "in-date")).unwrap().style.paint.background & 0xFF_FFFF;
    assert_eq!(bg, 0xffff00, ":is(input, select)[required]");
    let text_h = rect(&ui, "in-text").height;
    eq(rect(&ui, "in-num").height, text_h, "the number field is as high as the text input");
    eq(rect(&ui, "in-list").height, text_h, "the combo-box is as high as the text input");
    eq(rect(&ui, "in-date").height, text_h + 2.0, "the date field is 2 px higher");

    // 592: the date field takes the page's padding and font
    same(rel(&ui, "dob-text", "dob-text"), [0.0, 0.0, 280.0, 50.0], "the text field");
    eq(rect(&ui, "dob-date").width, 280.0, "the date field's width");
    eq(rect(&ui, "dob-date").height, 52.0, "the date field's height");
    // the focus is the input's, so the page's :focus rule styles it
    let date = node(&ui, "dob-date");
    ui.focus(Some(date));
    ui.update(TALL.0, TALL.1);
    assert_eq!(ui.select("#dob-date:focus").unwrap(), vec![date], "the date field matches :focus");

    // ::placeholder has its own text-transform and letter-spacing
    eq(rect(&ui, "ph-typed").width, rect(&ui, "ph-typedref").width, "the typed code: upper case, spaced");
    eq(rect(&ui, "ph-ph").width, rect(&ui, "ph-phref").width, "the placeholder: plain");
    assert!(rect(&ui, "ph-ph").width < rect(&ui, "ph-typed").width, "the placeholder is narrower than the code");

    // accent-color: the checked checkbox is filled with it
    let c = rect(&ui, "ac-check");
    let shot = ui.render(TALL.0 as u32, TALL.1 as u32, 1.0);
    // (the box is 13 x 13, as in Chromium: a pixel near its top left, away from the check mark)
    let fill = rgb(shot.pixel((c.x + 3.0) as u32, (c.y + 3.0) as u32));
    assert!(fill.iter().zip(rgb(0xe0306a)).all(|(g, w)| (g - w).abs() <= 8), "the checkbox's fill: {fill:?}");

    // :autofill matches a field the system filled, until the user edits it
    let email = node(&ui, "af-email");
    assert!(ui.select("#af-email:autofill").unwrap().is_empty());
    ui.set(email, "autofilled", true).unwrap();
    ui.update(TALL.0, TALL.1);
    assert_eq!(ui.select("#af-email:autofill").unwrap(), vec![email], "a filled field matches :autofill");
    let border = ui.layout(email).unwrap().style.paint.border_color & 0xFF_FFFF;
    assert_eq!(border, 0xd09a00, "its border is amber");
}

/// A closed details shows its summary only (Chromium: as high as the
/// summary and its padding).
#[test]
fn a_closed_details_shows_its_summary() {
    let ui = page(TALL);
    let (det, sum) = (rect(&ui, "det-closed"), rect(&ui, "det-sum"));
    eq(det.height, sum.height + 16.0, "the details: its summary and 2 x 8 px of padding");
    let body = ui.layout(node(&ui, "det-body"));
    assert!(body.is_none_or(|l| l.rect.height == 0.0), "the body of a closed details takes no room");
}

/// The paint order of CSS: the panel with `backdrop-filter` is a stacking
/// context in the flow, painted as a positioned box with `z-index: 0`:
/// over the absolute box before it, as in Chromium. Its Open button takes
/// a click and opens the popover (a `details`). A plain box in the flow
/// stays under the absolute box.
#[test]
fn a_stacking_context_is_painted_over_an_absolute_box_before_it() {
    let mut ui = page(TALL);
    on_top(&ui, "sk-open");
    let plain = rect(&ui, "sk-plain");
    let under = ui.hit_test(plain.x + plain.width / 2.0, plain.y + plain.height / 2.0);
    assert_eq!(under, Some(node(&ui, "sk-back")), "the plain box is under the absolute box");
    // the panel is drawn over the stripes: its light fill shows at its corner
    let half = rect(&ui, "sk-panel").height / 2.0;
    pixel(&mut ui, "sk-panel", 4.0, half, 0xd8e2f4, 40);
    // a click on Open opens the popover
    let open = rect(&ui, "sk-open");
    let (x, y) = (open.x + open.width / 2.0, open.y + open.height / 2.0);
    ui.input(renderfi::Input::PointerDown { x, y, button: renderfi::PointerButton::Primary, mods: renderfi::Modifiers::default() });
    ui.input(renderfi::Input::PointerUp { x, y, button: renderfi::PointerButton::Primary });
    for _ in 0..3 {
        ui.update(TALL.0, TALL.1);
    }
    assert_eq!(ui.get(node(&ui, "sk-pop"), "open").ok(), Some(renderfi::Value::Bool(true)), "the popover opened");
    assert!(rect(&ui, "sk-body").height > 0.0);
    on_top(&ui, "sk-body");
}

/// The scroll size, as `scrollWidth` and `scrollHeight`.
fn scroll_size(ui: &Ui, id: &str) -> (f32, f32) {
    let l = ui.layout(node(ui, id)).unwrap();
    let (r, b) = (l.rect, l.style.layout.border);
    (l.content_size.0.max(r.width - b.left - b.right), l.content_size.1.max(r.height - b.top - b.bottom))
}

/// Gap 531 (531-transform-in-scroll-width, 531-scrollable-overflow-parts;
/// Chromium: the page scrolls only down, 320 x 220, 300 x 200, 200 x 160).
#[test]
fn the_scroll_size_counts_transforms_and_end_padding() {
    let ui = page(TALL);
    assert_eq!(scroll_size(&ui, "sw-page"), (300.0, 440.0), "the hit layer is drawn inside");
    assert_eq!(scroll_size(&ui, "sw-pad"), (320.0, 220.0), "padding after the content in the flow");
    assert_eq!(scroll_size(&ui, "sw-abs"), (300.0, 200.0), "no padding after an absolute box");
    assert_eq!(scroll_size(&ui, "sw-rot"), (200.0, 160.0), "a turned box counts where it is drawn");
}

/// SVG filters (svg-filter-goo, svg-filter-duotone, svg-filter-drop-shadow,
/// svg-filter-liquid-glass): the colours of Chromium.
#[test]
fn svg_filters_draw_as_in_chromium() {
    let mut ui = page(TALL);
    let stage = 0xe9ecf1;
    // goo: the two close blobs are one shape with a bridge; the far one is apart
    pixel(&mut ui, "fx-goo", 70.0, 70.0, 0xe0326a, 3);
    pixel(&mut ui, "fx-goo", 104.0, 70.0, 0xdf3269, 3);
    pixel(&mut ui, "fx-goo", 260.0, 70.0, 0x3260e0, 3);
    pixel(&mut ui, "fx-goo", 200.0, 70.0, stage, 0);
    // duotone (sRGB): black is navy, white is orange
    pixel(&mut ui, "fx-duo", 2.0, 20.0, 0x1c1b65, 3);
    pixel(&mut ui, "fx-duo", 177.0, 20.0, 0xfc971a, 4);
    // drop shadow: the card stays, a soft gray shadow lies 12 px down and right
    pixel(&mut ui, "fx-shadow", 90.0, 50.0, 0x2060c0, 3);
    pixel(&mut ui, "fx-shadow", 70.0, 86.0, 0x8c8c8c, 6);
    // the lens: the stripes move 20 px out at its sides (the probe's columns)
    for (x, want) in [(30.0, 0xf0c020), (50.0, 0xf0c020), (70.0, 0xf0c020), (90.0, 0x1040a0), (100.0, 0xf0c020), (110.0, 0xf0c020), (130.0, 0x1040a0), (150.0, 0x1040a0), (170.0, 0x1040a0)] {
        pixel(&mut ui, "fx-glass", x, 100.0, want, 0);
    }
    pixel(&mut ui, "fx-glass", 10.0, 10.0, 0x1040a0, 0);
}

/// The keyboard on the screen: the last field of the page scrolls above it.
#[test]
fn the_last_field_scrolls_above_the_keyboard() {
    let mut ui = page(PHONE);
    let field = node(&ui, "kb-text");
    ui.focus(Some(field));
    ui.update(PHONE.0, PHONE.1);
    let keyboard = [0.0, 544.0, 390.0, 300.0];
    ui.set_css_env(CssEnv { keyboard: Some(keyboard), ..ui.css_env() });
    for i in 1..=90 {
        ui.set_time(f64::from(i) / 60.0);
        ui.update(PHONE.0, PHONE.1);
    }
    let r = ui.screen_rect(field).unwrap();
    assert!(r.y + r.height <= keyboard[1] - renderfi::KEYBOARD_MARGIN + 0.5, "the field ends at {} on the screen, under the keyboard's top {}", r.y + r.height, keyboard[1]);
    assert!(r.y >= 0.0, "the field is on the screen: {r:?}");
}

/// The picture of the page, for a look (not a golden).
#[test]
fn picture() {
    if let Some(png) = rf_util::env::text("RF_PAGE_PNG") {
        let mut ui = page_in(TALL, if flag("RF_PAGE_DARK") { ColorScheme::Dark } else { ColorScheme::Light });
        let h = ui.layout(ui.select("html").unwrap()[0]).unwrap().content_size.1.ceil() as u32;
        ui.render_to_image(std::path::Path::new(&png), &renderfi::ImageOptions::new(TALL.0 as u32, h)).unwrap();
    }
}
