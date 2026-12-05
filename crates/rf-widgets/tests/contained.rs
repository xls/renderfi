//! A widget never draws outside its own border box, and never runs over
//! the box next to it. Every built-in widget is put in a small box (a cell
//! with a fixed width and height) with a little box after it, in every
//! skin, dark and light, with long labels and many items, in very narrow
//! and very short cells up to a normal size, with a large font, and right
//! to left. Then for each node inside the widget, the part of it that
//! shows (its box, and the lines of its text, cut by the boxes around it
//! that clip) must be inside the widget's border box.
//!
//! Ink that CSS lets go outside a box (`box-shadow`, `outline`, a focus
//! ring) is no node and is not checked. Popups are not inside the widget
//! (they are in the top layer) and are closed here.

use renderfi::{NodeId, Rect, Ui};
use rf_testkit::TestApp;
use rf_widgets::Widgets;
use rf_widgets::skin::{self, Scheme, Skin};

const LONG: &str = "A rather long label that does not fit";

/// The widgets, as markup: `{L}` is a long label.
const WIDGETS: &[&str] = &[
    r#"<button>{L}</button>"#,
    r#"<select value="a"><option value="a">{L}</option><option value="b">B</option></select>"#,
    r#"<checkbox>{L}</checkbox>"#,
    r#"<toggle checked>{L}</toggle>"#,
    r#"<radio-group value="a"><radio value="a">{L}</radio><radio value="b">{L}</radio><radio value="c">{L}</radio></radio-group>"#,
    r#"<segmented value="g"><segment value="a"><text>{L}</text></segment><segment value="b"><text>Second</text></segment><segment value="c"><text>Third</text></segment><segment value="d"><text>Fourth</text></segment><segment value="e"><text>Fifth</text></segment><segment value="f"><text>Sixth</text></segment><segment value="g"><text>Liquid Glass</text></segment></segmented>"#,
    r#"<slider value="40" min="0" max="100"/>"#,
    r#"<number-field value="123456789"/>"#,
    r#"<combo-box value="{L}"><option>{L}</option></combo-box>"#,
    r#"<input text="{L}"/>"#,
    r#"<textarea>{L} {L} {L}</textarea>"#,
    r#"<search-field text="{L}"/>"#,
    r#"<password-field text="{L}"/>"#,
    r#"<toolbar><button>{L}</button><button>Two</button><button>Three</button><toolbar-separator/><button>Four</button><button>Five</button><button>Six</button></toolbar>"#,
    r#"<tabs><tab title="{L}"><text>One</text></tab><tab title="Second tab"><text>Two</text></tab><tab title="Third tab"><text>Three</text></tab><tab title="Fourth tab"><text>Four</text></tab></tabs>"#,
    r#"<accordion><accordion-section title="{L}" open><text>{L}</text></accordion-section><accordion-section title="Two"><text>Two</text></accordion-section></accordion>"#,
    r#"<progress value="40" max="100"/>"#,
    r#"<spinner/>"#,
    r#"<breadcrumbs><crumb>Home</crumb><crumb>{L}</crumb><crumb>Projects</crumb><crumb>renderfi</crumb><crumb>crates</crumb><crumb>rf-widgets</crumb></breadcrumbs>"#,
    r#"<menu-bar><menu title="{L}"><menu-item text="Open"/></menu><menu title="Edit"><menu-item text="Copy"/></menu><menu title="View"><menu-item text="Zoom"/></menu><menu title="Window"><menu-item text="Close"/></menu></menu-bar>"#,
    r#"<date-picker value="2026-12-04"/>"#,
    r#"<time-picker value="21:47"/>"#,
    r##"<color-picker value="#4a8cff"/>"##,
    r#"<tree-view style="width: 100%; height: 100%"/>"#,
    r#"<data-grid style="width: 100%; height: 100%"/>"#,
    r#"<property-grid style="width: 100%; height: 100%"/>"#,
    r#"<code-editor style="width: 100%; height: 100%"/>"#,
    r#"<dock style="width: 100%; height: 100%"><dock-split axis="row"><dock-area><dock-panel title="{L}"><text>{L}</text></dock-panel><dock-panel title="Notes"><text>Two</text></dock-panel></dock-area><dock-area size="40"><dock-panel title="Log"><text>{L}</text></dock-panel></dock-area></dock-split></dock>"#,
    r#"<time-ruler start="1" end="120" fps="24" value="48" format="timecode"/>"#,
];

/// (width, height) of the cell around a widget.
const CELLS: &[(f32, f32)] = &[(60.0, 20.0), (140.0, 28.0), (320.0, 44.0)];

/// One page: each widget in its cell, then a box after it.
fn page(width: f32, height: f32, font: f32, rtl: bool) -> String {
    let dir = if rtl { r#" dir="rtl""# } else { "" };
    let mut out = format!(r#"<box id="page" style="flex-direction: column; gap: 6; padding: 8; font-size: {font}"{dir}>"#);
    for (i, w) in WIDGETS.iter().enumerate() {
        let w = w.replace("{L}", LONG);
        // (the widget is the first child of the cell: it gets the id)
        let tag_end = w.find([' ', '>', '/']).unwrap();
        let w = format!("{} id=\"w{i}\"{}", &w[..tag_end], &w[tag_end..]);
        out += &format!(
            r##"<box class="cell" style="flex-direction: row; align-items: center; width: {width}; height: {height}; flex-shrink: 0">{w}<box id="a{i}" style="width: 6; height: 6; flex-shrink: 0; background-color: #ff00ff"/></box>"##
        );
    }
    out + "</box>"
}

/// Where a node shows on screen: its border box, with the lines of its
/// text when they stick out and it does not clip them.
fn drawn(ui: &Ui, node: NodeId) -> Option<Rect> {
    let l = ui.layout(node)?;
    let r = ui.screen_rect(node)?;
    let mut out = r;
    if let Some(t) = &l.text
        && !clips(ui, node).0
    {
        let (dx, dy) = (r.x - l.rect.x, r.y - l.rect.y);
        for line in &t.lines {
            if line.width <= 0.0 {
                continue;
            }
            let lr = Rect { x: l.content.x + dx + line.x, y: l.content.y + dy + line.top, width: line.width, height: line.height };
            out = union(out, lr);
        }
    }
    Some(out)
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.x.min(b.x), a.y.min(b.y));
    let (x1, y1) = ((a.x + a.width).max(b.x + b.width), (a.y + a.height).max(b.y + b.height));
    Rect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }
}

/// Does the node clip along x, along y?
fn clips(ui: &Ui, node: NodeId) -> (bool, bool) {
    let c = |p: &str| ui.computed_text(node, p).is_some_and(|v| v != "visible");
    (c("overflow-x"), c("overflow-y"))
}

/// Cut `r` to the box of `node` along the axes it clips.
fn cut(ui: &Ui, node: NodeId, r: Rect) -> Rect {
    let (cx, cy) = clips(ui, node);
    let Some(b) = ui.screen_rect(node) else { return r };
    let (mut x0, mut y0, mut x1, mut y1) = (r.x, r.y, r.x + r.width, r.y + r.height);
    if cx {
        x0 = x0.max(b.x);
        x1 = x1.min(b.x + b.width);
    }
    if cy {
        y0 = y0.max(b.y);
        y1 = y1.min(b.y + b.height);
    }
    Rect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }
}

/// Shows at all: displayed, visible, not see-through.
fn shows(ui: &Ui, node: NodeId) -> bool {
    ui.is_displayed(node)
        && ui.computed_text(node, "visibility").is_none_or(|v| v == "visible")
        && ui.computed_text(node, "opacity").and_then(|v| v.parse::<f32>().ok()).is_none_or(|o| o > 0.0)
}

/// What is wrong with widget `w`, followed by the box `after`.
fn problems(ui: &Ui, w: NodeId, after: Option<NodeId>, what: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(b) = ui.screen_rect(w) else { return out };
    if !shows(ui, w) {
        return out;
    }
    let name = ui.describe(w);
    // the box after the widget
    if let Some(a) = after.and_then(|a| ui.screen_rect(a)) {
        let over_x = (b.x + b.width).min(a.x + a.width) - b.x.max(a.x);
        let over_y = (b.y + b.height).min(a.y + a.height) - b.y.max(a.y);
        if over_x > 0.5 && over_y > 0.5 {
            out.push(format!("{what}: {name} at {b:?} runs over the box after it at {a:?}"));
        }
    }
    // every node inside, cut by the boxes between it and the widget
    let mut stack: Vec<NodeId> = ui.context().node(w).map(|n| n.children.to_vec()).unwrap_or_default();
    while let Some(d) = stack.pop() {
        if !shows(ui, d) {
            continue;
        }
        if let Some(n) = ui.context().node(d) {
            stack.extend(n.children.iter().copied());
        }
        let Some(mut r) = drawn(ui, d) else { continue };
        if r.width <= 0.0 || r.height <= 0.0 {
            continue;
        }
        let mut up = ui.context().node(d).and_then(|n| n.parent);
        while let Some(a) = up {
            r = cut(ui, a, r);
            if a == w {
                break;
            }
            up = ui.context().node(a).and_then(|n| n.parent);
        }
        if r.width <= 0.5 || r.height <= 0.5 {
            continue;
        }
        let out_by = (b.x - r.x).max(r.x + r.width - b.x - b.width).max(b.y - r.y).max(r.y + r.height - b.y - b.height);
        if out_by > 0.5 {
            out.push(format!("{what}: {name} at {b:?}: {} shows at {r:?}, {out_by} px outside", ui.describe(d)));
        }
    }
    out
}

fn check(skins: &[Skin], schemes: &[Scheme], fonts: &[f32], rtls: &[bool]) -> Vec<String> {
    let mut all = Vec::new();
    for &skin_ in skins {
        for &scheme in schemes {
            for &(cw, ch) in CELLS {
                for &font in fonts {
                    for &rtl in rtls {
                        let markup = page(cw, ch, font, rtl);
                        let mut t = TestApp::<Widgets>::markup(&markup, (900.0, 3000.0));
                        skin::set(&mut t.ui, skin_).unwrap();
                        skin::set_scheme(&mut t.ui, scheme);
                        // (the spinner turns for ever: no settle, frames over 2 s)
                        for _ in 0..40 {
                            t.advance(0.05);
                        }
                        let what = format!("{} {} {cw}x{ch} font {font}{}", skin_.name(), scheme.class(), if rtl { " rtl" } else { "" });
                        for i in 0..WIDGETS.len() {
                            let (Some(w), Some(a)) = (t.ui.find(&format!("w{i}")), t.ui.find(&format!("a{i}"))) else {
                                all.push(format!("{what}: widget {i} is missing"));
                                continue;
                            };
                            all.extend(problems(&t.ui, w, Some(a), &what));
                        }
                    }
                }
            }
        }
    }
    all
}

/// Every widget in every skin, dark and light, in small to normal cells.
#[test]
fn no_widget_draws_outside_its_box_in_any_skin() {
    let all = check(&Skin::ALL, &[Scheme::Dark, Scheme::Light], &[13.0], &[false]);
    assert!(all.is_empty(), "{} problems:\n{}", all.len(), all.join("\n"));
}

/// The same with a large font, and right to left.
#[test]
fn no_widget_draws_outside_its_box_with_a_large_font_or_right_to_left() {
    let all = check(&Skin::ALL, &[Scheme::Dark], &[13.0, 24.0], &[false, true]);
    assert!(all.is_empty(), "{} problems:\n{}", all.len(), all.join("\n"));
}

/// A dialog and a toast with long texts, in small and normal windows.
#[test]
fn dialogs_and_toasts_stay_inside_their_boxes() {
    let mut all = Vec::new();
    for skin_ in Skin::ALL {
        for size in [(160.0, 120.0), (400.0, 300.0), (900.0, 600.0)] {
            let mut t = TestApp::<Widgets>::markup(r#"<box id="page"/>"#, size);
            skin::set(&mut t.ui, skin_).unwrap();
            let long = format!("{LONG}. {LONG}. {LONG}.");
            let d = t.app.confirm(&mut t.ui, LONG, &long, "closed").unwrap();
            let n = t.app.toast(&mut t.ui, &long, rf_widgets::toast::ToastKind::Info, 0.0).unwrap();
            for _ in 0..20 {
                t.advance(0.05);
            }
            let what = format!("{} {}x{}", skin_.name(), size.0, size.1);
            all.extend(problems(&t.ui, d, None, &what));
            all.extend(problems(&t.ui, n, None, &what));
        }
    }
    assert!(all.is_empty(), "{} problems:\n{}", all.len(), all.join("\n"));
}

/// The middle of the first line of a text node, on screen.
fn line_middle(ui: &Ui, node: NodeId) -> Option<f32> {
    let l = ui.layout(node)?;
    let r = ui.screen_rect(node)?;
    let line = l.text.as_ref()?.lines.first()?;
    Some(r.y - l.rect.y + l.content.y + line.top + line.height / 2.0)
}

/// The text of a button sits in the middle beside its icon, also when the
/// page gives the button a large padding (its line is then higher than the
/// button's content box) and with a large font (the text is cut at the
/// button, above and below alike). The same for a select and its arrow.
/// Every skin, dark and light.
#[test]
fn a_button_text_is_centered_with_its_icon_in_every_skin() {
    const ICON: &str = r#"<svg viewBox="0 0 24 24"><rect width="24" height="24" fill="currentColor"/></svg>"#;
    let markup = r#"
        <box style="flex-direction: column; padding: 20; gap: 10; align-items: flex-start">
          <button id="plain"><svg id="plain-i" src="icon"/><text id="plain-t">Liked</text></button>
          <button id="pad" class="pad"><svg id="pad-i" src="icon"/><text id="pad-t">Liked</text></button>
          <button id="big" style="font-size: 24"><svg id="big-i" src="icon"/><text id="big-t">Liked</text></button>
          <toolbar><button id="tool"><svg id="tool-i" src="icon"/><text id="tool-t">Star</text></button></toolbar>
          <select id="sel" class="pad" value="a"><option value="a">Liked</option></select>
        </box>"#;
    // (as the showcase's "Icons styled by CSS": the padding is higher than the skin's button allows)
    let css = ".pad { gap: 8px; align-items: center; padding: 8px 14px; border-radius: 999px } .pad > svg { width: 20px; height: 20px }";
    let mut bad = Vec::new();
    for skin_ in Skin::ALL {
        for scheme in [Scheme::Dark, Scheme::Light] {
            let mut ui = Ui::with_threads(1);
            ui.set_time(0.0);
            rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
            skin::set(&mut ui, skin_).unwrap();
            skin::set_scheme(&mut ui, scheme);
            ui.add_svg("icon", ICON).unwrap();
            ui.set_stylesheet("app", css).unwrap();
            let root = ui.load_markup(markup).unwrap();
            ui.set_root(root).unwrap();
            let mut w = Widgets::new(&mut ui).unwrap();
            for _ in 0..3 {
                ui.update(500.0, 400.0);
                w.frame(&mut ui);
            }
            ui.update(500.0, 400.0);
            for id in ["plain", "pad", "big", "tool", "sel"] {
                let what = format!("{} {} {id}", skin_.name(), scheme.class());
                let one = |sel: String| ui.select(&sel).ok().and_then(|v| v.first().copied());
                let (icon, text) = match id {
                    "sel" => (one("#sel .select-arrow".into()), one("#sel select-text".into())),
                    _ => (ui.find(&format!("{id}-i")), ui.find(&format!("{id}-t"))),
                };
                let b = ui.screen_rect(ui.find(id).unwrap()).unwrap();
                let i = ui.screen_rect(icon.unwrap()).unwrap();
                let Some(t) = line_middle(&ui, text.unwrap()) else {
                    bad.push(format!("{what}: the text has no line"));
                    continue;
                };
                let icon = i.y + i.height / 2.0;
                let button = b.y + b.height / 2.0;
                if (t - icon).abs() > 1.0 || (t - button).abs() > 1.0 {
                    bad.push(format!("{what}: the line's middle is at {t}, the icon's at {icon}, the button's at {button}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} problems:\n{}", bad.len(), bad.join("\n"));
}

/// A button whose text wraps grows with it, as a browser's button does
/// (its height is its content): its lines stay in its box, none cut at
/// its border. In a tall row it keeps the skin's height and does not
/// stretch to the row. (Liquid Glass sets a fixed height of its own on
/// top of Harbor: not yet.)
#[test]
fn a_button_grows_with_its_wrapped_text() {
    let markup = r#"<box style="flex-direction: column; gap: 8">
        <box style="flex-direction: row; height: 60"><box style="width: 10"/><button id="short"><text>Go</text></button></box>
        <box style="flex-direction: row; width: 90"><button id="wrap"><text id="wrap-t">Choose a team now</text></button></box>
    </box>"#;
    let mut bad = Vec::new();
    for skin_ in Skin::ALL.into_iter().filter(|&s| s != Skin::LiquidGlass) {
        let mut t = TestApp::<Widgets>::markup(markup, (400.0, 300.0));
        skin::set(&mut t.ui, skin_).unwrap();
        t.settle();
        let rect = |id: &str| t.ui.screen_rect(t.ui.find(id).unwrap()).unwrap();
        let (short, wrap) = (rect("short"), rect("wrap"));
        let text = drawn(&t.ui, t.ui.find("wrap-t").unwrap()).unwrap();
        let lines = t.ui.layout(t.ui.find("wrap-t").unwrap()).and_then(|l| l.text.as_ref().map(|t| t.lines.len())).unwrap_or(0);
        let name = skin_.name();
        if short.height >= 50.0 {
            bad.push(format!("{name}: the short button stretched to the row: {short:?}"));
        }
        if lines < 2 {
            bad.push(format!("{name}: the text does not wrap ({lines} lines)"));
        }
        if text.y < wrap.y - 0.5 || text.y + text.height > wrap.y + wrap.height + 0.5 || wrap.height <= short.height {
            bad.push(format!("{name}: the lines {text:?} are not inside the button {wrap:?}"));
        }
    }
    assert!(bad.is_empty(), "{} problems:\n{}", bad.len(), bad.join("\n"));
}
