//! Renders dialogs, toasts, the combo-box, the date-picker and the
//! time-picker, dark (English) and light (German), to look at them without
//! a window. Everything is headless: input events go only to the `Ui`.
//!
//!   cargo run --release -p rf-widgets --example widget_pack2b   # -> out/pack2b-*.png

use renderfi::{Input, Key, Modifiers, PointerButton, Ui};
use rf_widgets::Widgets;
use rf_widgets::toast::ToastKind;

const W: f32 = 900.0;
const H: f32 = 600.0;

const DARK: &str = r#"
:root { --rf-bg: #1d1f23; --rf-panel: #26282d; --rf-header: #2f3238; --rf-line: #3a3d44; --rf-fg: #d8dbe0; --rf-muted: #9aa0aa;
        --rf-accent: #4a8cff; --rf-accent-fg: #ffffff; --rf-button: #383b42; --rf-button-hover: #454953; --rf-field: #1b1d21 }
"#;

const LIGHT: &str = r#"
:root { --rf-bg: #f2f3f5; --rf-panel: #ffffff; --rf-header: #e4e6ea; --rf-line: #c9cdd4; --rf-fg: #22252a; --rf-muted: #636a75;
        --rf-accent: #2f6fe0; --rf-accent-fg: #ffffff; --rf-button: #e1e4e9; --rf-button-hover: #d3d7de; --rf-field: #ffffff;
        --rf-popup: #ffffff; --rf-backdrop: rgba(30, 34, 40, 0.35) }
"#;

const APP_CSS: &str = r#"
.app { flex-direction: column; background-color: var(--rf-bg); color: var(--rf-fg); padding: 24; gap: 14 }
.title { font-size: 18; font-weight: bold }
.card { flex-direction: column; gap: 10; padding: 16; border-radius: 8; background-color: var(--rf-panel); border-width: 1; border-color: var(--rf-line); width: 420 }
.row { flex-direction: row; align-items: center; gap: 10 }
.label { width: 110; color: var(--rf-muted) }
"#;

const MARKUP: &str = r#"
<box class="app">
  <text class="title">Render settings</text>
  <box class="card">
    <box class="row"><text class="label">Font</text>
      <combo-box id="font" value="Noto Sans" on-change="font" style="width: 220">
        <option>Noto Sans</option><option>Noto Serif</option><option>Noto Sans Mono</option>
        <option>Fira Code</option><option>Inter</option><option>Source Sans</option>
      </combo-box></box>
    <box class="row"><text class="label">Due date</text>
      <date-picker id="due" value="2026-11-26" today="2026-11-26" min="2026-11-03" week-numbers on-change="due" style="width: 150"/></box>
    <box class="row"><text class="label">Start time</text><time-picker id="start" value="14:05:30" seconds on-change="start"/></box>
    <box class="row"><text class="label">Alarm</text><time-picker id="alarm" value="07:30" hour12 on-change="alarm"/></box>
    <box class="row"><text class="label">Output</text><select value="png" style="width: 120"><option value="png">PNG</option><option value="exr">OpenEXR</option></select></box>
  </box>
</box>"#;

fn main() {
    std::fs::create_dir_all("out").unwrap();
    for theme in ["dark", "light"] {
        shot(theme, "dialog", |ui, w| {
            w.toast(ui, "Saved render.png", ToastKind::Success, 0.0).unwrap();
            let t = w.toast(ui, "The GPU ran out of memory: tiles are smaller now.", ToastKind::Warning, 0.0).unwrap();
            w.toast_action(ui, t, "Undo", "tiles.undo").unwrap();
            w.toast(ui, "Render failed: no camera", ToastKind::Error, 0.0).unwrap();
            w.toast(ui, "3 new presets", ToastKind::Info, 0.0).unwrap();
            w.confirm(ui, "Delete preset?", "The preset \"Studio light\" will be deleted. This cannot be undone.", "preset.delete").unwrap();
        });
        shot(theme, "prompt", |ui, w| {
            w.prompt(ui, "Rename preset", "New name:", "Studio light", "preset.rename").unwrap();
        });
        shot(theme, "combo", |ui, w| {
            let input = rf_widgets::tree::children(ui, ui.find("font").unwrap())[0];
            ui.focus(Some(input)); // like Tab: the whole text is selected, typing replaces it
            w.input(ui, Input::Text("no".into()));
            frame(ui, w);
            w.input(ui, Input::Key { key: Key::Down, pressed: true, mods: Modifiers::default() });
            w.input(ui, Input::Key { key: Key::Down, pressed: true, mods: Modifiers::default() });
        });
        shot(theme, "date", |ui, w| {
            let button = rf_widgets::tree::children(ui, ui.find("due").unwrap())[1];
            click_node(ui, w, button);
            w.input(ui, Input::Key { key: Key::Right, pressed: true, mods: Modifiers::default() });
        });
        shot(theme, "time", |ui, w| {
            let minute = rf_widgets::tree::children(ui, ui.find("start").unwrap())[2];
            click_node(ui, w, minute);
            w.input(ui, Input::Key { key: Key::Up, pressed: true, mods: Modifiers::default() });
        });
    }
}

/// Load the demo, do `act`, render to out/pack2b-<name>-<theme>.png.
fn shot(theme: &str, name: &str, act: impl FnOnce(&mut Ui, &mut Widgets)) {
    let mut ui = Ui::with_threads(0);
    ui.set_time(0.0);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    ui.set_stylesheet("theme", if theme == "dark" { DARK } else { LIGHT }).unwrap();
    ui.set_stylesheet("app", APP_CSS).unwrap();
    if theme == "light" {
        // (an app table of German: the widgets speak German under it)
        ui.set_language_text("de", "");
    }
    let root = ui.load_markup(MARKUP).unwrap();
    ui.set_root(root).unwrap();
    let mut w = Widgets::new(&mut ui).unwrap();
    frame(&mut ui, &mut w);
    act(&mut ui, &mut w);
    frame(&mut ui, &mut w);
    // past the animations
    ui.set_time(ui.now() + 1.0);
    frame(&mut ui, &mut w);
    let path = format!("out/pack2b-{name}-{theme}.png");
    ui.render_to_image(&path, &renderfi::ImageOptions::new(W as u32, H as u32)).unwrap();
    for warning in ui.take_warnings() {
        eprintln!("{name}: {warning}");
    }
    for e in ui.take_errors() {
        eprintln!("{name}: {e:?}");
    }
    println!("{path}");
}

fn frame(ui: &mut Ui, w: &mut Widgets) {
    for _ in 0..3 {
        ui.update(W, H);
        w.frame(ui);
    }
    ui.update(W, H);
}

fn click_node(ui: &mut Ui, w: &mut Widgets, n: renderfi::NodeId) {
    let r = ui.layout(n).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    w.input(ui, Input::PointerMove { x, y });
    w.input(ui, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    w.input(ui, Input::PointerUp { x, y, button: PointerButton::Primary });
    frame(ui, w);
}
