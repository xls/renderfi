//! `env(device-tilt-x)` and `env(device-tilt-y)` (tilt.rs): the smoothed
//! reading, the rate cap, what a change styles again, and when the UI
//! wants the sensor.

use crate::*;

const W: f32 = 400.0;
const H: f32 = 300.0;

fn page(css: &str, markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    ui.set_stylesheet("case", css).unwrap_or_else(|e| panic!("{e:?}"));
    let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:?}"));
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
    ui
}

fn size(ui: &Ui, id: &str) -> (f32, f32) {
    let r = ui.layout(ui.find(id).unwrap_or_else(|| panic!("no {id}"))).unwrap().rect;
    (r.width, r.height)
}

const CSS: &str = "
    #a { width: calc(100px + env(device-tilt-x) / 1deg * 1px); height: 10px }
    #b { width: 10px; height: calc(10px + env(device-tilt-y, 5deg) / 1deg * 1px) }
    .plain { height: 5px }";

fn markup() -> String {
    let plain: String = (0..20).map(|_| r#"<box class="plain"/>"#).collect();
    format!(r#"<box style="flex-direction: column; align-items: flex-start"><box id="a"/><box id="b"/>{plain}</box>"#)
}

#[test]
fn the_tilt_reaches_the_styles_smoothed_and_only_its_readers_are_styled() {
    let mut ui = page(CSS, &markup());
    // no reading yet: 0, or the fallback
    assert_eq!(size(&ui, "a").0, 100.0);
    assert_eq!(size(&ui, "b").1, 15.0);
    assert!(ui.device_tilt_wanted());
    assert_eq!(ui.device_tilt(), None);
    // the first reading comes at once
    ui.set_device_tilt(Some([20.0, -4.0]));
    ui.update(W, H);
    assert_eq!(size(&ui, "a").0, 120.0);
    assert_eq!(size(&ui, "b").1, 6.0);
    assert_eq!(ui.stats().styled, 2, "only the two readers: {:?}", ui.stats());
    // nothing new: no work, no wake
    ui.update(W, H);
    assert_eq!(ui.stats().styled, 0);
    assert_eq!(ui.next_frame_in(), None);
    // a new reading in the same frame time: the rate cap holds it back
    ui.set_device_tilt(Some([30.0, -4.0]));
    ui.update(W, H);
    assert_eq!(ui.stats().styled, 0);
    assert_eq!(size(&ui, "a").0, 120.0);
    let wait = ui.next_frame_in().expect("a wake for the next value");
    assert!((wait - 1.0 / TILT_RATE).abs() < 1e-6, "{wait}");
    // a 30th of a second later it moves part of the way (the low-pass filter)
    ui.set_time(1.0 / TILT_RATE);
    ui.update(W, H);
    let w = size(&ui, "a").0;
    assert!(w > 120.0 && w < 130.0, "{w}");
    assert_eq!(ui.stats().styled, 2, "{:?}", ui.stats());
    // and gets there in the end
    let mut t = 1.0 / TILT_RATE;
    for _ in 0..60 {
        t += 1.0 / TILT_RATE;
        ui.set_time(t);
        ui.update(W, H);
    }
    assert_eq!(size(&ui, "a").0, 130.0);
    assert_eq!(ui.device_tilt(), Some([30.0, -4.0]));
    assert_eq!(ui.next_frame_in(), None);
    // a change of less than 0.1 degrees is no change
    ui.set_device_tilt(Some([30.05, -3.95]));
    t += 1.0;
    ui.set_time(t);
    ui.update(W, H);
    assert_eq!(ui.stats().styled, 0);
    assert_eq!(ui.next_frame_in(), None);
    // no sensor any more: the fallback
    ui.set_device_tilt(None);
    ui.update(W, H);
    assert_eq!(size(&ui, "a").0, 100.0);
    assert_eq!(size(&ui, "b").1, 15.0);
}

#[test]
fn the_rate_is_capped_at_30_values_a_second() {
    let mut ui = page(CSS, &markup());
    ui.set_device_tilt(Some([0.0, 0.0]));
    ui.update(W, H);
    // a reading every display frame of a 120 Hz screen for one second,
    // always far from the value shown
    let mut changes = 0;
    let mut last = size(&ui, "a").0;
    for frame in 1..=120 {
        let t = frame as f64 / 120.0;
        ui.set_time(t);
        ui.set_device_tilt(Some([if frame % 2 == 0 { 60.0 } else { -60.0 }, 0.0]));
        ui.update(W, H);
        let w = size(&ui, "a").0;
        if w != last {
            changes += 1;
            last = w;
        }
    }
    assert!((28..=31).contains(&changes), "{changes} new values in one second");
}

#[test]
fn the_sensor_is_wanted_only_while_a_style_reads_the_tilt() {
    let css = "
        #a { width: 10px; height: 10px }
        #a.tilted { rotate: env(device-tilt-y) }";
    let mut ui = page(css, r#"<box><box id="a"/></box>"#);
    assert!(!ui.device_tilt_wanted());
    let a = ui.find("a").unwrap();
    ui.set_class(a, "tilted", true).unwrap();
    ui.update(W, H);
    assert!(ui.take_warnings().is_empty());
    assert!(ui.device_tilt_wanted(), "an angle property reads it");
    ui.set_device_tilt(Some([0.0, 30.0]));
    ui.update(W, H);
    assert_eq!(ui.device_tilt(), Some([0.0, 30.0]));
    // the reader goes: the sensor may stop, and the value is forgotten
    ui.set_class(a, "tilted", false).unwrap();
    ui.update(W, H);
    assert!(!ui.device_tilt_wanted());
    ui.update(W, H);
    assert_eq!(ui.device_tilt(), None);
    // a reader in the node's own style, and a removed reader
    ui.set_declaration(a, "rotate", "calc(env(device-tilt-x) * 2)").unwrap();
    ui.update(W, H);
    assert!(ui.device_tilt_wanted());
    ui.destroy(a).unwrap();
    ui.update(W, H);
    assert!(!ui.device_tilt_wanted());
}

#[test]
fn reduced_motion_keeps_the_tilt_at_0_and_wants_no_sensor() {
    let mut ui = page(CSS, &markup());
    ui.set_device_tilt(Some([40.0, 50.0]));
    ui.update(W, H);
    assert_eq!(size(&ui, "a").0, 140.0);
    ui.set_reduced_motion(true);
    assert!(!ui.device_tilt_wanted());
    ui.set_time(1.0);
    ui.update(W, H);
    for i in 2..40 {
        ui.set_time(1.0 + i as f64 / TILT_RATE);
        ui.update(W, H);
    }
    assert_eq!(ui.device_tilt(), Some([0.0, 0.0]));
    assert_eq!(size(&ui, "a").0, 100.0);
    assert_eq!(size(&ui, "b").1, 10.0, "0, not the fallback");
}

#[test]
fn readings_are_clamped_and_alike_readers_all_follow() {
    let css = ".row { height: 4px; width: calc(10px + env(device-tilt-x) / 1deg * 1px) }";
    let rows: String = (0..5).map(|i| format!(r#"<box class="row" id="r{i}"/>"#)).collect();
    let mut ui = page(css, &format!(r#"<box style="flex-direction: column; align-items: flex-start">{rows}</box>"#));
    ui.set_device_tilt(Some([400.0, f32::NAN]));
    ui.update(W, H);
    assert_eq!(ui.device_tilt(), Some([90.0, 0.0]));
    for i in 0..5 {
        assert_eq!(size(&ui, &format!("r{i}")).0, 100.0);
    }
    ui.set_time(1.0);
    ui.set_device_tilt(Some([-90.0, 0.0]));
    for i in 0..40 {
        ui.set_time(1.0 + i as f64 / TILT_RATE);
        ui.update(W, H);
    }
    for i in 0..5 {
        assert_eq!(size(&ui, &format!("r{i}")).0, 0.0, "row {i}");
    }
}
