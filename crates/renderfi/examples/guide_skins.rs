//! Skins: a built-in skin with one call, a skin of your own, and a native
//! widget that reads its look from the skin (docs/guide/skinning.md).
//!
//!   cargo run --release -p renderfi --example guide_skins   # -> out/guide/skin-*.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::Harness;
use renderfi::native::{NativeWidget, Painter, Rect, Size, WidgetCx};
use renderfi::{NodeId, Ui};
use rf_widgets::skin::{self, Kept, Scheme, Skin};
use rf_widgets::tree;

pub fn main() {
    let mut h = settings_page();
    built_in_skins(&mut h);
    own_skin(&mut h);
    native_widget();
}

// region: use-skin
const SETTINGS: &str = r##"
<box id="page">
  <style> #page { flex-direction: column; gap: 10; padding: 16; background-color: var(--rf-bg, #1d1f23) } </style>
  <box style="flex-direction: row; gap: 8; align-items: center">
    <button id="apply" class="primary" on-click="apply"><text>Apply</text></button>
    <button on-click="cancel"><text>Cancel</text></button>
    <select id="quality" value="high" style="width: 110">
      <option value="low">Low</option><option value="high">High</option>
    </select>
  </box>
  <checkbox id="shadows" checked>Shadows</checkbox>
  <toggle id="snap">Snap to grid</toggle>
  <slider id="strength" min="0" max="1" value="0.4" style="width: 220"/>
  <input id="name" text="Lamp" style="width: 220"/>
</box>"##;

/// A page that uses a skin. `skin::set` loads the default look and the
/// skin on top of it. Call it before the app adds its own stylesheets, so
/// the app's rules win over the skin.
pub fn settings_page() -> Harness {
    let mut ui = Ui::new();
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).expect("widget types");
    skin::set(&mut ui, Skin::Harbor).expect("the skin parses");
    let mut h = Harness::new(ui, SETTINGS, (360.0, 200.0));
    // every skin has a light and a dark side: a class on the root node
    skin::set_scheme(&mut h.ui, Scheme::Light);
    h.frame();
    h
}

/// Another skin at run time: only a stylesheet changes, the nodes stay.
pub fn built_in_skins(h: &mut Harness) {
    let apply = h.ui.find("apply").unwrap();
    let radius = |ui: &Ui| ui.layout(apply).unwrap().style.paint.border_radius;
    assert_eq!(radius(&h.ui), 5.0); // Harbor: the push buttons of macOS
    h.png("skin-harbor");

    skin::set(&mut h.ui, Skin::Mono).unwrap();
    skin::set_scheme(&mut h.ui, Scheme::Dark);
    h.frame();
    assert_eq!(radius(&h.ui), 0.0); // Mono: square corners
    h.png("skin-mono");

    // the skin made for the system the app runs on (apps opt in)
    let picked = h.widgets.use_platform_skin(&mut h.ui);
    assert_eq!(picked, Skin::platform());
    h.frame();
    h.no_problems("the platform skin");
}
// endregion

// region: own-skin
/// A skin is CSS: variables for both sides, rules for the parts, icons and
/// metrics. This one is small; the built-in ones in crates/rf-widgets/skins
/// are complete.
const CANDY: &str = r##"
:root, .dark { --rf-bg: #2b1b2e; --rf-fg: #ffe9f5; --rf-accent: #ff5fa2; --rf-accent-fg: #2b1b2e; --rf-field: #3b2540; --rf-line: #6d4a73;
               --rf-button: #4a2f50; --rf-button-hover: #5b3a62; --rf-muted: #c9a7c4 }
.light { --rf-bg: #fff3f9; --rf-fg: #4a2040; --rf-accent: #e0347c; --rf-accent-fg: #ffffff; --rf-field: #ffffff; --rf-line: #e6bcd3;
         --rf-button: #ffd9ea; --rf-button-hover: #ffc4de; --rf-muted: #8a5a78 }
:root, .dark, .light { color: var(--rf-fg) }

/* parts: plain CSS on the part names */
button { height: 26; padding: 0 14; border-radius: 13; background-color: var(--rf-button) }
button.primary { background-color: var(--rf-accent); color: var(--rf-accent-fg) }
button:focus-visible { box-shadow: 0 0 0 3px var(--rf-accent) }
check-box { width: 18; height: 18; border-radius: 9 }

/* icons: the `icon` property replaces the picture of a part */
.check-mark { width: 12; height: 12;
  icon: '<svg viewBox="0 0 12 12"><path d="M6 10 L1.5 5.2 A2.6 2.6 0 0 1 6 2.8 A2.6 2.6 0 0 1 10.5 5.2 Z" fill="currentColor"/></svg>' }

/* metrics: sizes are CSS too */
slider { height: 22 }
slider-thumb { width: 22; border-radius: 11 }
slider-rail { right: 22 }

/* what the widgets' code needs to know is a variable */
:root { --rf-tooltip-delay: 200ms; --rf-scrollbar-size: 8 }
"##;

pub fn own_skin(h: &mut Harness) {
    skin::set_css(&mut h.ui, CANDY).expect("the skin parses");
    h.frame();
    let part = |ui: &Ui, id: &str, ty: &str| find_type(ui, ui.find(id).unwrap(), ty).unwrap();
    assert_eq!(h.ui.layout(part(&h.ui, "strength", "slider-thumb")).unwrap().rect.width, 22.0);
    assert_eq!(h.ui.layout(part(&h.ui, "shadows", "check-box")).unwrap().style.paint.border_radius, 9.0);
    assert_eq!(tree::var_number(&h.ui, h.ui.find("apply").unwrap(), "--rf-tooltip-delay", 0.5), 0.2);
    h.png("skin-own");
}
// endregion

/// The first node of type `ty` at or below `root`.
fn find_type(ui: &Ui, root: NodeId, ty: &str) -> Option<NodeId> {
    let want = tree::type_id(ui, ty).ok()?;
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if tree::is(ui, n, want) {
            return Some(n);
        }
        stack.extend(tree::children(ui, n).iter().rev());
    }
    None
}

// region: native-skin
/// What the skin gives the widget: read from CSS variables.
struct GaugeSkin {
    track: u32,
    fill: u32,
    radius: f32,
}

impl GaugeSkin {
    fn read(cx: &WidgetCx) -> GaugeSkin {
        GaugeSkin {
            // the widget's own variable, else the theme's, else a fixed color
            track: skin::color_or(cx, &["--gauge-track", "--rf-field"], 0xFF1B_1D21),
            fill: skin::color_or(cx, &["--gauge-fill", "--rf-accent"], 0xFF4A_8CFF),
            radius: skin::px_or(cx, "--gauge-radius", 4.0),
        }
    }
}

/// `<gauge value="0.4"/>`: a native widget that follows the skin.
#[derive(Default)]
pub struct Gauge {
    skin: Kept<GaugeSkin>,
    reads: u32,
}

impl NativeWidget for Gauge {
    fn measure(&mut self, _cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        Some(Size::new(160.0, 12.0))
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        // parsed again only when the variables at the node changed
        if self.skin.refresh(cx, GaugeSkin::read) {
            self.reads += 1;
        }
        let Some(skin) = self.skin.get() else { return };
        let s = cx.size();
        p.rounded_rect(Rect::new(0.0, 0.0, s.width, s.height), skin.radius, skin.track);
        p.rounded_rect(Rect::new(0.0, 0.0, s.width * cx.prop_f32("value"), s.height), skin.radius, skin.fill);
    }
}

pub fn native_widget() {
    let mut ui = Ui::with_threads(1);
    ui.register_native("gauge", "box", vec![renderfi::native::prop("value", renderfi::Kind::Float, 0.0)], &[], |_| Box::<Gauge>::default()).unwrap();
    ui.set_stylesheet("skin", ":root { --rf-accent: #ff5fa2; --gauge-radius: 6 }").unwrap();
    let root = ui.load_markup(r#"<box style="padding: 10"><gauge id="g" value="0.4"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let gauge = ui.find("g").unwrap();
    let reads = |ui: &mut Ui| ui.with_native::<Gauge, _>(gauge, |g, _| g.reads).unwrap();
    let picture = ui.render(180, 32, 1.0);
    assert_eq!(picture.pixel(14, 16), 0xFFFF_5FA2); // the skin's accent
    // more paints do not read the skin again
    ui.set(gauge, "value", 0.8).unwrap();
    let _ = ui.render(180, 32, 1.0);
    assert_eq!(reads(&mut ui), 1);
    // another skin: one more read
    ui.set_stylesheet("skin", ":root { --gauge-fill: #30d158 }").unwrap();
    let picture = ui.render(180, 32, 1.0);
    assert_eq!((picture.pixel(14, 16), reads(&mut ui)), (0xFF30_D158, 2));
    assert!(ui.take_warnings().is_empty());
}
// endregion
