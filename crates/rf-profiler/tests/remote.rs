//! The viewer for another process (`Profiler::set_remote`): its records
//! come as packets (`Profiler::feed`), and it shows the same as a viewer
//! in the app. The "other process" here is a `rf_trace::stream::Sender` in
//! this one; over a socket it is the same bytes.

use renderfi::{Action, Ui};
use rf_profiler::{Options, Profiler};
use rf_trace::stream::Sender;

const W: f32 = 1200.0;
const H: f32 = 800.0;

fn spin(micros: u64) {
    let t = rf_util::time::Instant::now();
    while t.elapsed().as_micros() < micros as u128 {
        std::hint::spin_loop();
    }
}

/// One frame of the app on the phone.
fn phone_frame(i: u32) {
    {
        rf_trace::zone!("phone.update");
        spin(200);
        {
            rf_trace::zone!("phone.layout");
            spin(100);
        }
        rf_trace::counter!("phone.nodes", 40 + i);
    }
    rf_trace::frame_mark();
}

#[test]
fn a_remote_viewer_shows_the_frames_zones_and_counters_that_are_fed() {
    rf_trace::set_enabled(false);
    // the desktop tool: a UI with a panel for the viewer
    let mut ui = Ui::new();
    ui.set_time(0.0);
    let root = ui.load_markup(r#"<box id="tool" style="flex-direction: column"><box id="panel" style="flex-grow: 1; flex-direction: column"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let mut viewer = Profiler::with_options(&mut ui, Options { background: false, open_at_start: false, ..Options::default() }).unwrap();
    viewer.set_remote(true);
    assert!(viewer.is_remote());
    let panel = ui.find("panel").unwrap();
    viewer.mount(&mut ui, panel).unwrap();
    assert!(viewer.is_open());
    assert!(!rf_trace::enabled(), "a remote viewer does not turn the tracing of its own process on");
    viewer.frame(&mut ui);
    assert!(viewer.bars().is_empty());

    // the phone: tracing is on there while the viewer is subscribed
    let on = rf_trace::hold();
    rf_trace::set_thread_name("phone-main");
    let mut sender = Sender::new();
    let mut next_name = 1;
    let mut clock = 0.0;
    let mut turn = |ui: &mut Ui, viewer: &mut Profiler, sender: &mut Sender, frames: std::ops::Range<u32>| {
        for i in frames {
            phone_frame(i);
        }
        let mut packet = Vec::new();
        let records = sender.poll(&mut packet);
        let names = rf_trace::stream::names_from(next_name);
        assert_eq!(viewer.feed(next_name, &names, &packet, 0).unwrap(), records);
        next_name += names.len() as u32;
        clock += 0.2; // (the viewer refreshes ten times a second)
        ui.set_time(clock);
        viewer.frame(ui);
        ui.update(W, H);
    };
    turn(&mut ui, &mut viewer, &mut sender, 0..10);
    turn(&mut ui, &mut viewer, &mut sender, 10..20);

    // frame bars: one per frame, each with the work of its zones
    let bars = viewer.bars();
    assert_eq!(bars.len(), 19, "20 frame marks are 19 frames");
    assert!(bars.iter().all(|b| b.cpu >= 200_000 && b.cpu < 100_000_000), "{bars:?}");
    // the zone table
    let rows = viewer.rows();
    let row = |name: &str| rows.iter().find(|r| r.label == name).unwrap_or_else(|| panic!("no row {name}: {:?}", rows.iter().map(|r| &r.label).collect::<Vec<_>>()));
    assert!(row("phone.update").count >= 19 && row("phone.layout").count >= 19);
    assert!(row("phone.update").total > row("phone.layout").total);
    // the capture: the lane with its name, the counter, the frame history
    let c = viewer.capture();
    assert!(c.threads.iter().any(|t| t.name == "phone-main"));
    assert!(c.counters.iter().any(|t| c.name(t.name) == "phone.nodes" && t.samples.len() == 20));
    assert_eq!(viewer.frame_history().len(), 19);
    assert!(viewer.memory().memory.rows().is_empty(), "the memory would be the viewer's own: it is not sampled");

    // pause keeps the picture while packets go on; resume shows new frames only
    let click = |name: &str| Action { name: format!("rf-profiler:{name}").into(), event: "click", ..Action::default() };
    assert!(viewer.handle(&mut ui, &click("pause")));
    assert!(viewer.is_paused());
    let frozen = viewer.capture();
    turn(&mut ui, &mut viewer, &mut sender, 20..30);
    assert_eq!(viewer.capture(), frozen);
    assert!(viewer.handle(&mut ui, &click("pause")));
    turn(&mut ui, &mut viewer, &mut sender, 30..40);
    let live = viewer.capture();
    assert!(!live.frames.is_empty() && live.frames.len() <= 10, "{} frames after resume", live.frames.len());
    assert!(live.frames.front().unwrap().start >= frozen.frames.back().unwrap().end);

    // records the phone could not send show as lost
    viewer.feed(next_name, &[] as &[&str], &[], 7).unwrap();
    assert_eq!(viewer.capture().lost, 7);
    // a broken packet is an error, and the viewer keeps what it has
    assert!(viewer.feed(next_name, &[] as &[&str], &[9, 9, 9], 0).is_err());
    assert!(!viewer.capture().frames.is_empty());

    viewer.close(&mut ui);
    assert!(rf_trace::enabled(), "closing a remote viewer leaves the tracing of its process alone");
    drop(on);
    assert!(!rf_trace::enabled());
}
