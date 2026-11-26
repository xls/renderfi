//! Zones, counters, frames, lanes, the ring, and the two file formats.
//! Tracing is one switch for the whole process, so the tests take turns.

use rf_trace::{Capture, Collector, Lane, LaneKind, Thread, counter, event, zone};
use std::sync::{Mutex, MutexGuard};

static TURN: Mutex<()> = Mutex::new(());

/// Take the turn, name this thread's lane and turn tracing on.
fn start(name: &str) -> (MutexGuard<'static, ()>, Collector) {
    let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    rf_trace::set_enabled(true);
    rf_trace::set_thread_name(name);
    (turn, Collector::new(60.0))
}

fn thread<'a>(c: &'a Capture, name: &str) -> &'a Thread {
    c.threads.iter().find(|t| t.name == name).unwrap_or_else(|| panic!("no lane called {name}"))
}

fn names(c: &Capture, t: &Thread, depth: usize) -> Vec<String> {
    t.rows[depth].iter().map(|z| c.name(z.name).to_string()).collect()
}

fn spin(micros: u64) {
    let t = std::time::Instant::now();
    while t.elapsed().as_micros() < micros as u128 {
        std::hint::spin_loop();
    }
}

fn work(inner: bool) {
    zone!("outer");
    spin(50);
    if inner {
        zone!("inner a");
        spin(50);
    }
    {
        zone!("inner b");
        spin(50);
        zone!("leaf");
        spin(20);
    }
}

#[test]
#[cfg_attr(feature = "disable", ignore = "nothing is recorded")]
fn zones_nest_and_keep_their_order_on_every_thread() {
    let (_turn, mut collector) = start("nest-main");
    work(true);
    work(false);
    let workers: Vec<_> = (0..3)
        .map(|i| {
            std::thread::Builder::new()
                .name(format!("nest-worker-{i}"))
                .spawn(move || {
                    for _ in 0..=i {
                        work(true);
                    }
                })
                .unwrap()
        })
        .collect();
    workers.into_iter().for_each(|w| w.join().unwrap());
    collector.collect();
    rf_trace::set_enabled(false);
    let c = collector.capture();

    let main = thread(c, "nest-main");
    assert_eq!(main.kind, LaneKind::Thread);
    assert_eq!(names(c, main, 0), ["outer", "outer"]);
    assert_eq!(names(c, main, 1), ["inner a", "inner b", "inner b"]);
    assert_eq!(names(c, main, 2), ["leaf", "leaf"]);
    for (depth, row) in main.rows.iter().enumerate() {
        // in time order, not overlapping, and inside a zone of the row above
        assert!(row.iter().zip(row.iter().skip(1)).all(|(a, b)| a.end <= b.start), "row {depth} overlaps");
        for z in row {
            assert!(z.end >= z.start);
            if depth > 0 {
                assert!(main.rows[depth - 1].iter().any(|p| p.start <= z.start && z.end <= p.end), "a zone of row {depth} has no parent");
            }
        }
    }
    // self time: the first outer zone without its two children
    let outer = main.rows[0][0];
    let children: u64 = main.rows[1].iter().take(2).map(|z| z.duration()).sum();
    assert_eq!(main.self_time(0, &outer), outer.duration() - children);
    assert!(outer.duration() >= 170_000, "50 + 50 + 50 + 20 us of work, got {} ns", outer.duration());
    assert!(outer.duration() < 50_000_000, "the clock is far off: {} ns", outer.duration());

    for i in 0..3 {
        let t = thread(c, &format!("nest-worker-{i}"));
        assert_eq!(t.rows[0].len(), i + 1);
        assert_eq!(t.rows[1].len(), 2 * (i + 1));
        assert_eq!(names(c, t, 2), vec!["leaf"; i + 1]);
    }
    // the same name has one id on every thread
    let outer_ids: std::collections::HashSet<u32> = c.threads.iter().filter_map(|t| t.rows.first()?.front()).map(|z| z.name).collect();
    assert_eq!(outer_ids.len(), 1);
}

#[test]
#[cfg_attr(feature = "disable", ignore = "nothing is recorded")]
fn a_full_ring_keeps_the_newest_records() {
    let (_turn, mut collector) = start("wrap-main");
    let total = rf_trace::RING_RECORDS + 5000;
    for i in 0..total {
        counter!("wrap", i);
    }
    collector.collect();
    rf_trace::set_enabled(false);
    let c = collector.capture();
    let id = c.names.iter().position(|n| n == "wrap").unwrap() as u32;
    let samples = &c.counters.iter().find(|t| t.name == id).unwrap().samples;
    assert!(samples.len() <= rf_trace::RING_RECORDS && samples.len() >= rf_trace::RING_RECORDS - 1, "{}", samples.len());
    assert_eq!(c.lost as usize + samples.len(), total);
    // the newest ones, in order, none missing
    assert_eq!(samples.back().unwrap().1, (total - 1) as f64);
    assert!(samples.iter().zip(samples.iter().skip(1)).all(|(a, b)| b.1 == a.1 + 1.0 && b.0 >= a.0));
    // a second collect finds nothing new
    assert_eq!(collector.collect(), 0);
}

#[test]
#[cfg_attr(feature = "disable", ignore = "nothing is recorded")]
fn counters_events_and_frames() {
    let (_turn, mut collector) = start("frames-main");
    rf_trace::frame_mark(); // the first mark only starts frame 0
    for frame in 0..4 {
        {
            zone!("frame work");
            spin(100);
            counter!("nodes", 100 + frame);
            if frame == 2 {
                event!("atlas reset", 7);
            }
        }
        rf_trace::frame_mark();
        collector.collect(); // collecting between frames must not cut them
    }
    rf_trace::set_enabled(false);
    // off: nothing is recorded, and the value is not even computed
    fn never() -> u64 {
        panic!("computed while tracing is off")
    }
    counter!("nodes", never());
    rf_trace::frame_mark();
    {
        zone!("frame work");
    }
    assert_eq!(collector.collect(), 0);

    let c = collector.capture();
    let main = c.threads.iter().position(|t| t.name == "frames-main").unwrap() as u32;
    assert_eq!(c.frame_thread, Some(main));
    assert_eq!(c.frames.iter().map(|f| f.index).collect::<Vec<_>>(), [0, 1, 2, 3]);
    assert!(c.frames.iter().zip(c.frames.iter().skip(1)).all(|(a, b)| a.end == b.start));
    // one "frame work" zone inside each frame
    let zones = &c.threads[main as usize].rows[0];
    assert_eq!(zones.len(), 4);
    for (f, z) in c.frames.iter().zip(zones) {
        assert!(f.start <= z.start && z.end <= f.end);
        assert!(f.end - f.start >= 100_000);
    }
    let nodes = c.counters.iter().find(|t| c.name(t.name) == "nodes").unwrap();
    assert_eq!(nodes.samples.iter().map(|s| s.1).collect::<Vec<_>>(), [100.0, 101.0, 102.0, 103.0]);
    let events: Vec<_> = c.events.iter().map(|e| (c.name(e.name), e.value, e.thread)).collect();
    assert_eq!(events, [("atlas reset", 7.0, main)]);
    let reset = c.events[0].time;
    assert!(c.frames[2].start <= reset && reset <= c.frames[2].end);
}

#[test]
#[cfg_attr(feature = "disable", ignore = "nothing is recorded")]
fn old_records_are_dropped_after_the_time_to_keep() {
    let (_turn, mut collector) = start("keep-main");
    collector.set_keep(0.02);
    {
        zone!("old");
    }
    counter!("keep", 1);
    collector.collect();
    assert_eq!(thread(collector.capture(), "keep-main").rows[0].len(), 1);
    std::thread::sleep(std::time::Duration::from_millis(40));
    {
        zone!("new");
    }
    counter!("keep", 2);
    collector.collect();
    rf_trace::set_enabled(false);
    let c = collector.capture();
    assert_eq!(names(c, thread(c, "keep-main"), 0), ["new"]);
    // a counter keeps its last value from before the cut
    let keep = c.counters.iter().find(|t| c.name(t.name) == "keep").unwrap();
    assert_eq!(keep.samples.iter().map(|s| s.1).collect::<Vec<_>>(), [1.0, 2.0]);
}

#[test]
#[cfg_attr(feature = "disable", ignore = "nothing is recorded")]
fn lanes_take_gpu_zones_and_a_tools_own_zones() {
    let (_turn, mut collector) = start("lane-main");
    let mut gpu = Lane::new("lane-gpu", LaneKind::Gpu);
    let mut tool = Lane::new("lane-tool", LaneKind::Tool);
    let t0 = rf_trace::now_ns();
    gpu.zone(rf_trace::site!("gpu frame"), t0 + 1000, t0 + 9000, 0);
    gpu.zone(rf_trace::site!("ui pass"), t0 + 2000, t0 + 5000, 1);
    {
        zone!("app work");
        let _scope = tool.enter();
        zone!("viewer work");
        zone!("viewer detail");
    }
    {
        zone!("app again");
    }
    // begin/end by id (the C API)
    let id = rf_trace::intern("by id");
    assert_eq!(id, rf_trace::intern("by id"));
    rf_trace::begin(id);
    rf_trace::begin(rf_trace::intern("by id inner"));
    rf_trace::end();
    rf_trace::end();
    rf_trace::end(); // one too many: ignored
    collector.collect();
    rf_trace::set_enabled(false);
    let c = collector.capture();

    let g = thread(c, "lane-gpu");
    assert_eq!(g.kind, LaneKind::Gpu);
    assert_eq!((names(c, g, 0), names(c, g, 1)), (vec!["gpu frame".to_string()], vec!["ui pass".to_string()]));
    // times survive the trip through clock ticks to within a tick
    let z = g.rows[1][0];
    assert!(z.start.abs_diff(t0 + 2000) <= 2 && z.duration().abs_diff(3000) <= 2, "{z:?}");

    let t = thread(c, "lane-tool");
    assert_eq!(t.kind, LaneKind::Tool);
    assert_eq!((names(c, t, 0), names(c, t, 1)), (vec!["viewer work".to_string()], vec!["viewer detail".to_string()]));
    // the app's lane has no viewer zones, and its depth is right again after the scope
    let main = thread(c, "lane-main");
    assert_eq!(names(c, main, 0), ["app work", "app again", "by id"]);
    assert_eq!(names(c, main, 1), ["by id inner"]);
    assert_eq!(main.rows.len(), 2);
}

#[test]
#[cfg_attr(feature = "disable", ignore = "nothing is recorded")]
fn gpu_work_shows_under_the_frame_that_made_it() {
    let (_turn, mut collector) = start("work-main");
    let mut gpu = Lane::new("work-gpu", LaneKind::Gpu);
    let site = rf_trace::site!("gpu frame");
    rf_trace::frame_mark(); // frame 0 starts here
    // frame 0 submits work that the GPU only runs during frame 1 (vsync)
    let made = rf_trace::frame_number();
    {
        zone!("record");
        spin(100);
    }
    rf_trace::frame_mark();
    let t = rf_trace::now_ns();
    gpu.frame_zone(site, t + 10_000, t + 60_000, made);
    // the collector may read the GPU lane before the frame thread: the work waits for its mark
    collector.collect();
    let frame1 = rf_trace::frame_number();
    rf_trace::frame_mark();
    let t = rf_trace::now_ns();
    gpu.frame_zone(site, t + 5_000, t + 9_000, frame1);
    // work of a frame that is not marked yet waits
    let frame2 = rf_trace::frame_number();
    gpu.frame_zone(site, t + 20_000, t + 30_000, frame2);
    collector.collect();
    let c = collector.capture().clone();
    assert_eq!(c.frames.len(), 2);
    let g = c.threads.iter().position(|t| t.name == "work-gpu").unwrap() as u32;
    let work: Vec<_> = c.work.iter().map(|w| (w.frame, w.thread)).collect();
    assert_eq!(work, [(0, g), (1, g)]);
    // frame 0 ended before its GPU work began: start time alone would put it in frame 1
    let w0 = c.work[0];
    assert!(w0.start > c.frames[0].end && (w0.end - w0.start).abs_diff(50_000) <= 2, "{w0:?}");
    assert_eq!(c.work_of(0, LaneKind::Gpu).count(), 1);
    assert_eq!(c.work_of(0, LaneKind::Thread).count(), 0);
    rf_trace::frame_mark();
    collector.collect();
    rf_trace::set_enabled(false);
    assert_eq!(collector.capture().work.back().map(|w| w.frame), Some(2));
    // the ties survive the file
    let c = collector.capture();
    assert_eq!(Capture::from_bytes(&c.to_bytes()).unwrap().work, c.work);
}

#[test]
#[cfg_attr(feature = "disable", ignore = "nothing is recorded")]
fn the_lane_of_an_ended_thread_goes_when_it_is_empty() {
    let (_turn, mut collector) = start("ended-main");
    collector.set_keep(0.01);
    std::thread::Builder::new()
        .name("ended-worker".into())
        .spawn(|| {
            zone!("short work");
        })
        .unwrap()
        .join()
        .unwrap();
    collector.collect();
    assert_eq!(thread(collector.capture(), "ended-worker").rows[0].len(), 1);
    std::thread::sleep(std::time::Duration::from_millis(30));
    {
        zone!("later");
    }
    collector.collect();
    rf_trace::set_enabled(false);
    let c = collector.capture();
    assert!(c.threads.iter().all(|t| t.name != "ended-worker"));
    assert_eq!(names(c, thread(c, "ended-main"), 0), ["later"]);
}

/// A capture made by hand: two lanes, frames, a counter, an event.
fn sample() -> Capture {
    let mut c = Capture::new();
    let main = c.add_thread("main \"ui\"", LaneKind::Thread);
    let gpu = c.add_thread("GPU", LaneKind::Gpu);
    let (update, layout, pass, nodes, note) = (c.name_id("update"), c.name_id("layout\\text"), c.name_id("ui pass"), c.name_id("nodes"), c.name_id("note\n2"));
    for f in 0..3u64 {
        let t = f * 16_000_000;
        c.push_zone(main, update, t + 1000, t + 900_500, 0);
        c.push_zone(main, layout, t + 2000, t + 400_000, 1);
        c.push_zone(gpu, pass, t + 950_000, t + 1_200_000, 0);
        c.push_work(gpu, f, t + 950_000, t + 1_200_000);
        c.push_counter(nodes, t + 500, 100.0 + f as f64 * 0.5);
        c.push_frame(0, t + 16_000_000);
    }
    c.frame_thread = Some(main);
    c.events.push_back(rf_trace::Event { time: 5000, thread: main, name: note, value: -1.5 });
    c.lost = 3;
    c
}

#[test]
fn a_capture_survives_the_binary_file() {
    let c = sample();
    let bytes = c.to_bytes();
    assert_eq!(Capture::from_bytes(&bytes).unwrap(), c);
    // through a file
    let path = std::env::temp_dir().join(format!("rf-trace-test-{}.rftrace", std::process::id()));
    c.save(&path).unwrap();
    let loaded = Capture::load(&path);
    let _ = std::fs::remove_file(&path);
    assert_eq!(loaded.unwrap(), c);
    // a broken file is an error, never a panic
    assert!(Capture::from_bytes(b"something else").is_err());
    // (a file from before the work section ends after `lost`: it loads without work)
    let old_end = bytes.len() - 4 - 28 * c.work.len();
    for cut in (0..bytes.len()).filter(|&cut| cut != old_end) {
        assert!(Capture::from_bytes(&bytes[..cut]).is_err(), "cut at {cut}");
    }
    let old = Capture::from_bytes(&bytes[..old_end]).unwrap();
    assert!(old.work.is_empty() && old.zone_count() == c.zone_count());
    let mut seed = 12345u32;
    for _ in 0..2000 {
        let mut broken = bytes.clone();
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let at = 8 + (seed >> 8) as usize % (broken.len() - 8);
        broken[at] = (seed >> 24) as u8;
        let _ = Capture::from_bytes(&broken);
    }
}

// ---- a small JSON reader, to check the export ---------------------------------

#[derive(Debug, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> &Json {
        match self {
            Json::Object(fields) => fields.iter().find(|(k, _)| k == key).map_or(&Json::Null, |(_, v)| v),
            _ => &Json::Null,
        }
    }
    fn str(&self) -> &str {
        if let Json::String(s) = self { s } else { panic!("not a string: {self:?}") }
    }
    fn num(&self) -> f64 {
        if let Json::Number(n) = self { *n } else { panic!("not a number: {self:?}") }
    }
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn space(&mut self) {
        while self.at < self.s.len() && self.s[self.at].is_ascii_whitespace() {
            self.at += 1;
        }
    }
    fn eat(&mut self, c: u8) {
        self.space();
        assert_eq!(self.s[self.at] as char, c as char, "at byte {}", self.at);
        self.at += 1;
    }
    fn peek(&mut self) -> u8 {
        self.space();
        self.s[self.at]
    }
    fn string(&mut self) -> String {
        self.eat(b'"');
        let mut out = Vec::new();
        loop {
            let c = self.s[self.at];
            self.at += 1;
            match c {
                b'"' => return String::from_utf8(out).unwrap(),
                b'\\' => {
                    let e = self.s[self.at];
                    self.at += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'u' => {
                            let hex = std::str::from_utf8(&self.s[self.at..self.at + 4]).unwrap();
                            out.push(u8::from_str_radix(hex, 16).unwrap());
                            self.at += 4;
                        }
                        other => out.push(other),
                    }
                }
                c => {
                    assert!(c >= 0x20, "a raw control character in a string");
                    out.push(c);
                }
            }
        }
    }
    fn value(&mut self) -> Json {
        match self.peek() {
            b'{' => {
                self.eat(b'{');
                let mut fields = Vec::new();
                while self.peek() != b'}' {
                    if !fields.is_empty() {
                        self.eat(b',');
                    }
                    let key = self.string();
                    self.eat(b':');
                    fields.push((key, self.value()));
                }
                self.eat(b'}');
                Json::Object(fields)
            }
            b'[' => {
                self.eat(b'[');
                let mut items = Vec::new();
                while self.peek() != b']' {
                    if !items.is_empty() {
                        self.eat(b',');
                    }
                    items.push(self.value());
                }
                self.eat(b']');
                Json::Array(items)
            }
            b'"' => Json::String(self.string()),
            b't' => {
                self.at += 4;
                Json::Bool(true)
            }
            b'f' => {
                self.at += 5;
                Json::Bool(false)
            }
            b'n' => {
                self.at += 4;
                Json::Null
            }
            _ => {
                let start = self.at;
                while self.at < self.s.len() && matches!(self.s[self.at], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E') {
                    self.at += 1;
                }
                Json::Number(std::str::from_utf8(&self.s[start..self.at]).unwrap().parse().unwrap())
            }
        }
    }
}

fn parse(text: &str) -> Json {
    let mut p = Parser { s: text.as_bytes(), at: 0 };
    let v = p.value();
    p.space();
    assert_eq!(p.at, text.len(), "text after the JSON value");
    v
}

#[test]
fn the_chrome_export_is_valid_trace_event_json() {
    let c = sample();
    let root = parse(&c.to_chrome_json());
    let Json::Array(events) = root.get("traceEvents") else { panic!("no traceEvents array") };
    let of = |ph: &str| events.iter().filter(|e| e.get("ph").str() == ph).collect::<Vec<_>>();

    // every event has a phase, a process and a name; timed ones a time
    for e in events {
        assert!(matches!(e.get("ph").str(), "M" | "X" | "C" | "i"));
        assert_eq!(e.get("pid").num(), 1.0);
        assert!(!e.get("name").str().is_empty());
        if e.get("ph").str() != "M" {
            assert!(e.get("ts").num() >= 0.0);
        }
    }
    // lanes: names (quotes escaped), one tid each
    let lanes: Vec<_> = of("M").into_iter().filter(|e| e.get("name").str() == "thread_name").map(|e| (e.get("tid").num(), e.get("args").get("name").str())).collect();
    assert_eq!(lanes, [(1.0, "main \"ui\""), (2.0, "GPU (GPU)")]);
    // zones: complete events in microseconds
    let zones = of("X");
    assert_eq!(zones.len(), 9);
    let first = zones.iter().find(|e| e.get("name").str() == "update").unwrap();
    assert_eq!((first.get("tid").num(), first.get("ts").num(), first.get("dur").num()), (1.0, 1.0, 899.5));
    assert!(zones.iter().any(|e| e.get("name").str() == "layout\\text"));
    assert_eq!(zones.iter().filter(|e| e.get("tid").num() == 2.0).count(), 3);
    // counters, the event, frame marks
    let counters = of("C");
    assert_eq!(counters.iter().map(|e| e.get("args").get("value").num()).collect::<Vec<_>>(), [100.0, 100.5, 101.0]);
    assert!(counters.iter().all(|e| e.get("name").str() == "nodes"));
    let instants = of("i");
    let note = instants.iter().find(|e| e.get("name").str() == "note\n2").unwrap();
    assert_eq!((note.get("s").str(), note.get("args").get("value").num(), note.get("ts").num()), ("t", -1.5, 5.0));
    let frames: Vec<_> = instants.iter().filter(|e| e.get("name").str() == "frame").collect();
    assert_eq!(frames.iter().map(|e| e.get("ts").num()).collect::<Vec<_>>(), [16000.0, 32000.0, 48000.0]);
    assert!(frames.iter().all(|e| e.get("s").str() == "g"));
}

/// With tracing off a zone must cost nothing that can be measured: one
/// atomic load and a branch. The bound is generous (a slow, busy machine).
#[test]
fn zones_cost_next_to_nothing_while_tracing_is_off() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    rf_trace::set_enabled(false);
    #[inline(never)]
    fn body(i: u64) -> u64 {
        zone!("off");
        counter!("off counter", i);
        std::hint::black_box(i)
    }
    let run = |n: u64| {
        let t = std::time::Instant::now();
        let mut sum = 0u64;
        for i in 0..n {
            sum = sum.wrapping_add(body(i));
        }
        std::hint::black_box(sum);
        t.elapsed().as_nanos() as f64 / n as f64
    };
    // The best of many short runs, each batch on a new thread: on a busy
    // machine (other builds, other tests) a thread can land on a core that
    // is slow for a while.
    let best = (0..8)
        .map(|_| std::thread::spawn(move || (0..10).map(|_| run(250_000)).fold(f64::MAX, f64::min)).join().unwrap())
        .fold(f64::MAX, f64::min);
    println!("a zone and a counter with tracing off: {best:.2} ns (with the call around them)");
    assert!(best < 10.0, "a zone costs {best:.2} ns while tracing is off");
}

/// With tracing on a zone stays cheap. Also a generous bound.
#[test]
fn zones_stay_cheap_while_tracing_is_on() {
    let (_turn, mut collector) = start("cost-main");
    #[inline(never)]
    fn body(i: u64) -> u64 {
        zone!("on");
        std::hint::black_box(i)
    }
    let mut best = f64::MAX;
    for _ in 0..5 {
        let t = std::time::Instant::now();
        for i in 0..200_000 {
            std::hint::black_box(body(i));
        }
        best = best.min(t.elapsed().as_nanos() as f64 / 200_000.0);
    }
    collector.collect();
    rf_trace::set_enabled(false);
    println!("a zone with tracing on: {best:.1} ns");
    // debug builds are several times slower than release
    assert!(best < if cfg!(debug_assertions) { 2000.0 } else { 250.0 }, "a zone costs {best:.1} ns while tracing is on");
}
