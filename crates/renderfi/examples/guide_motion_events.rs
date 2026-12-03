//! Guide: animation and transition events (docs/guide/css.md#animation-and-transition-events).
//!
//!   cargo run --release -p renderfi --example guide_motion_events

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::{Action, Ui};

pub fn main() {
    sheet();
    toast();
}

// region: motion-sheet
/// A sheet that slides in and out, as React ports write it with
/// `onAnimationEnd`: the CSS says how long, the code has no timer.
const SHEET: &str = r##"
<box class="app">
  <style>
    @keyframes sheetIn { from { transform: translateY(100%) } to { transform: translateY(0) } }
    @keyframes sheetOut { from { transform: translateY(0) } to { transform: translateY(100%) } }
    .sheet { height: 160; padding: 12; background-color: var(--rf-panel); animation: sheetIn 0.3s ease-out }
    .sheet--entered { box-shadow: 0 -4px 16px #00000080 }
    .sheet--leaving { animation: sheetOut 0.2s ease-in forwards }
  </style>
  <button id="open" on-click={sheet.phase = "enter"}><text>Open</text></button>
  <show when={sheet.phase != null}>
    <box id="sheet"
         class={["sheet", sheet.phase == "entered" && "sheet--entered", sheet.phase == "leaving" && "sheet--leaving"]}
         on-animationend={sheet.phase = event.animationName == "sheetIn" ? "entered" : null}>
      <button id="close" on-click={sheet.phase = "leaving"}><text>Close</text></button>
    </box>
  </show>
</box>"##;
// endregion

fn sheet() {
    let mut h = Harness::new(base_ui(), SHEET, (400.0, 260.0));
    h.click("open");
    assert!(h.ui.find("sheet").is_some(), "mounted");
    h.advance(0.35);
    assert_eq!(h.ui.data("sheet.phase").and_then(|v| v.as_str()), Some("entered"));
    h.click("close");
    h.advance(0.1);
    assert!(h.ui.find("sheet").is_some(), "still leaving");
    h.advance(0.15);
    assert!(h.ui.find("sheet").is_none(), "unmounted on the end of sheetOut");
    h.no_problems("motion events");
}

// region: motion-toast-markup
const TOAST: &str = r##"
<box class="app">
  <style>
    @keyframes toastOut { to { opacity: 0 } }
    .toast { padding: 8; background-color: var(--rf-panel); animation: toastOut 0.4s ease-in 2s forwards }
  </style>
  <box id="list" on-animationend="toast.gone">
    <box class="toast"><text>Saved</text></box>
  </box>
</box>"##;
// endregion

// region: motion-toast-action
/// A named handler: the action carries the event. `payload` is the
/// animation name (the property name for a transition), `dx` the elapsed
/// time in seconds, `target` the node that animated. The handler is on the
/// list: the event of each toast bubbles up to it.
pub fn on_action(ui: &mut Ui, a: &Action) {
    if a.event == "animationend" && &*a.name == "toast.gone" && a.payload.as_str() == Some("toastOut") {
        let _ = ui.remove(a.target);
    }
}
// endregion

fn toast() {
    let mut h = Harness::new(base_ui(), TOAST, (400.0, 160.0));
    let list = h.ui.find("list").unwrap();
    assert_eq!(h.ui.context().node(list).unwrap().children.len(), 1);
    // events come from `ui.update`: take them with `take_actions`
    h.advance(2.5);
    let actions = h.ui.take_actions();
    assert_eq!(actions.len(), 1, "{actions:?}");
    assert!((actions[0].dx - 0.4).abs() < 1e-4);
    for a in &actions {
        on_action(&mut h.ui, a);
    }
    h.frame();
    assert!(h.ui.context().node(list).unwrap().children.is_empty(), "the toast is removed");
}
