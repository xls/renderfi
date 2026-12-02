//! The trace as a stream: a sender in "the app" and a remote collector in
//! "the viewer" (both in this process) show what a local collector shows.
//! Tracing is one switch for the whole process, so the tests take turns.

use rf_trace::stream::Sender;
use rf_trace::{Capture, Collector, Lane, LaneKind, counter, event, zone};
use std::sync::{Mutex, MutexGuard};

static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

fn spin(micros: u64) {
    let t = rf_util::time::Instant::now();
    while t.elapsed().as_micros() < micros as u128 {
        std::hint::spin_loop();
    }
}

fn frame(i: u32) {
    {
        zone!("stream frame");
        spin(30);
        {
            zone!("stream layout");
            spin(20);
            zone!("stream leaf");
            spin(5);
        }
        counter!("stream nodes", 100 + i);
        if i == 2 {
            event!("stream reset", 7);
        }
    }
    rf_trace::frame_mark();
}

/// One step of the "connection": the sender's packet and the names that
/// are new go to the viewer.
fn pump(sender: &mut Sender, viewer: &mut Collector, names_sent: &mut u32) -> usize {
    let mut packet = Vec::new();
    sender.poll(&mut packet);
    let names = rf_trace::stream::names_from(*names_sent);
    let got = viewer.feed(*names_sent, &names, &packet).expect("the packet reads");
    *names_sent += names.len() as u32;
    got
}

/// The parts of a capture that must be the same on both sides, with names
/// as text (name ids are the same too, but text reads better in a failure).
fn picture(c: &Capture, lane: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (index, t) = c.threads.iter().enumerate().find(|(_, t)| t.name == lane).unwrap_or_else(|| panic!("no lane {lane}"));
    for (depth, row) in t.rows.iter().enumerate() {
        for z in row {
            out.push(format!("zone {depth} {} {} {}", c.name(z.name), z.start, z.end));
        }
    }
    for track in &c.counters {
        if c.name(track.name).starts_with("stream ") {
            out.push(format!("counter {} {:?}", c.name(track.name), track.samples));
        }
    }
    for e in c.events.iter().filter(|e| e.thread == index as u32) {
        out.push(format!("event {} {} {}", c.name(e.name), e.time, e.value));
    }
    if c.frame_thread == Some(index as u32) {
        for f in &c.frames {
            out.push(format!("frame {} {} {}", f.index, f.start, f.end));
        }
    }
    for w in c.work.iter() {
        out.push(format!("work frame {} lane {} {} {}", w.frame, c.threads[w.thread as usize].name, w.start, w.end));
    }
    out
}

#[test]
#[cfg_attr(feature = "disable", ignore = "nothing is recorded")]
fn a_remote_collector_shows_what_a_local_one_shows() {
    let _turn = turn();
    let _on = rf_trace::hold();
    rf_trace::set_thread_name("stream-main");
    let mut local = Collector::new(60.0);
    let mut sender = Sender::new();
    let mut viewer = Collector::remote(60.0);
    assert!(viewer.is_remote() && !local.is_remote());
    let mut names_sent = 1;
    let mut gpu = Lane::new("stream-gpu", LaneKind::Gpu);
    let mut fed = 0;
    for i in 0..6 {
        // GPU work of this frame, tied to its number
        let number = rf_trace::frame_number();
        let now = rf_trace::now_ns();
        gpu.frame_zone(rf_trace::site!("stream gpu pass"), now, now + 40_000, number);
        frame(i);
        // (packets of one frame and of several frames both work)
        if i % 2 == 1 {
            fed += pump(&mut sender, &mut viewer, &mut names_sent);
        }
    }
    local.collect();
    assert!(fed > 0);
    assert_eq!(viewer.collect(), fed, "collect tells how many records were fed");
    assert_eq!(viewer.collect(), 0);
    let (a, b) = (local.capture(), viewer.capture());
    let mine = picture(a, "stream-main");
    assert!(mine.iter().any(|l| l.starts_with("zone 2 stream leaf")), "{mine:#?}");
    assert!(mine.iter().filter(|l| l.starts_with("frame ")).count() == 5, "six marks are five frames: {mine:#?}");
    assert!(mine.iter().any(|l| l.starts_with("event stream reset")));
    assert!(mine.iter().any(|l| l.starts_with("work frame ")), "the GPU work is tied to frames: {mine:#?}");
    assert_eq!(mine, picture(b, "stream-main"));
    assert_eq!(picture(a, "stream-gpu"), picture(b, "stream-gpu"));
    let kind = |c: &Capture| c.threads.iter().find(|t| t.name == "stream-gpu").map(|t| t.kind);
    assert_eq!(kind(b), Some(LaneKind::Gpu));
    assert_eq!(b.lost, 0);
}

#[test]
#[cfg_attr(feature = "disable", ignore = "nothing is recorded")]
fn a_zone_is_small_on_the_wire_and_filters_leave_zones_out() {
    let _turn = turn();
    let _on = rf_trace::hold();
    rf_trace::set_thread_name("stream-size");
    let mut all = Sender::new();
    let mut top_only = Sender::new();
    top_only.set_min_zone_ns(60_000_000_000); // (a minute: no zone below the top level is that long)
    let mut no_zones = Sender::new();
    no_zones.set_zones(false);
    for i in 0..200 {
        frame(i);
    }
    let (mut a, mut b, mut c) = (Vec::new(), Vec::new(), Vec::new());
    let records = all.poll(&mut a);
    // 3 zones, a counter and a frame mark per frame (the test runner's
    // other threads may add a few)
    assert!(records >= 1000, "{records}");
    let per_record = a.len() as f64 / records as f64;
    assert!(per_record < 10.0, "{per_record} bytes per record; a ring record is 24");
    let top = top_only.poll(&mut b);
    let none = no_zones.poll(&mut c);
    assert!(top < records && none < top, "{records} {top} {none}");
    let read = |packet: &[u8]| {
        let mut viewer = Collector::remote(60.0);
        viewer.feed(1, &rf_trace::stream::names_from(1), packet).unwrap();
        let c = viewer.capture();
        let t = c.threads.iter().find(|t| t.name == "stream-size").expect("the lane");
        (t.rows.first().map_or(0, |r| r.len()), t.rows.iter().skip(1).map(|r| r.len()).sum::<usize>(), c.frames.len())
    };
    assert_eq!(read(&a), (200, 400, 199));
    assert_eq!(read(&b), (200, 0, 199), "only the zones of the top level");
    assert_eq!(read(&c), (0, 0, 199), "frames and counters only");
    // nothing new: nothing is written
    let mut empty = Vec::new();
    assert_eq!(no_zones.poll(&mut empty), 0);
    assert!(empty.is_empty(), "{empty:?}");
}

#[test]
#[cfg_attr(feature = "disable", ignore = "nothing is recorded")]
fn a_hold_keeps_tracing_on_and_gives_it_back() {
    let _turn = turn();
    rf_trace::set_enabled(false);
    assert!(!rf_trace::enabled());
    let a = rf_trace::hold();
    assert!(rf_trace::enabled());
    // the app's own switch does not turn a viewer's records off
    rf_trace::set_enabled(true);
    rf_trace::set_enabled(false);
    assert!(rf_trace::enabled());
    let b = rf_trace::hold();
    drop(a);
    assert!(rf_trace::enabled());
    drop(b);
    assert!(!rf_trace::enabled(), "the last hold is gone, and the switch is off");
    // and a hold that ends leaves the switch as it was set meanwhile
    let c = rf_trace::hold();
    rf_trace::set_enabled(true);
    drop(c);
    assert!(rf_trace::enabled());
    rf_trace::set_enabled(false);
}

#[test]
fn a_broken_packet_is_an_error_and_never_a_panic() {
    let _turn = turn();
    let _on = rf_trace::hold();
    rf_trace::set_thread_name("stream-broken");
    let mut sender = Sender::new();
    for i in 0..20 {
        frame(i);
    }
    let mut packet = Vec::new();
    sender.poll(&mut packet);
    let names = rf_trace::stream::names_from(1);
    // every cut of the packet, and every byte changed: an error or a
    // capture, never a panic and never a huge allocation
    for cut in 0..packet.len().min(400) {
        let _ = Collector::remote(1.0).feed(1, &names, &packet[..cut]);
    }
    let mut seed = 12345u32;
    for _ in 0..2000 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut broken = packet.clone();
        let at = (seed >> 8) as usize % broken.len();
        broken[at] = (seed >> 24) as u8;
        let _ = Collector::remote(1.0).feed(1, &names, &broken);
    }
    // names with ids that make no sense are left out
    let mut viewer = Collector::remote(1.0);
    viewer.feed(u32::MAX - 1, &["a", "b", "c"], &[]).unwrap();
    viewer.feed(0, &["zero"], &[]).unwrap();
    assert!(viewer.capture().names.len() < 8);
}

#[test]
#[cfg_attr(feature = "disable", ignore = "nothing is recorded")]
fn a_lane_that_ended_goes_from_the_viewer_too() {
    let _turn = turn();
    let _on = rf_trace::hold();
    let mut sender = Sender::new();
    let mut viewer = Collector::remote(0.001);
    let mut names_sent = 1;
    std::thread::Builder::new()
        .name("stream-short-lived".into())
        .spawn(|| {
            zone!("stream short work");
            spin(20);
        })
        .unwrap()
        .join()
        .unwrap();
    pump(&mut sender, &mut viewer, &mut names_sent);
    let has = |c: &Collector| c.capture().threads.iter().any(|t| t.name == "stream-short-lived");
    // (the thread ended before the first packet: its block says so, and
    // the lane stays while its zones are in the capture)
    rf_trace::set_thread_name("stream-ended-main");
    spin(3000);
    {
        zone!("stream later");
    }
    pump(&mut sender, &mut viewer, &mut names_sent);
    assert!(!has(&viewer), "the lane's zones are older than the time to keep, and its thread ended");
}
