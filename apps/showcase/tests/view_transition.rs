//! The view transition demo (`transitions/view`) frame by frame, in the
//! whole showcase window: the parts of the transition are drawn above
//! everything, the card morphs, and nothing without a name scales.
//! With `RF_VT_FRAMES=1` the frames go to `out/view-transition/` as PNG
//! (to look at; never committed).

use renderfi::{Action, Input, NodeId, Ui};
use rf_testkit::{Driver, TestApp};
use rf_widgets::skin::Scheme;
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

fn open() -> TestApp<App> {
    let mut ui = showcase::new_ui(Some(1));
    ui.set_time(0.0);
    let show = showcase::load_named(&mut ui, "default", Scheme::Dark);
    let mut t = TestApp::new(ui, App(show), showcase::SIZE);
    t.settle();
    let i = showcase::demos::find("transitions/view").unwrap();
    t.app.0.open(&mut t.ui, i);
    t.settle();
    t
}

fn first_card(t: &TestApp<App>) -> NodeId {
    t.ui.select(".copy .card.a").unwrap()[0]
}

#[test]
fn the_view_transition_demo_frame_by_frame() {
    let mut t = open();
    let keep = rf_util::env::on("RF_VT_FRAMES");
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/view-transition");
    let card = first_card(&t);
    let before = t.screenshot();
    if keep {
        t.save_screenshot(&dir.join("0-before.png"));
    }
    let r = t.ui.screen_rect(card).unwrap();
    t.click((r.x + 20.0, r.y + 20.0));
    for i in 1..=10 {
        t.advance(0.045);
        if keep {
            t.save_screenshot(&dir.join(format!("{i}.png")));
        }
    }
    t.settle();
    let after = t.screenshot();
    if keep {
        t.save_screenshot(&dir.join("z-after.png"));
    }
    assert_ne!(before.hash(), after.hash());
    assert!(!t.ui.view_transition_active());
}
