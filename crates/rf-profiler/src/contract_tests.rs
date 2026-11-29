//! The checklist of native widgets (`rf_testkit::check_native_widgets`)
//! for the views of the profiler (the frame bars, the flame graph, the
//! tables): disabled, `user-select`, copy, the cursor and the screen
//! reader's name. A view that breaks a rule of the engine fails here.
//! (The views are in the viewer's own UI, so the test is in the crate.)

use crate::model::Model;
use crate::widgets::{self, Shared};
use renderfi::Ui;
use rf_testkit::{NativeCase, check_native_widgets};
use rf_trace::{Lane, LaneKind};
use std::sync::{Arc, Mutex};

#[test]
fn the_views_of_the_profiler_keep_the_rules_of_native_widgets() {
    let make = || {
        let mut ui = Ui::with_threads(1);
        let shared = Arc::new(Shared { model: Mutex::new(Model::new(10.0)), lane: Mutex::new(Lane::new("profiler", LaneKind::Tool)) });
        widgets::register(&mut ui, &shared).unwrap();
        Box::new(ui)
    };
    let types = make().native_types();
    assert_eq!(types.len(), 7, "{types:?}");
    let cases: Vec<NativeCase> = types.iter().map(|t| NativeCase::new(t).markup(&format!(r#"<{t} id="w" style="width: 400; height: 160"/>"#))).collect();
    let problems = check_native_widgets(&make, &cases);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
