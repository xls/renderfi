//! The equation editor demo in the showcase's real window loop
//! (`rf_app::turn` on the headless platform): a click puts the caret into
//! the formula, typed keys and an input method's commit go in as the
//! backends send them, the input method is on while the formula has the
//! focus, and the toolbar runs commands. Pictures go to
//! out/math-editor-*.png.
use renderfi::NodeId;
use rf_app::{App as _, Flow};
use rf_math::edit::Structure;
use rf_platform as pf;
use std::time::Duration;

const DISPLAY: Duration = Duration::from_micros(16667);
const NONE: pf::Modifiers = pf::Modifiers { shift: false, ctrl: false, alt: false, logo: false };

struct T {
    platform: pf::Platform,
    app: showcase::app::App,
}

impl T {
    fn open(demo: &str) -> T {
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(DISPLAY);
        let mut app = showcase::app::App::new();
        app.init(&mut platform).expect("a headless window");
        let mut t = T { platform, app };
        t.turns(10);
        let demo = showcase::demos::find(demo).unwrap();
        let stage = &mut t.app.window().ui;
        stage.show.open(&mut stage.ui, demo);
        t.turns(30);
        t
    }

    fn turns(&mut self, n: usize) {
        for _ in 0..n {
            self.platform.advance_clock(DISPLAY);
            assert_eq!(rf_app::turn(&mut self.app, &mut self.platform, Some(Duration::ZERO)), Flow::Continue);
        }
    }

    fn send(&mut self, events: impl IntoIterator<Item = pf::Event>) {
        for e in events {
            self.platform.inject(e);
        }
        self.turns(3);
    }

    fn window(&mut self) -> pf::WindowId {
        self.app.window().id()
    }

    fn ui(&mut self) -> &mut renderfi::Ui {
        &mut self.app.window().ui.ui
    }

    fn click_at(&mut self, x: f32, y: f32) {
        let window = self.window();
        let press = |pressed| pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: NONE };
        self.send([pf::Event::PointerMoved { window, x, y }, press(true), press(false)]);
    }

    fn click(&mut self, node: NodeId) {
        let r = self.ui().screen_rect(node).unwrap();
        self.click_at(r.x + r.width / 2.0, r.y + r.height / 2.0);
    }

    fn key(&mut self, k: pf::Key) {
        let window = self.window();
        let key = |pressed| pf::Event::Key { window, key: k.clone(), pressed, repeat: false, mods: NONE };
        self.send([key(true), key(false)]);
    }

    /// Text as the backends send it: the key press, the typed text, the release.
    fn type_text(&mut self, text: &str) {
        let window = self.window();
        for c in text.chars() {
            let key = |pressed| pf::Event::Key { window, key: pf::Key::Char(c), pressed, repeat: false, mods: NONE };
            self.send([key(true), pf::Event::Text { window, text: c.to_string() }, key(false)]);
        }
    }

    fn tex(&mut self, eq: NodeId) -> String {
        rf_math::with_editor(self.ui(), eq, |e, _| e.tex()).unwrap()
    }

    fn save(&mut self, name: &str) {
        std::fs::create_dir_all("../../out").ok();
        let _ = self.ui().render(1280, 720, 1.0).save(std::path::Path::new(&format!("../../out/math-editor-{name}.png")));
    }
}

#[test]
fn the_equation_editor_in_the_real_loop() {
    let mut t = T::open("input/math-editor");
    let eq = t.ui().find("math-eq").expect("the formula of the demo");
    // (the stage scrolls: the formula and the lines under it in view)
    let line = t.ui().find("math-tex").unwrap();
    t.ui().scroll_into_view(line, renderfi::ScrollIntoView { block: renderfi::ScrollAlign::Nearest, inline: renderfi::ScrollAlign::Nearest, behavior: renderfi::ScrollBehavior::Instant });
    t.turns(5);
    // the formula comes from the signal
    assert_eq!(t.tex(eq), r"x=\frac{-b\pm\sqrt{b^2-4ac}}{2a}");
    assert!(!t.app.window().window.ime_state().unwrap().allowed);
    // a click at the right end of the formula: the caret goes to its end
    let r = t.ui().screen_rect(eq).unwrap();
    let (x0, base) = t.ui().with_native::<rf_math::MathWidget, _>(eq, |w, cx| w.origin(cx)).unwrap();
    let width = rf_math::with_editor(t.ui(), eq, |_, g| g.row_geo(&[]).map(|g| *g.xs.last().unwrap())).flatten().unwrap();
    t.click_at(r.x + x0 + width - 1.0, r.y + base);
    assert_eq!(t.ui().focused(), Some(eq), "a click focuses the formula");
    assert!(t.ui().takes_text());
    assert!(t.app.window().window.ime_state().unwrap().allowed, "the input method is on in the formula");
    assert_eq!(rf_math::with_editor(t.ui(), eq, |e, _| e.caret().clone()).unwrap(), rf_math::edit::Pos::new(vec![], 3));
    // typing: a sign, a power with a template, out of it, a fraction
    t.type_text("+y^2");
    t.key(pf::Key::Right);
    t.type_text("-1/3");
    assert_eq!(t.tex(eq), r"x=\frac{-b\pm\sqrt{b^2-4ac}}{2a}+y^2-\frac{1}{3}");
    // the signal and the lines under the formula follow
    let ml = t.ui().data("math.eq").and_then(|v| v.as_str().map(str::to_string)).unwrap();
    assert!(ml.contains("<mn>3</mn>"), "{ml}");
    let tex_line = t.ui().find("math-tex").unwrap();
    let line = t.ui().get(tex_line, "text").unwrap();
    assert!(line.as_str().is_some_and(|s| s.ends_with(r"\frac{1}{3}")), "{line:?}");
    t.save("typed");
    // the candidate window sits at the caret; a composition commits as typed text
    let area = t.ui().ime_area().expect("an IME area at the caret");
    let r = t.ui().screen_rect(eq).unwrap();
    assert!(area.x > r.x && area.x < r.x + r.width, "{area:?} in {r:?}");
    let window = t.window();
    t.send([pf::Event::ImePreedit { window, text: "a".into(), cursor: Some((1, 1)) }]);
    t.save("composing");
    t.send([pf::Event::ImePreedit { window, text: String::new(), cursor: None }, pf::Event::Text { window, text: "π".into() }]);
    assert!(t.tex(eq).ends_with(r"\frac{1}{3\pi}"), "{}", t.tex(eq));
    // Backspace twice: the π goes, then the 3
    t.key(pf::Key::Backspace);
    t.key(pf::Key::Backspace);
    assert!(t.tex(eq).ends_with(r"\frac{1}{}"), "{}", t.tex(eq));
    // the toolbar: a matrix where the caret is, then a row; the buttons follow
    let matrix = t.ui().find("me-matrix").unwrap();
    t.click(matrix);
    assert_eq!(t.ui().focused(), Some(eq), "the toolbar gives the focus back");
    let st = rf_math::edit_state(t.ui(), eq).unwrap();
    assert_eq!((st.structure, st.rows, st.cols), (Structure::Matrix, 2, 2));
    let row = t.ui().find("me-row").unwrap();
    assert_eq!(t.ui().get(row, "disabled").unwrap(), renderfi::Value::Bool(false));
    t.click(row);
    assert_eq!(rf_math::edit_state(t.ui(), eq).unwrap().rows, 3);
    t.type_text("7");
    t.save("matrix");
    // undo from the toolbar, three times: the 7, the row, the matrix
    let undo = t.ui().find("me-undo").unwrap();
    for _ in 0..3 {
        t.click(undo);
    }
    assert!(t.tex(eq).ends_with(r"\frac{1}{}"), "{}", t.tex(eq));
    // Tab leaves the formula
    t.key(pf::Key::Tab);
    assert_ne!(t.ui().focused(), Some(eq));
    assert!(!t.app.window().window.ime_state().unwrap().allowed, "no input method after the formula");
}
