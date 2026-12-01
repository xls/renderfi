//! The sheet of a React port, driven by animation events: it mounts and
//! plays `sheetIn`, gets `sheet--entered` on its `animationend`; on close it
//! gets `sheet--leaving`, plays `sheetOut` and unmounts on that end. No
//! timer and no duration in code: the CSS says how long.

use rf_testkit::{TestApp, id};

const SHEET: &str = r##"
<box style="width: 400; height: 300; flex-direction: column">
  <style>
    @keyframes sheetIn { from { transform: translateY(100%) } to { transform: translateY(0) } }
    @keyframes sheetOut { from { transform: translateY(0) } to { transform: translateY(100%) } }
    .sheet { height: 160; background-color: #303540; animation: sheetIn 0.3s ease-out }
    .sheet--entered { background-color: #3a4050 }
    .sheet--leaving { animation: sheetOut 0.2s ease-in forwards }
  </style>
  <box id="open" on-click={sheet.phase = "enter"} style="height: 30">Open</box>
  <show when={sheet.phase != null}>
    <box id="sheet" class={["sheet", sheet.phase == "entered" && "sheet--entered", sheet.phase == "leaving" && "sheet--leaving"]}
         on-animationend={sheet.phase = event.animationName == "sheetIn" ? "entered" : null}>
      <box id="close" on-click={sheet.phase = "leaving"} style="height: 30">Close</box>
    </box>
  </show>
</box>"##;

fn has_class(t: &TestApp, name: &str) -> bool {
    let n = t.node(&id("sheet"));
    t.ui.get(n, "class").ok().and_then(|v| v.as_str().map(|c| c.split(' ').any(|w| w == name))).unwrap_or(false)
}

#[test]
fn the_sheet_enters_and_leaves_on_its_animation_ends() {
    let mut t = TestApp::markup(SHEET, (400.0, 300.0));
    assert_eq!(t.count(&id("sheet")), 0);
    t.click(id("open"));
    assert_eq!(t.count(&id("sheet")), 1, "mounted");
    assert!(!has_class(&t, "sheet--entered"), "still entering");
    t.advance(0.2);
    assert!(!has_class(&t, "sheet--entered"));
    t.advance(0.15);
    assert!(has_class(&t, "sheet--entered"), "entered on the end of sheetIn");
    t.click(id("close"));
    assert!(has_class(&t, "sheet--leaving"));
    t.advance(0.1);
    assert_eq!(t.count(&id("sheet")), 1, "still leaving");
    t.advance(0.15);
    assert_eq!(t.count(&id("sheet")), 0, "unmounted on the end of sheetOut");
    assert!(t.take_log().is_empty(), "handlers in braces send no action to the app");
    assert!(t.ui.take_warnings().is_empty(), "{:?}", t.ui.take_warnings());
}
