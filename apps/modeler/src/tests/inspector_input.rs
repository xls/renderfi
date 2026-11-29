//! The inspector in the modeler leaves the app's input alone, docked or
//! over the window, as a browser's developer tools do: the 3D views, the
//! gizmo, the number fields and the timeline keep working. Only a pick
//! (the arrow, Ctrl+Shift+C) takes one click in the app. The layout
//! editor (Edit) is opt-in and works like a design tool: while it is on,
//! a click in the app selects an element and does not reach the app.
//! Its button works both ways, and while it is off the app has it all.
//!
//! The tools are add-ins of the UI here, as in main(): `Ui::input` gives
//! them each event first.

use super::*;
use crate::tool_panel;
use rf_app::rf_tool::Mode as Place;
use rf_app::tools::with_inspector;
use rf_widgets::dock::Dock;

struct I {
    t: T,
    dock: Dock,
}

impl I {
    fn new() -> I {
        let mut t = T::new();
        t.ui.set_mode(renderfi::Mode::Debug);
        rf_app::tools::install_with(&mut t.ui, rf_app::tools::Tools { profiler: false, protocol: rf_app::tools::Protocol::Off, ..Default::default() });
        let node = modeler::dock_node(&t.ui);
        let dock = Dock::attach(&mut t.ui, node).unwrap();
        let mut i = I { t, dock };
        i.turn();
        i
    }

    /// The tools' turn, then the app's frame (main() does the same).
    fn turn(&mut self) {
        let I { t, dock } = self;
        with_inspector(&mut t.ui, |i, ui| i.tool.tool.frame(ui));
        tool_panel::frame(&mut t.ui, dock);
        dock.frame(&mut t.ui);
        t.frame();
    }

    fn state(&mut self) -> (bool, bool) {
        with_inspector(&mut self.t.ui, |x, _| (x.tool.tool.is_picking(), x.tool.tool.is_editing())).unwrap()
    }

    /// Open the inspector over the window, or docked as a tab beside the
    /// properties. Docked, the Properties tab is shown again: the
    /// inspector waits in its hidden tab, as a user leaves it.
    fn open(&mut self, docked: bool) {
        let I { t, dock } = self;
        if docked {
            let open = with_inspector(&mut t.ui, |i, ui| tool_panel::INSPECTOR.toggle(ui, dock, &mut i.tool.tool)).unwrap();
            assert!(open.unwrap());
        } else {
            with_inspector(&mut t.ui, |i, ui| i.tool.tool.open(ui)).unwrap().unwrap();
        }
        self.turn();
        let place = with_inspector(&mut self.t.ui, |i, _| (i.tool.tool.is_open(), i.tool.tool.mode())).unwrap();
        assert_eq!(place, (true, if docked { Place::Panel } else { Place::Overlay }));
    }

    fn show_properties(&mut self) {
        let panel = self.dock.find_panel(&self.t.ui, "properties").unwrap();
        self.dock.activate(&mut self.t.ui, panel).unwrap();
        self.turn();
    }

    /// Click a button of the inspector's panel, wherever the panel is.
    fn click_panel(&mut self, class: &str) {
        let at = with_inspector(&mut self.t.ui, |i, app| {
            let ui = i.tool.tool.ui().unwrap_or(app);
            let r = ui.screen_rect(ui.find_by_class(class)[0]).unwrap();
            (r.x + r.width / 2.0, r.y + r.height / 2.0)
        })
        .unwrap();
        self.send_click(at);
    }

    /// A click as main() routes it: the tools' actions go to tool_panel.
    fn send_click(&mut self, (x, y): (f32, f32)) {
        for e in [Input::PointerMove { x, y }, Input::PointerDown { x, y, button: PointerButton::Primary, mods: NONE }, Input::PointerUp { x, y, button: PointerButton::Primary }] {
            let I { t, dock } = self;
            let actions = t.timeline.input(&mut t.ui, &mut t.widgets, &mut t.scene, e);
            let rest: Vec<_> = actions.into_iter().filter(|a| !tool_panel::action(&mut t.ui, dock, a)).collect();
            t.actions(rest);
            self.turn();
        }
    }

    /// Is a point of the app under the inspector's panel over the window?
    fn covered(&mut self, (x, y): (f32, f32)) -> bool {
        with_inspector(&mut self.t.ui, |i, _| {
            let Some(own) = i.tool.tool.ui() else { return false };
            let r = own.screen_rect(i.tool.tool.node("window").unwrap()).unwrap();
            x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
        })
        .unwrap()
    }

    /// Turn the editor on (Ctrl+Shift+E) when it is off: then a click in a
    /// view selects for the editor and does not reach the view.
    fn edit_clicks_select(&mut self) {
        if !self.state().1 {
            self.t.ui.input(Input::Key { key: Key::Char('E'), pressed: true, mods: CTRL_SHIFT });
            self.turn();
        }
        assert_eq!(self.state(), (false, true));
        let floor = self.t.part("view-persp", 0.08, 0.9);
        let cube = self.t.at("view-persp", self.t.cube_position());
        let before = self.t.doc().scene().selected().to_vec();
        self.t.click(floor, NONE);
        self.t.click(cube, NONE);
        assert_eq!(self.t.doc().scene().selected().to_vec(), before, "while editing, the view gets no click");
        assert!(with_inspector(&mut self.t.ui, |i, _| i.tool.tool.selected()).flatten().is_some());
    }

    /// The modeler works as without the inspector: a click in a view
    /// picks, the gizmo drags, a number field takes typed keys, the
    /// timeline's Play button plays (what is under the panel over the
    /// window is the panel's, so that is left out there).
    #[track_caller]
    fn app_works(&mut self) {
        let t = &mut self.t;
        let floor = t.part("view-persp", 0.08, 0.9);
        t.click(floor, NONE);
        assert!(t.doc().scene().selected().is_empty(), "a click on the floor");
        let cube = t.at("view-persp", t.cube_position());
        t.click(cube, NONE);
        assert_eq!(t.doc().scene().selected().len(), 1, "a click in the view picks the cube at {cube:?}");
        // the gizmo's x arrow, 1 unit to the right
        let start = t.cube_position();
        let (from, to) = (t.at("view-persp", start + Vec3::X * 0.6), t.at("view-persp", start + Vec3::X * 1.6));
        t.drag(from, to, PointerButton::Primary, NONE);
        let moved = t.cube_position() - start;
        assert!((moved.x - 1.0).abs() < 0.05 && moved.y.abs() < 1e-3, "the gizmo moves the cube: {moved:?}");
        // the timeline plays and pauses
        let play = t.ui.find("anim-play").unwrap();
        let r = t.ui.screen_rect(play).unwrap();
        let at = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        if !self.covered(at) {
            let t = &mut self.t;
            t.click(at, NONE);
            assert!(t.app.playing.is_some(), "Play plays");
            t.click(at, NONE);
            assert!(t.app.playing.is_none(), "and pauses");
        }
        // Location X of the Properties panel: typed in
        let t = &mut self.t;
        let grid = modeler::properties_node(&t.ui);
        let x_field = t.widgets.property_grid(grid).unwrap().editors("location")[0];
        let r = t.ui.screen_rect(x_field).unwrap();
        let at = (r.x + r.width * 0.5, r.y + r.height * 0.5);
        if !self.covered(at) {
            let t = &mut self.t;
            t.click(at, NONE);
            assert!(t.ui.editing().is_some(), "the number field edits");
            t.ch('1');
            t.input(Input::Text("1".into()));
            t.key(Key::Enter, NONE);
            assert_eq!(t.cube_position().x, 1.0, "the typed number moves the cube");
            // the app's keys work again: G X 1 Enter in the view
            let cube = t.at("view-persp", t.cube_position());
            t.move_to(cube);
            for c in ['g', 'x', '1'] {
                t.ch(c);
            }
            t.key(Key::Enter, NONE);
            assert_eq!(t.cube_position().x, 2.0, "the view's keys after the field");
        }
    }
}

fn passive(docked: bool) {
    let mut i = I::new();
    i.open(docked);
    if docked {
        i.show_properties();
    }
    assert_eq!(i.state(), (false, false));
    i.app_works();

    // a pick: the click in the view is the inspector's, and one pick ends it
    i.t.ui.input(Input::Key { key: Key::Char('C'), pressed: true, mods: CTRL_SHIFT });
    assert_eq!(i.state(), (true, false), "Ctrl+Shift+C starts a pick");
    let floor = i.t.part("view-persp", 0.08, 0.9);
    i.t.click(floor, NONE);
    assert_eq!(i.state(), (false, false), "one pick ends it");
    let cube = i.t.at("view-persp", i.t.cube_position());
    i.t.click(cube, NONE);
    let selected = i.t.doc().scene().selected().len();
    assert_eq!(selected, 1, "after the pick the view's clicks are the app's");
    // Escape ends a pick that waits
    i.t.ui.input(Input::Key { key: Key::Char('C'), pressed: true, mods: CTRL_SHIFT });
    i.t.input(Input::Key { key: Key::Escape, pressed: true, mods: NONE });
    assert_eq!(i.state(), (false, false), "Escape ends the pick");
    i.app_works();

    // Edit on: a click in the view selects an element for the editor, the view does not get it
    i.edit_clicks_select();
    // Edit off: the app has all its input again
    i.t.ui.input(Input::Key { key: Key::Char('E'), pressed: true, mods: CTRL_SHIFT });
    i.turn();
    assert_eq!(i.state(), (false, false));
    i.app_works();
}

#[test]
fn a_docked_inspector_leaves_the_modeler_its_input() {
    passive(true);
}

#[test]
fn an_inspector_over_the_window_leaves_the_modeler_its_input() {
    passive(false);
}

/// The user's case: docked, Edit clicked in the panel. The Edit button
/// ends it again, the Pick button works both ways, and the modeler
/// works all the time.
#[test]
fn the_docked_panels_edit_and_pick_buttons_work_both_ways() {
    let mut i = I::new();
    i.open(true);
    i.click_panel("ins-edit");
    assert_eq!(i.state(), (false, true), "Edit");
    i.click_panel("ins-pick");
    assert_eq!(i.state(), (true, true), "Pick while editing");
    i.click_panel("ins-pick");
    assert_eq!(i.state(), (false, true), "Pick again ends it");
    i.click_panel("ins-edit");
    assert_eq!(i.state(), (false, false), "Edit again ends it");
    i.show_properties();
    i.app_works();
    // the user's way out: Edit on, then Escape with nothing selected
    i.edit_clicks_select();
    for _ in 0..2 {
        i.t.input(Input::Key { key: Key::Escape, pressed: true, mods: NONE });
    }
    assert_eq!(i.state(), (false, false), "Escape selects nothing, then ends the editor");
    i.app_works();
}
