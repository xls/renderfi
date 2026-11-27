//! A settings form with the basic widgets only (rf-widgets' `basic`
//! group): the "slim" line of the size table in docs/guide/slim-builds.md.
//!
//!   cargo run --release -p slim-builds --bin slim

mod run;

use renderfi::Ui;
use rf_widgets::Widgets;
use std::cell::RefCell;

const FORM: &str = r##"
<box style="flex-direction: column; gap: 12; padding: 20; width: 100%; height: 100%; background-color: #1d1f23; color: #d8dbe0">
  <text style="font-size: 20; font-weight: bold">Settings</text>
  <box style="flex-direction: row; gap: 10; align-items: center">
    <text style="width: 90">Quality</text>
    <select value="high" on-change="quality">
      <option value="low">Low</option><option value="high">High</option><option value="ultra">Ultra</option>
    </select>
  </box>
  <box style="flex-direction: row; gap: 10; align-items: center">
    <text style="width: 90">Volume</text>
    <slider id="volume" max="100" step="5" value="60" on-change="volume" style="width: 200"/>
  </box>
  <checkbox checked="true" on-change="vsync" label="Vertical sync"/>
  <tabs style="width: 360; height: 60">
    <tab title="Video"><text>Resolution, quality</text></tab>
    <tab title="Audio"><text>Volume, device</text></tab>
    <tab title="Controls"><text>Keys, mouse</text></tab>
  </tabs>
  <box style="flex-direction: row; gap: 8">
    <button on-click="apply" style="padding: 4 12"><text>Apply</text></button>
    <button on-click="reset" style="padding: 4 12"><text>Reset</text></button>
  </box>
  <text text={status}>Nothing changed yet.</text>
</box>"##;

fn main() {
    let mut ui = Ui::new();
    rf_widgets::register(&mut ui).expect("widget types");
    ui.set_stylesheet("widgets", rf_widgets::STYLE).expect("widget style");
    let root = ui.load_markup(FORM).unwrap_or_else(|e| panic!("form: {e:?}"));
    ui.set_root(root).unwrap();
    ui.update(520.0, 360.0);
    // the widgets see the input first; both closures need them
    let widgets = RefCell::new(Widgets::new(&mut ui).expect("widgets"));
    run::run(
        "Slim",
        ui,
        |ui, input| widgets.borrow_mut().input(ui, input),
        |ui| widgets.borrow_mut().frame(ui),
        |ui, action| {
            ui.set_data("status", format!("{}: {}", action.name, action.event));
        },
    );
}
