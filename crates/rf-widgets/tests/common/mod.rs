//! The harness of the widget tests: rf-testkit's `TestApp` with the
//! widgets, and a few helpers for points, nodes and popups.
#![allow(dead_code)]

use renderfi::{Action, Input, Modifiers, NodeId, Rect};
use rf_testkit::TestApp;
use rf_widgets::Widgets;

pub const W: f32 = 800.0;
pub const H: f32 = 600.0;

pub type Test = TestApp<Widgets>;

/// Helpers on top of `TestApp` that the widget tests share.
pub trait WidgetTest {
    /// The markup with the widgets in an 800 x 600 window; styling must not warn.
    fn open(markup: &str) -> Self;
    fn update(&mut self);
    fn input(&mut self, event: Input) -> Vec<Action>;
    fn names(actions: &[Action]) -> Vec<String>;
    /// Press at `from`, move to `to` in 4 steps, release, with modifier keys held.
    fn drag_mods(&mut self, from: (f32, f32), to: (f32, f32), mods: Modifiers) -> Vec<Action>;
    fn by_id(&self, id: &str) -> NodeId;
    fn rect_of(&self, node: NodeId) -> Rect;
    fn center_of(&self, node: NodeId) -> (f32, f32);
    /// The centre of the node with this id.
    fn at(&self, id: &str) -> (f32, f32);
    fn popup(&self) -> Option<NodeId>;
    /// The rows of the open popup list.
    fn rows(&self) -> Vec<NodeId>;
    fn row_text(&self, row: NodeId) -> String;
    fn row_texts(&self) -> Vec<String>;
    /// A point on no widget.
    fn outside(&self) -> (f32, f32);
}

impl WidgetTest for Test {
    fn open(markup: &str) -> Test {
        let mut t = TestApp::markup(markup, (W, H));
        t.expect_no_problems();
        t
    }

    fn update(&mut self) {
        self.frame();
    }

    fn input(&mut self, event: Input) -> Vec<Action> {
        self.send(event).0
    }

    fn names(actions: &[Action]) -> Vec<String> {
        actions.iter().map(|a| format!("{}/{}", a.name, a.event)).collect()
    }

    fn drag_mods(&mut self, from: (f32, f32), to: (f32, f32), mods: Modifiers) -> Vec<Action> {
        self.hold(mods);
        let a = self.drag_steps(from, to, 4).0;
        self.hold(Modifiers::default());
        a
    }

    fn by_id(&self, id: &str) -> NodeId {
        self.ui.find(id).unwrap_or_else(|| panic!("no node #{id}"))
    }

    fn rect_of(&self, node: NodeId) -> Rect {
        self.ui.layout(node).expect("laid out").rect
    }

    fn center_of(&self, node: NodeId) -> (f32, f32) {
        let r = self.rect_of(node);
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    fn at(&self, id: &str) -> (f32, f32) {
        self.center_of(self.by_id(id))
    }

    fn popup(&self) -> Option<NodeId> {
        self.app.popup_node()
    }

    fn rows(&self) -> Vec<NodeId> {
        let p = self.popup().expect("a popup is open");
        let row = self.ui.context().registry().find(self.ui.context().intern("popup-item")).unwrap();
        self.ui.context().node(p).unwrap().children.iter().copied().filter(|&c| self.ui.context().node(c).unwrap().ty == row).collect()
    }

    fn row_text(&self, row: NodeId) -> String {
        let kids = &self.ui.context().node(row).unwrap().children;
        kids.iter().find_map(|&k| self.ui.get(k, "text").ok().and_then(|v| v.as_str().map(str::to_string)).filter(|s| !s.is_empty())).unwrap_or_default()
    }

    fn row_texts(&self) -> Vec<String> {
        self.rows().into_iter().map(|r| self.row_text(r)).collect()
    }

    fn outside(&self) -> (f32, f32) {
        (700.0, 500.0)
    }
}

/// Check the parts a native widget gives to tools: each one has a size
/// and lies inside `view`; with `nested`, children lie inside their parent.
pub fn check_regions(parts: &[renderfi::Region], view: Rect, nested: bool) {
    fn within(inner: &Rect, outer: &Rect) -> bool {
        inner.x >= outer.x - 0.5 && inner.y >= outer.y - 0.5 && inner.x + inner.width <= outer.x + outer.width + 0.5 && inner.y + inner.height <= outer.y + outer.height + 0.5
    }
    fn walk(parts: &[renderfi::Region], view: &Rect, parent: Option<&Rect>, nested: bool, path: &str) {
        for p in parts {
            let path = format!("{path}/{}", p.key());
            assert!(p.rect.width > 0.0 && p.rect.height > 0.0, "{path}: empty {:?}", p.rect);
            assert!(within(&p.rect, view), "{path}: {:?} not in the widget {view:?}", p.rect);
            if let Some(outer) = parent.filter(|_| nested) {
                assert!(within(&p.rect, outer), "{path}: {:?} not in its parent {outer:?}", p.rect);
            }
            walk(&p.children, view, Some(&p.rect), nested, &path);
        }
    }
    walk(parts, &view, None, nested, "");
}

/// The path of the part of `node` at the middle of `r`.
pub fn part_at_middle(ui: &renderfi::Ui, node: NodeId, r: Rect) -> Option<String> {
    ui.region_at(node, r.x + r.width / 2.0, r.y + r.height / 2.0)
}
