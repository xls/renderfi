//! The checklist of native widgets (`rf_testkit::check_native_widgets`)
//! for `chart`: Tab, the focus ring, disabled, `user-select`, copy, the
//! cursor and the screen reader's name. A chart that breaks a rule of the
//! engine fails here.

use renderfi::Ui;
use rf_charts::{ChartData, Series};
use rf_testkit::{NativeCase, check_native_widgets};

#[test]
fn charts_keep_the_rules_of_native_widgets() {
    let make = || {
        let mut ui = Ui::with_threads(1);
        rf_charts::register(&mut ui).unwrap();
        Box::new(ui)
    };
    let data = |ui: &mut Ui, w| {
        let points = |k: f64| (0..20).map(move |i| (i as f64, (i as f64 * k).sin() * 10.0 + 20.0));
        rf_charts::set_data(ui, w, ChartData::new(vec![Series::new("Sales", points(0.4)), Series::new("Costs", points(0.7))]));
    };
    // every kind of chart is one type: check the kinds whose input differs
    for kind in ["line", "bar", "pie"] {
        let case = NativeCase::new("chart").markup(&format!(r#"<chart id="w" kind="{kind}" label="Sales and costs" style="width: 320; height: 200"/>"#)).setup(data);
        let problems = check_native_widgets(&make, &[case]);
        assert!(problems.is_empty(), "{kind}:\n{}", problems.join("\n"));
    }
}
