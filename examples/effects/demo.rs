//! The effects gallery (examples/effects/effects.rfml): glass, group
//! opacity, blend modes, masks, a 3D card flip, a coverflow carousel, a
//! control that morphs, and styled boxes. Shared by the window app
//! (apps/effects) and the tests, so there is one copy of this code.
#![allow(dead_code)]

use renderfi::{Action, Input, Modifiers, NodeId, PointerButton, Ui};
use rf_widgets::Widgets;

/// The size the pictures of the gallery are made at.
pub const SIZE: (f32, f32) = (1100.0, 800.0);

pub struct Gallery {
    pub widgets: Widgets,
}

pub fn node(ui: &Ui, id: &str) -> NodeId {
    ui.find(id).unwrap_or_else(|| panic!("no node #{id}"))
}

/// A picture made here (no file): soft colored blobs on a dark sky, so a
/// blur and a blend mode have something to show.
fn photo(width: u32, height: u32) -> Vec<u32> {
    let blobs: [(f32, f32, f32, [f32; 3]); 5] =
        [(0.2, 0.3, 0.28, [255.0, 90.0, 95.0]), (0.75, 0.25, 0.3, [255.0, 193.0, 69.0]), (0.5, 0.7, 0.32, [61.0, 220.0, 151.0]), (0.9, 0.8, 0.25, [74.0, 140.0, 255.0]), (0.1, 0.85, 0.2, [168.0, 85.0, 247.0])];
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
            let mut c = [16.0f32, 20.0, 34.0];
            for (bx, by, r, color) in blobs {
                let d = ((u - bx).powi(2) + (v - by).powi(2)).sqrt() / r;
                let k = (1.0 - d).clamp(0.0, 1.0).powi(2);
                for i in 0..3 {
                    c[i] += (color[i] - c[i]) * k;
                }
            }
            // a fine checker so a blur can be seen
            let check = if (x / 6 + y / 6) % 2 == 0 { 1.0 } else { 0.88 };
            let ch = |v: f32| ((v * check).clamp(0.0, 255.0)) as u32;
            pixels.push(0xFF00_0000 | (ch(c[0]) << 16) | (ch(c[1]) << 8) | ch(c[2]));
        }
    }
    pixels
}

/// Register the widgets (the carousel), make the picture and load the page.
pub fn load(ui: &mut Ui) -> Gallery {
    rf_widgets::install(ui, &rf_widgets::WidgetsInfo::unstyled()).expect("widget types");
    ui.set_image("effects-photo", 320, 200, photo(320, 200));
    let markup = match ui.read_asset("effects.rfml") {
        Some(bytes) => String::from_utf8(bytes).expect("effects.rfml is UTF-8"),
        None => include_str!("effects.rfml").to_string(),
    };
    let root = ui.load_markup(&markup).unwrap_or_else(|e| panic!("effects.rfml: {e:#?}"));
    ui.set_root(root).unwrap();
    let widgets = Widgets::new(ui).expect("widgets");
    Gallery { widgets }
}

impl Gallery {
    /// Feed one input event; the gallery's own actions are handled here.
    pub fn input(&mut self, ui: &mut Ui, event: Input) {
        let actions = self.widgets.input(ui, event);
        self.handle_all(ui, actions);
    }

    /// Actions that did not come from [`Gallery::input`].
    pub fn actions(&mut self, ui: &mut Ui, actions: Vec<Action>) {
        let rest = self.widgets.handle_all(ui, actions);
        self.handle_all(ui, rest);
    }

    /// After every `Ui::update`. True: something changed, draw again.
    pub fn frame(&mut self, ui: &mut Ui) -> bool {
        let changed = self.widgets.frame(ui);
        let actions = self.widgets.take_actions();
        self.handle_all(ui, actions);
        changed
    }

    fn handle_all(&mut self, ui: &mut Ui, actions: Vec<Action>) {
        for a in actions {
            match (&*a.name, a.event) {
                ("flip", "click") => {
                    let _ = ui.toggle_class(node(ui, "card"), "flipped");
                }
                ("morph", "click") => self.morph(ui),
                _ => {}
            }
        }
    }

    /// Switch the morphing control between the square and the pill.
    pub fn morph(&mut self, ui: &mut Ui) {
        let control = node(ui, "morph");
        let _ = ui.toggle_class(control, "open");
        let open = ui.has_class(control, "open");
        let _ = ui.set(node(ui, "morph-label"), "text", if open { "A rounded pill with a shadow" } else { "Go" });
    }

    /// For pictures and tests: frames until the widgets have built their
    /// parts, then `seconds` on (2 is past every animation).
    pub fn settle(&mut self, ui: &mut Ui, seconds: f64) {
        let (w, h) = SIZE;
        for _ in 0..4 {
            ui.update(w, h);
            self.frame(ui);
        }
        ui.set_time(ui.now() + seconds);
        for _ in 0..2 {
            ui.update(w, h);
            self.frame(ui);
        }
        ui.update(w, h);
    }

    /// Move the pointer to the middle of `node` and click.
    pub fn click(&mut self, ui: &mut Ui, node: NodeId) {
        let Some(r) = ui.screen_rect(node) else { return };
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        self.input(ui, Input::PointerMove { x, y });
        self.input(ui, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
        self.input(ui, Input::PointerUp { x, y, button: PointerButton::Primary });
    }
}
