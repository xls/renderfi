//! The window's material: what the OS draws behind a transparent window.
//!
//! The root asks for one with CSS `window-material`
//! ([`Ui::wanted_window_material`]). The app's loop gives the wish to the
//! window (`rf_platform::Window::set_material`) and tells the UI what the
//! window shows ([`Ui::set_window_material`]). Styles ask for the answer
//! with `@media (window-material: ...)`: where the OS has no material the
//! root keeps its plain background, and panels can use `backdrop-filter`,
//! which blurs the app's own content.

use crate::Ui;
pub use rf_util::Material;

impl Ui {
    /// The material the root asks for (CSS `window-material`), as of the
    /// last layout. `Material::None` before the first one.
    pub fn wanted_window_material(&self) -> Material {
        self.ctx.root().and_then(|root| self.layout(root)).map_or(Material::None, |l| l.style.paint.window_material)
    }

    /// Tell the UI which material the window shows (what the OS gave, not
    /// what was asked for). The rules inside `@media (window-material:
    /// ...)` follow at once.
    pub fn set_window_material(&mut self, shown: Material) {
        if shown != self.window_material {
            self.window_material = shown;
            self.rebuild_style_index();
        }
    }

    /// The root's wish ([`Ui::wanted_window_material`]) when it changed
    /// since the last call: the app's loop gives it to the window. A root
    /// that never asks for a material gives `None` forever, so a material
    /// the app set on the window itself stays.
    pub fn take_window_material_wish(&mut self) -> Option<Material> {
        let wanted = self.wanted_window_material();
        (wanted != std::mem::replace(&mut self.material_wish, wanted)).then_some(wanted)
    }

    /// The color a frame starts from before the UI is drawn (straight alpha
    /// 0xAARRGGBB), for [`Ui::render_into`] and [`Ui::render_changes_into`].
    /// Opaque black by default. A transparent window uses 0: then the
    /// pixels are premultiplied alpha, and text is not drawn for the color
    /// stripes of the screen (that needs an opaque background).
    pub fn set_clear_color(&mut self, color: u32) {
        self.clear_color = color;
    }

    /// See [`Ui::set_clear_color`].
    pub fn clear_color(&self) -> u32 {
        self.clear_color
    }

    /// The material the window shows, as told by [`Ui::set_window_material`].
    pub fn window_material(&self) -> Material {
        self.window_material
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glass_ui() -> Ui {
        let mut ui = Ui::with_threads(1);
        let root = ui
            .load_markup(
                r#"<box><style>
                :root { window-material: blur; background-color: #202428 }
                @media (window-material: any) { :root { background-color: #20242880 } }
                #a { width: 10; height: 10 }
                @media (window-material: mica) { #a { width: 30 } }
                @media (window-material: none) { #a { height: 7 } }
                </style><box id="a"/></box>"#,
            )
            .unwrap();
        ui.set_root(root).unwrap();
        ui
    }

    fn look(ui: &Ui) -> (f32, f32, u32) {
        let a = ui.layout(ui.find("a").unwrap()).unwrap().rect;
        let root = ui.layout(ui.context().root().unwrap()).unwrap();
        (a.width, a.height, root.style.paint.background)
    }

    #[test]
    fn the_root_asks_and_the_styles_follow_what_the_window_shows() {
        let mut ui = glass_ui();
        // nothing is known before the first layout
        assert_eq!((ui.wanted_window_material(), ui.take_window_material_wish()), (Material::None, None));
        ui.update(200.0, 100.0);
        assert_eq!(ui.wanted_window_material(), Material::Blur);
        // the wish is given once, until it changes
        assert_eq!((ui.take_window_material_wish(), ui.take_window_material_wish()), (Some(Material::Blur), None));
        // no material yet: the plain background, and the rules for "none"
        assert_eq!((ui.window_material(), look(&ui)), (Material::None, (10.0, 7.0, 0xFF20_2428)));
        // the OS gave a blur: the root lets it through
        ui.set_window_material(Material::Blur);
        ui.update(200.0, 100.0);
        assert_eq!(look(&ui), (10.0, 10.0, 0x8020_2428));
        // each material has its own rules
        ui.set_window_material(Material::Mica);
        ui.update(200.0, 100.0);
        assert_eq!(look(&ui), (30.0, 10.0, 0x8020_2428));
        // the root stops asking
        let root = ui.context().root().unwrap();
        ui.set(root, "window-material", "none").unwrap();
        ui.update(200.0, 100.0);
        assert_eq!(ui.take_window_material_wish(), Some(Material::None));
    }

    #[test]
    fn a_frame_can_start_from_nothing() {
        // a transparent window: nothing behind the UI, premultiplied pixels
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(r#"<box style="width: 40; height: 20"><box style="width: 20; height: 20; background-color: #ff000080"/></box>"#).unwrap();
        ui.set_root(root).unwrap();
        assert_eq!(ui.clear_color(), 0xFF00_0000);
        ui.set_clear_color(0);
        let mut target = crate::Surface::new(40, 20);
        ui.render_into(&mut target, 1.0);
        let row = target.rows().nth(10).unwrap().to_vec();
        assert_eq!(row[30], 0, "nothing where the UI draws nothing");
        assert!((row[10] >> 24).abs_diff(0x80) <= 1 && ((row[10] >> 16) & 0xFF).abs_diff(0x80) <= 1 && row[10] & 0xFFFF == 0, "{:08X}", row[10]);
    }
}
