//! The showcase's two bars stay one line at common window widths in every
//! skin: the header (#bar: the title, the tagline, the frame rate, the
//! skin switch, Copy CSS, Dark) and the demo's tool bar (#tools: the
//! demo's title and text, Replay, Reset, Speed, Stress, Reduced motion,
//! Profiler). The texts give up their room first (they end in an
//! ellipsis), then the less important buttons show only their icons.

use renderfi::{NodeId, Ui};
use rf_testkit::{Driver, TestApp};
use rf_widgets::skin::{Scheme, Skin};
use showcase::Showcase;

struct App(Showcase);

impl Driver for App {
    fn input(&mut self, ui: &mut Ui, event: renderfi::Input) -> Vec<renderfi::Action> {
        self.0.input(ui, event)
    }
    fn take(&mut self, ui: &mut Ui, actions: Vec<renderfi::Action>) -> Vec<renderfi::Action> {
        self.0.take(ui, actions)
    }
    fn frame(&mut self, ui: &mut Ui) -> bool {
        self.0.frame(ui)
    }
    fn wake_at(&self) -> Option<f64> {
        self.0.wake_at()
    }
}

const WIDTHS: [f32; 4] = [1280.0, 1100.0, 1024.0, 900.0];

/// What is wrong with the bar `id` at `width`: children on more than one
/// row, or past the bar's right edge.
fn problems(ui: &Ui, id: &str, width: f32) -> Vec<String> {
    let bar = ui.find(id).unwrap();
    let r = ui.layout(bar).unwrap().rect;
    let kids: Vec<NodeId> = ui.context().node(bar).unwrap().children.to_vec();
    let mut out = Vec::new();
    let shown: Vec<(NodeId, renderfi::Rect)> = kids.iter().filter_map(|&k| Some((k, ui.layout(k)?.rect))).filter(|(_, r)| r.width > 0.0 && r.height > 0.0).collect();
    let middle = |r: &renderfi::Rect| r.y + r.height / 2.0;
    let first = shown.first().map(|(_, r)| middle(r)).unwrap_or(0.0);
    for (k, kr) in &shown {
        if (middle(kr) - first).abs() > 2.0 {
            out.push(format!("{id} at {width}: {} is on another row (y {} not {})", ui.describe(*k), middle(kr), first));
        }
        if kr.x + kr.width > r.x + r.width + 0.5 || kr.x + kr.width > width + 0.5 {
            out.push(format!("{id} at {width}: {} ends at {} past {}", ui.describe(*k), kr.x + kr.width, (r.x + r.width).min(width)));
        }
    }
    out
}

#[test]
fn the_header_and_the_tool_bar_stay_one_line() {
    let mut all = Vec::new();
    for skin in Skin::ALL {
        let mut ui = showcase::new_ui(Some(1));
        ui.set_time(0.0);
        let show = showcase::load(&mut ui, skin, Scheme::Dark);
        let mut t = TestApp::new(ui, App(show), showcase::SIZE);
        t.settle();
        for width in WIDTHS {
            t.set_size(width, showcase::SIZE.1);
            t.settle();
            for id in ["bar", "tools"] {
                all.extend(problems(&t.ui, id, width).into_iter().map(|p| format!("{}: {p}", skin.name())));
            }
            // the texts gave up room, but they still show something
            let w = |sel: &str| t.ui.layout(t.ui.select(sel).unwrap()[0]).unwrap().rect.width;
            let (tagline, heading) = (w("#tagline"), w("#tools > .heading"));
            if width >= 1024.0 && (tagline < 40.0 || heading < 100.0) {
                all.push(format!("{} at {width}: the tagline is {tagline} wide, the demo's title {heading}", skin.name()));
            }
        }
    }
    assert!(all.is_empty(), "{}", all.join("\n"));
}
