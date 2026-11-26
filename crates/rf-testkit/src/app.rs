//! [`TestApp`]: a headless app with a fixed size, a fake clock and
//! deterministic frames, driven like a user would drive it.

use crate::driver::Driver;
use crate::locator::{Found, Locator, Scene, screen_rect, visible_rect};
use crate::report::{describe, excerpt, overview};
use renderfi::{AccessNode, Action, Input, Key, Modifiers, NodeId, PointerButton, Rect, Ui, Value};
use rf_widgets::Widgets;
use std::ops::{Deref, DerefMut};

/// Clock step of [`TestApp::tick`], [`TestApp::wait_for`] and [`TestApp::settle`]: one frame at 60 Hz.
pub const STEP: f64 = 1.0 / 60.0;
/// How long [`TestApp::wait_for`] and [`TestApp::settle`] wait (seconds on the fake clock).
pub const TIMEOUT: f64 = 5.0;
/// Most rounds of update and `Driver::frame` in one frame.
const ROUNDS: usize = 8;
/// Two clicks at the same spot closer than this are a double-click (`renderfi`'s
/// double-click time and a little more).
const DOUBLE_CLICK_GAP: f64 = 0.41;
/// Steps of a drag when none are given.
pub const DRAG_STEPS: usize = 5;

/// Where a pointer action goes: an element ([`Locator`]) or a point.
#[derive(Clone, Debug)]
pub enum Target {
    Locator(Locator),
    Point(f32, f32),
}

impl From<Locator> for Target {
    fn from(l: Locator) -> Target {
        Target::Locator(l)
    }
}

impl From<&Locator> for Target {
    fn from(l: &Locator) -> Target {
        Target::Locator(l.clone())
    }
}

impl From<(f32, f32)> for Target {
    fn from((x, y): (f32, f32)) -> Target {
        Target::Point(x, y)
    }
}

/// The actions the app got during one step (a click, a key, a drag).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Actions(pub Vec<Action>);

impl Deref for Actions {
    type Target = Vec<Action>;
    fn deref(&self) -> &Vec<Action> {
        &self.0
    }
}

impl DerefMut for Actions {
    fn deref_mut(&mut self) -> &mut Vec<Action> {
        &mut self.0
    }
}

impl IntoIterator for Actions {
    type Item = Action;
    type IntoIter = std::vec::IntoIter<Action>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl Actions {
    /// `"name/event"` of each action, for short asserts.
    pub fn names(&self) -> Vec<String> {
        self.0.iter().map(|a| format!("{}/{}", a.name, a.event)).collect()
    }

    pub fn has(&self, name: &str) -> bool {
        self.0.iter().any(|a| &*a.name == name)
    }

    /// The first action called `name`; fails with the list of actions if there is none.
    #[track_caller]
    pub fn expect(&self, name: &str) -> &Action {
        self.0.iter().find(|a| &*a.name == name).unwrap_or_else(|| panic!("expected the action {name:?}, got {:?}", self.names()))
    }

    /// The first action called `name` with this `event` ("click", "change", ...).
    #[track_caller]
    pub fn expect_event(&self, name: &str, event: &str) -> &Action {
        self.0.iter().find(|a| &*a.name == name && a.event == event).unwrap_or_else(|| panic!("expected the action {name}/{event}, got {:?}", self.names()))
    }

    #[track_caller]
    pub fn expect_none(&self) {
        assert!(self.0.is_empty(), "expected no actions, got {:?}", self.names());
    }
}

/// What must be true of an element before a pointer action uses it.
#[derive(Clone, Copy, PartialEq)]
enum Need {
    /// Visible, enabled and not covered: clicks, presses.
    Act,
    /// Visible and not covered: hovers, wheels.
    Reach,
    /// Visible: where a drag ends (the dragged thing may cover it).
    See,
}

/// A headless app: a [`Ui`], the app's parts (`D`, see [`Driver`]), a fixed
/// window size and a fake clock that starts at 0 and moves only when the
/// test says so. Each input event is followed by a frame, so the tree is
/// always laid out and up to date.
pub struct TestApp<D: Driver = Widgets> {
    pub ui: Ui,
    /// The app's parts and logic.
    pub app: D,
    size: (f32, f32),
    step: f64,
    timeout: f64,
    held: Modifiers,
    /// Time and place of the last click (for the double-click gap).
    last_click: Option<(f64, f32, f32)>,
    /// Actions of the current step.
    step_actions: Vec<Action>,
    /// Every action since the last `take_log`.
    log: Vec<Action>,
}

impl TestApp<Widgets> {
    /// A `Ui` with the `rf-widgets` and dock types and the widgets' default look,
    /// rendering on the calling thread.
    pub fn widgets_ui() -> Ui {
        let mut ui = Ui::with_threads(1);
        rf_widgets::dock::register(&mut ui).expect("dock types");
        rf_widgets::register(&mut ui).expect("widget types");
        ui.set_stylesheet("widgets", rf_widgets::STYLE).expect("widget style");
        ui
    }

    /// Load `markup` as the root of `ui` and make its widgets.
    #[track_caller]
    pub fn with_widgets(mut ui: Ui, markup: &str, size: (f32, f32)) -> TestApp<Widgets> {
        ui.set_time(0.0);
        let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("markup: {e:#?}"));
        ui.set_root(root).expect("root");
        ui.update(size.0, size.1);
        let widgets = Widgets::new(&mut ui).expect("widgets");
        TestApp::new(ui, widgets, size)
    }

    /// [`TestApp::with_widgets`] on a [`TestApp::widgets_ui`].
    #[track_caller]
    pub fn markup(markup: &str, size: (f32, f32)) -> TestApp<Widgets> {
        Self::with_widgets(Self::widgets_ui(), markup, size)
    }
}

impl<D: Driver> TestApp<D> {
    /// Wrap a `Ui` that has its root and the app's parts. Sets the clock to
    /// 0 and makes the first frame.
    pub fn new(mut ui: Ui, app: D, size: (f32, f32)) -> TestApp<D> {
        ui.set_time(0.0);
        let mut t = TestApp { ui, app, size, step: STEP, timeout: TIMEOUT, held: Modifiers::default(), last_click: None, step_actions: Vec::new(), log: Vec::new() };
        t.frame();
        t
    }

    // ---- size, clock and frames ------------------------------------------------------

    pub fn size(&self) -> (f32, f32) {
        self.size
    }

    /// Resize the window and make a frame.
    pub fn set_size(&mut self, width: f32, height: f32) {
        self.size = (width, height);
        self.frame();
    }

    /// The clock step of `tick`, `wait_for` and `settle` (default [`STEP`]).
    pub fn set_step(&mut self, seconds: f64) {
        self.step = seconds;
    }

    /// How long `wait_for` and `settle` wait (default [`TIMEOUT`]).
    pub fn set_timeout(&mut self, seconds: f64) {
        self.timeout = seconds;
    }

    pub fn now(&self) -> f64 {
        self.ui.now()
    }

    /// One frame: update and let the app's parts react, a few rounds while
    /// they change things (popups are placed after their first layout),
    /// then update again. Actions made during the frame (by native widgets)
    /// go to the app. True if the picture changed.
    pub fn frame(&mut self) -> bool {
        let before = self.ui.paint_state();
        let (w, h) = self.size;
        for _ in 0..ROUNDS {
            self.ui.update(w, h);
            if !self.app.frame(&mut self.ui) {
                break;
            }
        }
        self.ui.update(w, h);
        let made = self.ui.take_actions();
        if !made.is_empty() {
            let rest = self.app.take(&mut self.ui, made);
            self.dispatch(rest);
        }
        self.ui.paint_state() != before
    }

    /// Move the clock on by `seconds` and make a frame.
    pub fn advance(&mut self, seconds: f64) {
        self.ui.set_time(self.ui.now() + seconds);
        self.frame();
    }

    /// One clock step and a frame.
    pub fn tick(&mut self) {
        self.advance(self.step);
    }

    /// Run frames, moving the clock, until nothing changes: no transition
    /// or animation runs, no image is loading, no part waits for a time (a
    /// tooltip delay is jumped over). Returns the seconds it took.
    #[track_caller]
    pub fn settle(&mut self) -> f64 {
        let start = self.now();
        let real = std::time::Instant::now();
        loop {
            let changed = self.frame();
            let loading = self.ui.images_loading() > 0;
            let busy = changed || self.ui.is_animating();
            let now = self.now();
            let wake = self.app.wake_at().filter(|&t| t > now);
            if !busy && !loading && wake.is_none() {
                return now - start;
            }
            if now - start > self.timeout || real.elapsed().as_secs() > 30 {
                panic!("settle: still changing after {:.2} s (animating: {}, loading images: {loading}, wake at: {wake:?})\n{}", now - start, self.ui.is_animating(), overview(&self.ui, 40));
            }
            if loading && !busy {
                // decoding runs on real threads: give it real time
                std::thread::sleep(std::time::Duration::from_millis(1));
                continue;
            }
            self.ui.set_time(if busy { now + self.step } else { wake.unwrap_or(now + self.step) });
        }
    }

    /// Run frames, moving the clock a step each time, until `cond` is true.
    /// Fails after the timeout. While images load, frames run on real time
    /// and the clock waits. Returns the seconds it took on the clock.
    #[track_caller]
    pub fn wait_for(&mut self, cond: impl FnMut(&Self) -> bool) -> f64 {
        self.wait_until("the condition", cond)
    }

    #[track_caller]
    pub fn wait_for_visible(&mut self, loc: &Locator) -> f64 {
        self.wait_until(&format!("{loc} to be visible"), |t| t.is_visible(loc))
    }

    #[track_caller]
    pub fn wait_for_hidden(&mut self, loc: &Locator) -> f64 {
        self.wait_until(&format!("{loc} to be hidden"), |t| !t.is_visible(loc))
    }

    #[track_caller]
    pub fn wait_for_count(&mut self, loc: &Locator, n: usize) -> f64 {
        self.wait_until(&format!("{loc} to find {n}"), |t| t.count(loc) == n)
    }

    #[track_caller]
    fn wait_until(&mut self, what: &str, mut cond: impl FnMut(&Self) -> bool) -> f64 {
        let start = self.now();
        let real = std::time::Instant::now();
        loop {
            if cond(self) {
                return self.now() - start;
            }
            let waited = self.now() - start;
            if waited >= self.timeout || real.elapsed().as_secs() > 30 {
                panic!("wait_for {what}: not true after {waited:.2} s\n{}", overview(&self.ui, 40));
            }
            if self.ui.images_loading() > 0 {
                std::thread::sleep(std::time::Duration::from_millis(1));
                self.frame();
            } else {
                self.tick();
            }
        }
    }

    // ---- finding elements ----------------------------------------------------------

    /// What `loc` finds now.
    pub fn resolve(&self, loc: &Locator) -> Vec<Found> {
        loc.resolve(&self.ui)
    }

    pub fn count(&self, loc: &Locator) -> usize {
        self.resolve(loc).len()
    }

    /// The one element `loc` finds. Fails when it finds none or more than one.
    #[track_caller]
    pub fn find(&self, loc: &Locator) -> Found {
        let all = self.resolve(loc);
        match all.len() {
            1 => all[0],
            0 => panic!("{loc}: found nothing. The tree:\n{}", overview(&self.ui, 60)),
            n => {
                let list: Vec<String> = all.iter().take(10).map(|f| format!("  {}", describe(&self.ui, f.node))).collect();
                panic!("{loc}: found {n} elements, want one (use .nth(i), .first() or a filter):\n{}", list.join("\n"))
            }
        }
    }

    /// The node of the one element `loc` finds.
    #[track_caller]
    pub fn node(&self, loc: &Locator) -> NodeId {
        self.find(loc).node
    }

    pub fn is_visible(&self, loc: &Locator) -> bool {
        self.resolve(loc).iter().any(|f| visible_rect(&self.ui, f).is_ok())
    }

    #[track_caller]
    pub fn is_enabled(&self, loc: &Locator) -> bool {
        let f = self.find(loc);
        !Scene::new(&self.ui).disabled(&f)
    }

    /// The part of the element a user sees, in window coordinates.
    #[track_caller]
    pub fn rect(&self, loc: &Locator) -> Rect {
        let f = self.find(loc);
        visible_rect(&self.ui, &f).unwrap_or_else(|why| panic!("{loc} is hidden: {why}\n{}", excerpt(&self.ui, f.node)))
    }

    /// The centre of the part of the element a user sees.
    #[track_caller]
    pub fn center(&self, loc: &Locator) -> (f32, f32) {
        let r = self.rect(loc);
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    /// The shown text inside the element (translated; for a part of a native widget, its name).
    #[track_caller]
    pub fn text(&self, loc: &Locator) -> String {
        let f = self.find(loc);
        Scene::new(&self.ui).text_of(&f)
    }

    /// The element's accessibility node (without children).
    #[track_caller]
    pub fn access(&self, loc: &Locator) -> AccessNode {
        let f = self.find(loc);
        let scene = Scene::new(&self.ui);
        scene.access_of(&f).cloned().unwrap_or_else(|| panic!("{loc} is not in the accessibility tree\n{}", excerpt(&self.ui, f.node)))
    }

    /// The value a user sees: a field's text, a slider's or a number-field's
    /// value (the accessibility value), else the `value` property.
    #[track_caller]
    pub fn value(&self, loc: &Locator) -> Option<String> {
        let f = self.find(loc);
        let scene = Scene::new(&self.ui);
        if let Some(v) = scene.access_of(&f).and_then(|a| a.value.clone()) {
            return Some(v);
        }
        self.ui.get(f.node, "value").ok().filter(|v| *v != Value::Null).map(|v| match v {
            Value::String(s) => s.to_string(),
            v => self.ui.format_value(&v),
        })
    }

    /// Checked (checkboxes, toggles, checkable menu items), from the
    /// accessibility tree or the `checked` property.
    #[track_caller]
    pub fn is_checked(&self, loc: &Locator) -> bool {
        let f = self.find(loc);
        let scene = Scene::new(&self.ui);
        scene.access_of(&f).and_then(|a| a.checked).unwrap_or_else(|| self.ui.get(f.node, "checked") == Ok(Value::Bool(true)))
    }

    /// The value of a property after the stylesheets (see `Ui::computed`).
    #[track_caller]
    pub fn computed(&self, loc: &Locator, prop: &str) -> Value {
        let f = self.find(loc);
        self.ui.computed(f.node, prop).unwrap_or_else(|| panic!("{loc}: no property {prop:?}\n{}", excerpt(&self.ui, f.node)))
    }

    /// Has the keyboard focus, itself or a node inside it.
    #[track_caller]
    pub fn is_focused(&self, loc: &Locator) -> bool {
        let f = self.find(loc);
        self.ui.focused().or(self.ui.editing()).is_some_and(|n| self.ui.context().tree().is_ancestor(f.node, n))
    }

    // ---- actions ------------------------------------------------------------------

    /// The actions of the last step.
    pub fn actions(&self) -> Actions {
        Actions(self.step_actions.clone())
    }

    /// The action called `name` from the last step; fails if there is none.
    #[track_caller]
    pub fn expect_action(&self, name: &str) -> Action {
        self.actions().expect(name).clone()
    }

    /// Every action since the last call (or since the start).
    pub fn take_log(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.log)
    }

    fn dispatch(&mut self, actions: Vec<Action>) {
        for a in &actions {
            self.app.handle(&mut self.ui, a);
        }
        self.log.extend(actions.iter().cloned());
        self.step_actions.extend(actions);
    }

    fn begin(&mut self) {
        self.step_actions.clear();
    }

    fn end(&self) -> Actions {
        self.actions()
    }

    fn event(&mut self, event: Input) {
        if let Input::PointerDown { mods, .. } | Input::Key { mods, .. } = &event {
            self.ui.set_modifiers(*mods);
        }
        let rest = self.app.input(&mut self.ui, event);
        self.dispatch(rest);
        self.frame();
    }

    /// Send one input event as it is (no checks) and make a frame.
    pub fn send(&mut self, event: Input) -> Actions {
        self.begin();
        self.event(event);
        self.end()
    }

    // ---- the pointer ---------------------------------------------------------------

    /// Hold modifier keys for the following pointer and key events
    /// (`Modifiers::default()` lets them go).
    pub fn hold(&mut self, mods: Modifiers) {
        self.held = mods;
        self.ui.set_modifiers(mods);
    }

    fn mods(&self, extra: Modifiers) -> Modifiers {
        let h = self.held;
        Modifiers { shift: h.shift || extra.shift, ctrl: h.ctrl || extra.ctrl, alt: h.alt || extra.alt, logo: h.logo || extra.logo }
    }

    /// The point a pointer action goes to. For an element: its centre (or
    /// its offset), after checking that a user could do it there.
    #[track_caller]
    fn point(&mut self, target: &Target, need: Need, what: &str) -> (f32, f32) {
        let loc = match target {
            Target::Point(x, y) => return (*x, *y),
            Target::Locator(l) => l,
        };
        let mut f = self.find(loc);
        if visible_rect(&self.ui, &f).is_err() && self.scroll_into_view(&f) {
            f = self.find(loc);
        }
        let ui = &self.ui;
        let fail = |why: String| -> ! { panic!("{what} {loc}: {why}\n{}", excerpt(ui, f.node)) };
        let seen = visible_rect(ui, &f).unwrap_or_else(|why| fail(format!("the element is hidden: {why}")));
        if need == Need::Act && Scene::new(ui).disabled(&f) {
            fail("the element is disabled".into());
        }
        let (x, y) = match loc.point_offset() {
            Some((ox, oy)) => {
                let r = screen_rect(ui, &f);
                (r.x + ox, r.y + oy)
            }
            None => (seen.x + seen.width / 2.0, seen.y + seen.height / 2.0),
        };
        if need != Need::See {
            let hit = ui.hit_test(x, y);
            let tree = ui.context().tree();
            let through = ui.layout(f.node).is_some_and(|l| l.ignores_pointer);
            let ok = hit.is_some_and(|h| tree.is_ancestor(f.node, h) || (through && tree.is_ancestor(h, f.node)));
            if !ok {
                let by = hit.map_or_else(|| "nothing (no node takes the pointer there)".to_string(), |h| describe(ui, h));
                fail(format!("the point ({x}, {y}) hits {by}, not the element (is it covered?)"));
            }
        }
        (x, y)
    }

    /// Scroll the scroll containers around an element so that it shows.
    /// False if nothing could move.
    fn scroll_into_view(&mut self, f: &Found) -> bool {
        let mut moved = false;
        for a in crate::locator::ancestors(&self.ui, f.node).into_iter().skip(1) {
            let Some(l) = self.ui.layout(a) else { continue };
            if l.style.layout.overflow != rf_layout::Overflow::Scroll {
                continue;
            }
            let outer = screen_rect(&self.ui, &Found { node: a, virtual_id: 0, rect: l.rect });
            let r = screen_rect(&self.ui, f);
            let need = |lo: f32, len: f32, olo: f32, olen: f32| {
                if lo < olo {
                    lo - olo
                } else if lo + len > olo + olen {
                    (lo + len - olo - olen).min(lo - olo)
                } else {
                    0.0
                }
            };
            let (dx, dy) = (need(r.x, r.width, outer.x, outer.width), need(r.y, r.height, outer.y, outer.height));
            if dx != 0.0 || dy != 0.0 {
                let (sx, sy) = self.ui.scroll_offset(a);
                self.ui.set_scroll_offset(a, sx + dx, sy + dy);
                moved |= self.ui.scroll_offset(a) != (sx, sy);
            }
        }
        if moved {
            self.frame();
        }
        moved
    }

    /// Move the pointer over the target (no button). For tooltips and :hover.
    #[track_caller]
    pub fn hover(&mut self, target: impl Into<Target>) -> Actions {
        let (x, y) = self.point(&target.into(), Need::Reach, "hover");
        self.begin();
        self.event(Input::PointerMove { x, y });
        self.end()
    }

    /// Move the pointer out of the window.
    pub fn leave(&mut self) -> Actions {
        self.send(Input::PointerLeave)
    }

    #[track_caller]
    pub fn click(&mut self, target: impl Into<Target>) -> Actions {
        self.click_with(target, PointerButton::Primary, Modifiers::default())
    }

    #[track_caller]
    pub fn right_click(&mut self, target: impl Into<Target>) -> Actions {
        self.click_with(target, PointerButton::Secondary, Modifiers::default())
    }

    #[track_caller]
    pub fn double_click(&mut self, target: impl Into<Target>) -> Actions {
        let at = self.point(&target.into(), Need::Act, "double_click");
        self.clicks(at, PointerButton::Primary, Modifiers::default(), 2)
    }

    /// A click with any button and modifier keys (added to the held ones).
    #[track_caller]
    pub fn click_with(&mut self, target: impl Into<Target>, button: PointerButton, mods: Modifiers) -> Actions {
        let at = self.point(&target.into(), Need::Act, "click");
        self.clicks(at, button, mods, 1)
    }

    fn clicks(&mut self, (x, y): (f32, f32), button: PointerButton, mods: Modifiers, count: u32) -> Actions {
        // a click right after one at the same spot would be a double-click
        if let Some((t, lx, ly)) = self.last_click
            && self.now() - t < DOUBLE_CLICK_GAP
            && (x - lx).hypot(y - ly) <= 4.0
        {
            self.ui.set_time(t + DOUBLE_CLICK_GAP);
        }
        let mods = self.mods(mods);
        self.begin();
        self.event(Input::PointerMove { x, y });
        for _ in 0..count {
            self.event(Input::PointerDown { x, y, button, mods });
            self.event(Input::PointerUp { x, y, button });
        }
        self.last_click = Some((self.now(), x, y));
        self.end()
    }

    /// Move to the target and press the primary button (no release).
    #[track_caller]
    pub fn mouse_down(&mut self, target: impl Into<Target>) -> Actions {
        self.mouse_down_with(target, PointerButton::Primary, Modifiers::default())
    }

    #[track_caller]
    pub fn mouse_down_with(&mut self, target: impl Into<Target>, button: PointerButton, mods: Modifiers) -> Actions {
        let (x, y) = self.point(&target.into(), Need::Act, "mouse_down");
        let mods = self.mods(mods);
        self.begin();
        self.event(Input::PointerMove { x, y });
        self.event(Input::PointerDown { x, y, button, mods });
        self.end()
    }

    /// Release the primary button at the target (without moving there first).
    #[track_caller]
    pub fn mouse_up(&mut self, target: impl Into<Target>) -> Actions {
        self.mouse_up_with(target, PointerButton::Primary)
    }

    #[track_caller]
    pub fn mouse_up_with(&mut self, target: impl Into<Target>, button: PointerButton) -> Actions {
        let (x, y) = self.point(&target.into(), Need::See, "mouse_up");
        self.begin();
        self.event(Input::PointerUp { x, y, button });
        self.end()
    }

    /// Move the pointer to the target (with the buttons as they are).
    #[track_caller]
    pub fn move_to(&mut self, target: impl Into<Target>) -> Actions {
        let (x, y) = self.point(&target.into(), Need::See, "move_to");
        self.begin();
        self.event(Input::PointerMove { x, y });
        self.end()
    }

    /// Press on `from`, move to `to` in [`DRAG_STEPS`] steps, release.
    #[track_caller]
    pub fn drag(&mut self, from: impl Into<Target>, to: impl Into<Target>) -> Actions {
        self.drag_steps(from, to, DRAG_STEPS)
    }

    /// Press on `from`, move to `to` in `steps` steps, release.
    #[track_caller]
    pub fn drag_steps(&mut self, from: impl Into<Target>, to: impl Into<Target>, steps: usize) -> Actions {
        let (fx, fy) = self.point(&from.into(), Need::Act, "drag from");
        let (tx, ty) = self.point(&to.into(), Need::See, "drag to");
        let (button, mods) = (PointerButton::Primary, self.mods(Modifiers::default()));
        self.begin();
        self.event(Input::PointerMove { x: fx, y: fy });
        self.event(Input::PointerDown { x: fx, y: fy, button, mods });
        let steps = steps.max(1);
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            self.event(Input::PointerMove { x: fx + (tx - fx) * t, y: fy + (ty - fy) * t });
        }
        self.event(Input::PointerUp { x: tx, y: ty, button });
        self.end()
    }

    /// Drag the target by `(dx, dy)` pixels.
    #[track_caller]
    pub fn drag_by(&mut self, target: impl Into<Target>, dx: f32, dy: f32) -> Actions {
        let (x, y) = self.point(&target.into(), Need::Act, "drag");
        self.drag_steps((x, y), (x + dx, y + dy), DRAG_STEPS)
    }

    /// Move over the target and turn the wheel (positive `dy` scrolls the content up).
    #[track_caller]
    pub fn wheel(&mut self, target: impl Into<Target>, dx: f32, dy: f32) -> Actions {
        let (x, y) = self.point(&target.into(), Need::Reach, "wheel");
        self.begin();
        self.event(Input::PointerMove { x, y });
        self.event(Input::Wheel { dx, dy });
        self.end()
    }

    /// Drag data from outside the app (a file manager, another app) over
    /// the target and drop it: `drop_data(id("outliner"), "text/uri-list",
    /// b"file:///tmp/a.png\r\n")`.
    #[track_caller]
    pub fn drop_data(&mut self, target: impl Into<Target>, mime: &str, data: &[u8]) -> Actions {
        let (x, y) = self.point(&target.into(), Need::See, "drop_data");
        self.begin();
        self.event(Input::DropEnter { x, y, mimes: vec![mime.into()] });
        self.event(Input::DropMove { x, y });
        self.event(Input::Drop { x, y, mime: mime.into(), data: data.to_vec() });
        self.end()
    }

    // ---- the keyboard ---------------------------------------------------------------

    /// Press and release a key given by name: `"Enter"`, `"Ctrl+S"`,
    /// `"Shift+Tab"` (see [`crate::keys::parse`]).
    #[track_caller]
    pub fn press(&mut self, combo: &str) -> Actions {
        let (key, mods) = crate::keys::parse(combo).unwrap_or_else(|e| panic!("press: {e}"));
        self.key_with(key, mods)
    }

    pub fn key(&mut self, key: Key) -> Actions {
        self.key_with(key, Modifiers::default())
    }

    /// Press and release `key` with modifier keys (added to the held ones).
    pub fn key_with(&mut self, key: Key, mods: Modifiers) -> Actions {
        let mods = self.mods(mods);
        self.begin();
        self.event(Input::Key { key: key.clone(), pressed: true, mods });
        self.event(Input::Key { key, pressed: false, mods });
        self.end()
    }

    pub fn key_down(&mut self, key: Key, mods: Modifiers) -> Actions {
        let mods = self.mods(mods);
        self.send(Input::Key { key, pressed: true, mods })
    }

    pub fn key_up(&mut self, key: Key, mods: Modifiers) -> Actions {
        let mods = self.mods(mods);
        self.send(Input::Key { key, pressed: false, mods })
    }

    /// Type text into the focused field, one character at a time.
    pub fn type_text(&mut self, text: &str) -> Actions {
        self.begin();
        for c in text.chars() {
            self.event(Input::Text(c.to_string()));
        }
        self.end()
    }

    /// Click the target, select all its text and replace it with `text`
    /// (an input, a textarea, a number-field). Does not press Enter.
    #[track_caller]
    pub fn fill(&mut self, target: impl Into<Target>, text: &str) -> Actions {
        let target = target.into();
        let at = self.point(&target, Need::Act, "fill");
        let mut out = self.clicks(at, PointerButton::Primary, Modifiers::default(), 1).0;
        if self.ui.editing().is_none() {
            panic!("fill {target:?}: the click did not start editing a text field");
        }
        out.extend(self.key_with(Key::Char('a'), Modifiers { ctrl: true, ..Modifiers::default() }).0);
        out.extend(self.send(if text.is_empty() { Input::Key { key: Key::Backspace, pressed: true, mods: Modifiers::default() } } else { Input::Text(text.into()) }).0);
        self.step_actions = out;
        self.end()
    }

    /// Give the element the keyboard focus (an input starts editing).
    #[track_caller]
    pub fn focus(&mut self, loc: &Locator) -> Actions {
        let n = self.node(loc);
        self.begin();
        self.ui.focus(Some(n));
        self.frame();
        self.end()
    }

    /// Press Tab: the focus moves to the next focusable element.
    pub fn tab(&mut self) -> Actions {
        self.key(Key::Tab)
    }

    pub fn shift_tab(&mut self) -> Actions {
        self.key_with(Key::Tab, Modifiers { shift: true, ..Modifiers::default() })
    }

    // ---- checks -------------------------------------------------------------------

    /// Assertions about what `loc` finds: `app.expect(css("#ok")).visible().text("OK")`.
    pub fn expect(&self, loc: impl Into<Locator>) -> crate::Expect<'_, D> {
        crate::Expect::new(self, loc.into())
    }

    /// Fails if styling made warnings (unknown properties, bad values) or
    /// queued changes failed.
    #[track_caller]
    pub fn expect_no_problems(&mut self) {
        let warnings = self.ui.take_warnings();
        assert!(warnings.is_empty(), "style warnings: {warnings:#?}");
        let errors = self.ui.take_errors();
        assert!(errors.is_empty(), "errors: {errors:#?}");
    }

    /// The whole accessibility tree must be `want` (as `Ui::dump_accessibility` writes it).
    #[track_caller]
    pub fn expect_accessibility(&self, want: &str) {
        let got = self.ui.dump_accessibility();
        if got != want {
            let line = got.lines().zip(want.lines()).position(|(a, b)| a != b).unwrap_or(got.lines().count().min(want.lines().count()));
            panic!(
                "the accessibility tree differs from line {}:\n  got:  {:?}\n  want: {:?}\nwhole tree:\n{got}",
                line + 1,
                got.lines().nth(line).unwrap_or("(end)"),
                want.lines().nth(line).unwrap_or("(end)")
            );
        }
    }
}
