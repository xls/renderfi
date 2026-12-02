//! The profiler stream over a real socket: a client subscribes
//! (`Profiler.enable`) and gets the app's frames, zones and counters as
//! `Profiler.data` events; without a subscriber the app records nothing
//! and the server reads nothing.
//!
//! Tracing is one switch for the whole process, so everything is one test.

use rf_inspect::{Agent, Client, Endpoint, Json, Server, ServerOptions};
use rf_testkit::TestApp;
use rf_trace::Collector;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use renderfi::time::Instant;

const MARKUP: &str = r##"<box id="root" style="flex-direction: column; padding: 10; background-color: #202020">
  <text id="label">Hello</text>
</box>"##;

/// What the app side tells the client script.
#[derive(Default)]
struct Probe {
    /// Tracing is on (`rf_trace::enabled`), as the app sees it.
    tracing: AtomicBool,
    /// `Server::profile_polls` and `Server::profile_subscribers`.
    polls: AtomicU64,
    subscribers: AtomicU64,
    /// Frames the app made (frame marks).
    frames: AtomicU64,
}

/// One frame of the app, with zones, a counter and a frame mark, as
/// rf-app's renderer makes them.
fn app_frame(app: &mut TestApp, n: u64) {
    {
        rf_trace::zone!("test frame");
        app.ui.set(app.ui.find("label").expect("the label"), "text", format!("frame {n}").as_str()).unwrap();
        {
            rf_trace::zone!("test build");
            app.frame();
        }
        rf_trace::counter!("test nodes", 3 + n % 2);
    }
    rf_trace::frame_mark();
}

fn serve_while<T: Send>(app: &mut TestApp, probe: &Probe, script: impl FnOnce(Endpoint) -> T + Send) -> T {
    let dir = std::env::temp_dir().join(format!("rf-inspect-profiler-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let options = ServerOptions { app: "profiler-test".into(), mode: "debug".into(), dir: Some(dir), ..Default::default() };
    let mut agent = Agent::new(&options.app);
    let mut server = Some(Server::start(options).expect("the server starts"));
    let endpoint = server.as_ref().unwrap().endpoint().clone();
    std::thread::scope(|s| {
        let client = s.spawn(move || script(endpoint));
        let started = Instant::now();
        let mut n = 0;
        while !client.is_finished() {
            if started.elapsed() > Duration::from_secs(60) {
                // (closing the server ends the client's read, so the scope can end)
                server = None;
                panic!("the client script hangs");
            }
            let server = server.as_mut().unwrap();
            server.serve(&mut agent, &mut app.ui);
            app_frame(app, n);
            n += 1;
            probe.tracing.store(rf_trace::enabled(), Ordering::Release);
            probe.polls.store(server.profile_polls(), Ordering::Release);
            probe.subscribers.store(server.profile_subscribers() as u64, Ordering::Release);
            probe.frames.store(n, Ordering::Release);
            std::thread::sleep(Duration::from_millis(1));
        }
        client.join().expect("the client script")
    })
}

/// Let the app make some frames.
fn frames(probe: &Probe, count: u64) {
    let from = probe.frames.load(Ordering::Acquire);
    let deadline = Instant::now() + Duration::from_secs(20);
    while probe.frames.load(Ordering::Acquire) < from + count {
        assert!(Instant::now() < deadline, "the app makes no frames");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Put the `Profiler.data` events the client has into the collector.
/// Returns (events, records, dropped).
fn feed(c: &mut Client, viewer: &mut Collector, last_seq: &mut u64) -> (usize, u64, u64) {
    let (mut events, mut records, mut dropped) = (0, 0, 0);
    // (a few at a time: the stream never ends by itself)
    for _ in 0..8 {
        let Some(e) = c.next_event(Duration::from_millis(30)).unwrap() else { break };
        if e.get("method").as_str() != Some("Profiler.data") {
            continue;
        }
        let p = e.get("params");
        let seq = p.get("seq").as_u64().expect("seq");
        assert_eq!(seq, *last_seq + 1, "events come in order, none is missing");
        *last_seq = seq;
        let names: Vec<&str> = p.get("names").items().iter().filter_map(Json::as_str).collect();
        let data = rf_inspect::base64_decode(p.get("data").as_str().expect("data")).expect("base64");
        let got = viewer.feed(p.get("firstName").as_u64().expect("firstName") as u32, &names, &data).expect("the packet reads");
        assert_eq!(got as u64, p.get("records").as_u64().unwrap());
        events += 1;
        records += got as u64;
        dropped += p.get("dropped").as_u64().unwrap();
    }
    (events, records, dropped)
}

#[test]
fn the_profiler_stream_costs_nothing_without_a_subscriber() {
    rf_trace::set_enabled(false);
    let mut app = TestApp::with_widgets(TestApp::widgets_ui(), MARKUP, (200.0, 120.0));
    let probe = Probe::default();
    serve_while(&mut app, &probe, |endpoint| {
        let (mut c, _) = Client::connect(&endpoint).unwrap();

        // ---- attached, not subscribed: nothing is recorded, nothing is read ----
        frames(&probe, 20);
        let state = c.call("Profiler.getState", Json::Null).unwrap();
        assert_eq!(state.get("tracing").as_bool(), Some(false), "{state}");
        assert_eq!(state.get("subscribers").as_u64(), Some(0));
        assert_eq!(state.get("polls").as_u64(), Some(0), "no subscriber: the trace rings were never read");
        assert!(!probe.tracing.load(Ordering::Acquire), "no subscriber: tracing is off, a zone costs one load");
        assert_eq!(probe.polls.load(Ordering::Acquire), 0);
        assert!(c.next_event(Duration::from_millis(50)).unwrap().is_none(), "no event without a subscription");

        // ---- subscribed: frames, zones and counters come ----
        let settings = c.call("Profiler.enable", Json::obj([("interval", Json::Int(20))])).unwrap();
        assert_eq!(settings.get("enabled").as_bool(), Some(true), "{settings}");
        assert_eq!(settings.get("interval").as_u64(), Some(20));
        assert_eq!(settings.get("zones").as_bool(), Some(true));
        let mut viewer = Collector::remote(60.0);
        let mut seq = 0;
        let (mut events, mut records) = (0, 0);
        let deadline = Instant::now() + Duration::from_secs(20);
        while viewer.capture().frames.len() < 30 {
            assert!(Instant::now() < deadline, "30 frames never came: {} frames, {events} events", viewer.capture().frames.len());
            let (e, r, dropped) = feed(&mut c, &mut viewer, &mut seq);
            assert_eq!(dropped, 0);
            events += e;
            records += r;
        }
        assert!(probe.tracing.load(Ordering::Acquire));
        assert_eq!(probe.subscribers.load(Ordering::Acquire), 1);
        assert!(probe.polls.load(Ordering::Acquire) > 0);
        // (one event per interval at most: many frames share an event)
        assert!(events >= 2 && records as usize >= 30 * 4, "{events} events, {records} records");
        let capture = viewer.capture();
        let frames_got = capture.frames.len();
        assert!(events < frames_got, "{events} events for {frames_got} frames: the interval gathers frames");
        // frame timings: frames follow each other without a hole
        for pair in capture.frames.iter().collect::<Vec<_>>().windows(2) {
            assert_eq!(pair[0].end, pair[1].start);
            assert_eq!(pair[0].index + 1, pair[1].index);
            assert!(pair[1].end > pair[1].start);
        }
        // zones, with their names and their nesting
        let lane = capture.frame_thread.map(|t| &capture.threads[t as usize]).expect("the lane of the frame marks");
        let names_of = |depth: usize| lane.rows.get(depth).map(|r| r.iter().map(|z| capture.name(z.name)).collect::<Vec<_>>()).unwrap_or_default();
        let top = names_of(0);
        assert!(top.iter().filter(|n| **n == "test frame").count() >= 30, "{top:?}");
        assert!(names_of(1).contains(&"test build"), "{:?}", names_of(1));
        let outer = lane.rows[0].iter().find(|z| capture.name(z.name) == "test frame").unwrap();
        let inner = lane.zones_in(1, outer.start, outer.end).find(|z| capture.name(z.name) == "test build").expect("the build zone is inside the frame zone");
        assert!(inner.start >= outer.start && inner.end <= outer.end);
        // counters
        let track = capture.counters.iter().find(|t| capture.name(t.name) == "test nodes").expect("the counter");
        assert!(track.samples.len() >= 30);
        assert!(track.samples.iter().all(|(_, v)| *v == 3.0 || *v == 4.0), "{:?}", track.samples);
        assert_eq!(capture.lost, 0);

        // ---- frames and counters only ----
        let settings = c.call("Profiler.enable", Json::obj([("interval", Json::Int(20)), ("zones", false.into())])).unwrap();
        assert_eq!(settings.get("zones").as_bool(), Some(false));
        // (the events of the old stream came before this answer)
        c.events.clear();
        let mut slim = Collector::remote(60.0);
        let mut seq = 0;
        let deadline = Instant::now() + Duration::from_secs(20);
        while slim.capture().frames.len() < 10 {
            assert!(Instant::now() < deadline);
            feed(&mut c, &mut slim, &mut seq);
        }
        assert_eq!(slim.capture().zone_count(), 0, "zones false: no zone is sent");
        assert!(slim.capture().counters.iter().any(|t| slim.capture().name(t.name) == "test nodes"));
        assert_eq!(probe.subscribers.load(Ordering::Acquire), 1, "a new Profiler.enable takes the place of the old stream");

        // ---- unsubscribed: tracing is off again, and the polls stand still ----
        c.call("Profiler.disable", Json::Null).unwrap();
        frames(&probe, 5);
        assert!(!probe.tracing.load(Ordering::Acquire), "the last subscriber left: tracing is off");
        let polls = probe.polls.load(Ordering::Acquire);
        while c.next_event(Duration::from_millis(60)).unwrap().is_some() {}
        frames(&probe, 20);
        assert_eq!(probe.polls.load(Ordering::Acquire), polls, "no subscriber: the trace rings are not read");
        assert!(c.next_event(Duration::from_millis(50)).unwrap().is_none());

        // ---- a client that goes away takes its stream with it ----
        c.call("Profiler.enable", Json::Null).unwrap();
        frames(&probe, 5);
        assert!(probe.tracing.load(Ordering::Acquire));
        drop(c);
        let deadline = Instant::now() + Duration::from_secs(20);
        while probe.tracing.load(Ordering::Acquire) || probe.subscribers.load(Ordering::Acquire) != 0 {
            assert!(Instant::now() < deadline, "the stream of a closed connection stays");
            std::thread::sleep(Duration::from_millis(2));
        }
    });
    assert!(!rf_trace::enabled());
}
