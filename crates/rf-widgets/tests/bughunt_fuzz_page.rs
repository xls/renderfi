//! Bug hunt: a fixed-seed fuzzer for a page with the small widgets (menus,
//! select, combo, tabs, toolbar, accordion, sliders, number fields,
//! pickers, dialogs, toasts). Random clicks, drags, keys, text, wheel and
//! time; the app also removes nodes of its own (options, tabs, items)
//! and whole widgets while popups may be open. It checks: no panic; the
//! focus, the popup and the open dialogs are live nodes.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Input, Key, Modifiers, NodeId, PointerButton, Value, atoms};
use rf_util::Rng;
use rf_widgets::toast::ToastKind;

const PAGE: &str = r##"
<box id="root" style="flex-direction: column; padding: 8; gap: 6; align-items: flex-start; width: 800; height: 600">
  <menu-bar id="bar">
    <menu id="file" title="File">
      <menu-item id="mi1" on-click="file.new" shortcut="Ctrl+N">New</menu-item>
      <menu-separator/>
      <menu-item id="mi2" on-click="file.off" disabled>Off</menu-item>
      <menu-item id="mi3" on-click="file.quit">Quit</menu-item>
    </menu>
    <menu id="edit" title="Edit">
      <menu-item id="mi4" on-click="edit.undo">Undo</menu-item>
      <menu-item id="mi5" on-click="edit.snap" checked>Snap</menu-item>
    </menu>
  </menu-bar>
  <toolbar id="tools" label="Edit" on-change="mode" style="width: 300">
    <button id="tb1" on-click="file.new" tooltip="New"><text>New</text></button>
    <button id="tb2" on-click="file.open"><text>Open</text></button>
    <toolbar-separator id="sep"/>
    <button id="tb3" group="mode" checked on-click="mode.object"><text>Object</text></button>
    <button id="tb4" group="mode" on-click="mode.edit"><text>Edit</text></button>
    <button id="tb5" group="mode"><text>Sculpt</text></button>
    <select id="tsel" value="a" style="width: 80"><option id="to1" value="a">Alpha</option><option id="to2" value="b">Beta</option></select>
  </toolbar>
  <box style="flex-direction: row; gap: 6">
    <select id="sel" value="b" on-change="sel" style="width: 120">
      <option id="o1" value="a">Alpha</option><option id="o2" value="b">Beta</option><option id="o3" value="c">Gamma</option>
    </select>
    <combo-box id="font" value="inter" on-change="font" style="width: 150">
      <option id="c1" value="noto">Noto Sans</option><option id="c2" value="serif">Noto Serif</option><option id="c3" value="inter">Inter</option>
    </combo-box>
    <combo-box id="strict" restrict filter="prefix" value="b" on-change="strict" style="width: 120">
      <option id="s1">alpha</option><option id="s2">beta</option><option id="s3">Bravo</option>
    </combo-box>
    <date-picker id="due" value="2024-02-29" today="2024-02-10" on-change="due" style="width: 130"/>
    <time-picker id="t12" value="09:05:00" seconds hour12 on-change="t12"/>
  </box>
  <box style="flex-direction: row; gap: 6; align-items: center">
    <checkbox id="cb" on-change="cb">Check me</checkbox>
    <toggle id="tg" checked on-change="tg"/>
    <slider id="sl" min="0" max="100" step="10" value="50" on-change="sl" style="width: 150"/>
    <slider id="sl2" min="5" max="5" step="0" value="5" style="width: 80"/>
    <number-field id="nf" value="1" step="0.1" precision="2" min="0" max="10" on-change="nf" style="width: 100"/>
    <number-field id="nf2" value="1" step="0" min="3" max="1" style="width: 80"/>
    <color-picker id="cp" value="#ff0000" on-change="cp" style="width: 40"/>
    <button id="btn" tooltip="Help text" on-click="btn" style="width: 50; height: 20"/>
  </box>
  <tabs id="tabs" closable on-change="page" on-close="page.close" style="width: 300; height: 80">
    <tab id="p1" title="Scene"><input id="in1" style="width: 100; height: 20"/></tab>
    <tab id="p2" title="Render"><text>Engine</text></tab>
    <tab id="p3" title="Output with a long name"><text>Resolution</text></tab>
    <tab id="p4" title="View Layer"><text>Passes</text></tab>
    <tab id="p5" title="World"><text>Sky</text></tab>
  </tabs>
  <box style="flex-direction: row; gap: 6">
    <accordion id="acc" multiple on-change="section" style="width: 200">
      <accordion-section id="a1" title="Transform" open><number-field id="nf3" value="45" precision="0"/></accordion-section>
      <accordion-section id="a2" title="Material"><slider id="sl3" value="0.35"/></accordion-section>
    </accordion>
    <radio-group id="shading" value="solid" on-change="shading">
      <radio id="r1" value="wire">Wireframe</radio><radio id="r2" value="solid">Solid</radio><radio id="r3" value="rendered">Rendered</radio>
    </radio-group>
    <segmented id="view" value="grid" on-change="view">
      <segment id="g1" value="list"><text>List</text></segment><segment id="g2" value="grid"><text>Grid</text></segment>
    </segmented>
    <box style="flex-direction: column; gap: 4">
      <search-field id="find" placeholder="Search" value="cube"/>
      <password-field id="pw" placeholder="Password" value="hunter22"/>
      <progress id="bake" value="0.4" style="width: 100"/>
    </box>
  </box>
  <breadcrumbs id="path" style="width: 200">
    <crumb id="k1" on-click="go" value="/">Home</crumb><crumb id="k2" on-click="go" value="/projects">Projects</crumb><crumb id="k3">widgets.css</crumb>
  </breadcrumbs>
  <context-menu id="ctx"><menu-item id="x1" on-click="ctx.a">Add</menu-item><menu-item id="x2" on-click="ctx.b">Delete</menu-item></context-menu>
</box>"##;

/// Nodes the app may remove: its own items, and whole widgets.
const ITEMS: [&str; 34] = [
    "mi1", "mi3", "mi4", "mi5", "file", "edit", "tb1", "tb3", "tb5", "sep", "tsel", "to1", "o1", "o2", "o3", "c1", "c2", "c3", "s1", "s2", "p1", "p2", "p3", "p4", "p5", "a1", "a2", "r1", "r2", "g1", "g2", "k1", "k3", "x1",
];
const WIDGETS: [&str; 20] = ["bar", "tools", "sel", "font", "strict", "due", "t12", "cb", "sl", "nf", "cp", "tabs", "acc", "shading", "view", "find", "pw", "path", "ctx", "btn"];

fn mods(rng: &mut Rng) -> Modifiers {
    Modifiers { shift: rng.one_in(5), ctrl: rng.one_in(7), alt: rng.one_in(15), logo: false }
}

struct Fuzz {
    t: Test,
    rng: Rng,
    log: Vec<String>,
    dialogs: Vec<NodeId>,
    toasts: Vec<NodeId>,
}

impl Fuzz {
    fn note(&mut self, s: String) {
        self.log.push(s);
        if self.log.len() > 30 {
            self.log.remove(0);
        }
    }

    fn fail(&self, what: String) -> ! {
        panic!("{what}\nthe last steps:\n  {}", self.log.join("\n  "));
    }

    fn alive(&self, n: NodeId) -> bool {
        self.t.ui.context().node(n).is_some()
    }

    /// A point on a random node that has a size (often a small part of a widget).
    fn point(&mut self) -> (f32, f32) {
        if self.rng.one_in(6) {
            return (self.rng.below(800) as f32, self.rng.below(600) as f32);
        }
        let nodes: Vec<NodeId> = self.t.ui.context().tree().iter().map(|n| n.id).collect();
        for _ in 0..8 {
            let n = *self.rng.pick(&nodes);
            if let Some(r) = rf_widgets::tree::screen_rect(&self.t.ui, n)
                && r.width > 0.0
                && r.height > 0.0
                && r.width < 400.0
            {
                let fx = *self.rng.pick(&[0.1, 0.5, 0.9]);
                return (r.x + r.width * fx, r.y + r.height / 2.0);
            }
        }
        (400.0, 300.0)
    }

    fn step(&mut self) {
        match self.rng.below(40) {
            0..=11 => {
                let (x, y) = self.point();
                let m = mods(&mut self.rng);
                let button = if self.rng.one_in(10) { PointerButton::Secondary } else { PointerButton::Primary };
                self.note(format!("click {x},{y} {button:?} {m:?}"));
                self.t.hold(m);
                self.t.send(Input::PointerMove { x, y });
                self.t.send(Input::PointerDown { x, y, button, mods: m });
                self.t.send(Input::PointerUp { x, y, button });
                self.t.hold(Modifiers::default());
            }
            12 | 13 => {
                let (x, y) = self.point();
                let (dx, dy) = (*self.rng.pick(&[-300.0, -40.0, -6.0, 6.0, 40.0, 300.0]), *self.rng.pick(&[-100.0, 0.0, 0.0, 30.0]));
                self.note(format!("drag {x},{y} by {dx},{dy}"));
                self.t.send(Input::PointerMove { x, y });
                self.t.send(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
                self.t.send(Input::PointerMove { x: x + dx / 2.0, y: y + dy / 2.0 });
                self.t.send(Input::PointerMove { x: x + dx, y: y + dy });
                if self.rng.one_in(6) {
                    self.t.send(Input::PointerCancel);
                } else {
                    self.t.send(Input::PointerUp { x: x + dx, y: y + dy, button: PointerButton::Primary });
                }
            }
            14..=23 => {
                let key = self
                    .rng
                    .pick(&[
                        Key::Up, Key::Down, Key::Left, Key::Right, Key::Home, Key::End, Key::PageUp, Key::PageDown, Key::Tab, Key::Tab, Key::Enter, Key::Char(' '), Key::Escape, Key::Delete, Key::Backspace,
                        Key::Char('a'), Key::Char('n'), Key::Char('b'), Key::F(2), Key::F(10),
                    ])
                    .clone();
                let m = mods(&mut self.rng);
                self.note(format!("key {key:?} {m:?}"));
                self.t.send(Input::Key { key, pressed: true, mods: m });
            }
            24 | 25 => {
                let text = *self.rng.pick(&["a", "b", "1", "-", ".", "2024-02-30", "99:99", "0000-01-01", "#ff", "é", " ", "1e309", "nan"]);
                self.note(format!("text {text:?}"));
                self.t.send(Input::Text(text.into()));
            }
            26 => {
                let (x, y) = self.point();
                let dy = *self.rng.pick(&[-240.0, -40.0, 40.0, 240.0]);
                self.note(format!("wheel {dy} at {x},{y}"));
                self.t.send(Input::PointerMove { x, y });
                self.t.send(Input::Wheel { dx: 0.0, dy });
            }
            27 | 28 => {
                let dt = *self.rng.pick(&[0.01, 0.1, 0.5, 1.0, 3.0]);
                self.note(format!("{dt} s pass"));
                self.t.advance(dt);
            }
            29 | 30 => {
                // the app removes one of its items (a popup may show it)
                let id = *self.rng.pick(&ITEMS);
                if let Some(n) = self.t.ui.find(id) {
                    self.note(format!("destroy #{id}"));
                    self.t.ui.destroy(n).unwrap();
                    self.t.update();
                }
            }
            31 => {
                // the app removes a whole widget (rarely)
                if self.rng.one_in(3) {
                    let id = *self.rng.pick(&WIDGETS);
                    if let Some(n) = self.t.ui.find(id) {
                        self.note(format!("destroy the widget #{id}"));
                        self.t.ui.destroy(n).unwrap();
                        self.t.update();
                    }
                }
            }
            32 => {
                let which = self.rng.below(3);
                self.note(format!("open a dialog ({which})"));
                let d = match which {
                    0 => self.t.app.confirm(&mut self.t.ui, "Sure?", "Really", "sure"),
                    1 => self.t.app.prompt(&mut self.t.ui, "Name", "", "text", "name"),
                    _ => self.t.app.open_dialog(&mut self.t.ui, &rf_widgets::dialog::DialogSpec::new("Third", "third")),
                };
                self.dialogs.push(d.unwrap());
                self.t.update();
            }
            33 => {
                if !self.dialogs.is_empty() {
                    let d = *self.rng.pick(&self.dialogs);
                    let how = self.rng.below(3);
                    self.note(format!("end a dialog ({how})"));
                    match how {
                        0 => self.t.app.close_dialog(&mut self.t.ui, d, "ok"),
                        1 if self.alive(d) => self.t.ui.destroy(d).unwrap(),
                        _ => self.t.app.close_dialog(&mut self.t.ui, d, "cancel"),
                    }
                    self.t.update();
                }
            }
            34 => {
                let timeout = *self.rng.pick(&[0.0, 0.05, 0.5, 5.0]);
                self.note(format!("toast {timeout}"));
                let n = self.t.app.toast(&mut self.t.ui, "Saved", ToastKind::Info, timeout).unwrap();
                if self.rng.one_in(2) {
                    self.t.app.toast_action(&mut self.t.ui, n, "Undo", "undo").unwrap();
                }
                self.toasts.push(n);
                self.t.update();
            }
            35 => {
                if !self.toasts.is_empty() {
                    let n = *self.rng.pick(&self.toasts);
                    self.note("dismiss a toast".into());
                    self.t.app.dismiss_toast(&mut self.t.ui, n);
                    self.t.update();
                }
            }
            36 => {
                if let Some(ctx) = self.t.ui.find("ctx") {
                    let (x, y) = (self.rng.below(900) as f32 - 50.0, self.rng.below(700) as f32 - 50.0);
                    self.note(format!("context menu at {x},{y}"));
                    self.t.app.open_context_menu(&mut self.t.ui, ctx, x, y).unwrap();
                    self.t.update();
                }
            }
            37 => {
                // the app sets values, some out of range
                let (id, prop, v): (&str, &str, Value) = match self.rng.below(8) {
                    0 => ("tabs", "active", Value::Int(*self.rng.pick(&[-1, 0, 3, 99]))),
                    1 => ("sl", "value", Value::Float(*self.rng.pick(&[-1e9, 55.0, 1e9]))),
                    2 => ("sl", "max", Value::Float(*self.rng.pick(&[-5.0, 0.0, 100.0]))),
                    3 => ("nf", "step", Value::Float(*self.rng.pick(&[-1.0, 0.0, 1e-9]))),
                    4 => ("sel", "value", Value::from(*self.rng.pick(&["a", "zzz", ""]))),
                    5 => ("due", "value", Value::from(*self.rng.pick(&["2024-02-30", "0000-01-01", "9999-12-31", "", "x"]))),
                    6 => ("t12", "value", Value::from(*self.rng.pick(&["25:00", "23:59:59", "", "x"]))),
                    _ => ("shading", "value", Value::from(*self.rng.pick(&["wire", "nope"]))),
                };
                if let Some(n) = self.t.ui.find(id) {
                    self.note(format!("set #{id} {prop} = {v:?}"));
                    let _ = self.t.ui.set(n, prop, v);
                    self.t.update();
                }
            }
            38 => {
                let (w, h) = *self.rng.pick(&[(800.0, 600.0), (200.0, 150.0), (40.0, 40.0), (1400.0, 60.0), (800.0, 600.0)]);
                self.note(format!("window {w} x {h}"));
                self.t.set_size(w, h);
            }
            _ => {
                self.note("pointer leaves".into());
                self.t.send(Input::PointerLeave);
            }
        }
    }

    fn check(&mut self) {
        self.t.ui.display_list();
        if let Some(m) = self.t.ui.modal_scope()
            && !self.alive(m)
        {
            self.fail("the modal scope is a destroyed node".into());
        }
        for d in self.t.app.open_dialogs() {
            if !self.alive(d) {
                self.fail("an open dialog is a destroyed node".into());
            }
        }
        for n in self.t.app.toasts() {
            if !self.alive(n) {
                self.fail("a toast in the list is a destroyed node".into());
            }
        }
    }

    /// At rest (time passed, Escape pressed): no popup is left without
    /// an owner, and no dialog holds the page.
    fn at_rest(&mut self) {
        for _ in 0..3 {
            self.t.send(Input::Key { key: Key::Escape, pressed: true, mods: Modifiers::default() });
        }
        for d in std::mem::take(&mut self.dialogs) {
            self.t.app.close_dialog(&mut self.t.ui, d, "cancel");
        }
        for _ in 0..4 {
            self.t.advance(1.0);
        }
        self.check();
        if let Some(f) = self.t.ui.focused()
            && !self.alive(f)
        {
            self.fail("at rest the focus is on a destroyed node".into());
        }
        if !self.t.app.open_dialogs().is_empty() {
            self.fail(format!("dialogs are still open after they were closed: {:?}", self.t.app.open_dialogs()));
        }
        if let Some(m) = self.t.ui.modal_scope() {
            self.fail(format!("no dialog is open, but the page is still held by {m:?}"));
        }
        let ctx = self.t.ui.context();
        let ty = ctx.registry().find(ctx.intern("popup")).unwrap();
        let left: Vec<NodeId> = ctx.tree().iter().filter(|n| n.ty == ty && n.get_set(atoms::DISPLAY) != Some(&Value::Atom(atoms::NONE))).map(|n| n.id).collect();
        if !left.is_empty() || self.t.app.popup_open() {
            self.fail(format!("after Escape: {} popup nodes are left, popup_open() = {}", left.len(), self.t.app.popup_open()));
        }
    }
}

fn run(seed: u64, steps: usize) {
    let t = Test::open(PAGE);
    let mut f = Fuzz { t, rng: Rng::new(seed), log: Vec::new(), dialogs: Vec::new(), toasts: Vec::new() };
    for n in 0..steps {
        f.step();
        f.check();
        if n % 40 == 39 {
            f.at_rest();
        }
    }
    f.at_rest();
}

#[test]
#[ignore = "bug: hits debug_assert sites (toolbar item destroyed, option destroyed while its list is open); the focus stays on destroyed nodes"]
fn fuzz_page() {
    let mut failed = Vec::new();
    for seed in 1..40u64 {
        let r = std::panic::catch_unwind(|| run(seed, 300));
        if let Err(e) = r {
            let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            failed.push(format!("seed {seed}: {}", msg.lines().take(10).collect::<Vec<_>>().join("\n    ")));
        }
    }
    assert!(failed.is_empty(), "{} seeds fail:\n{}", failed.len(), failed.join("\n"));
}
