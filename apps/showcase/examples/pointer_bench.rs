//! How many frames the showcase draws while the pointer moves.
//!
//!   cargo run --release -p showcase --example pointer_bench
//!
//! The real app loop (`showcase::app::App`, `rf_app::turn`) runs with a
//! pretend mouse that sends one move event each millisecond (a 1000 Hz
//! mouse). The events are made inside the program. The pointer goes over
//! the demo list, the stage and the editors. The bench prints the frames
//! per second, the time between frames and where the loop's time went,
//! with the pointer still and moving.
//!
//! Without a setting the window system is the headless one, with a
//! pretend display of 240 frames a second (in real time) and the CPU
//! renderer. `BENCH_WINDOW=1` runs on the window system of this machine:
//! a real window with the GPU renderer and the display's own frames. The
//! window closes by itself at the end; do not touch it.
//!
//! `SHOWCASE_DEMO=keyframes/spinner` picks the demo, `BENCH_SECONDS` the
//! time of each run, `BENCH_PROFILER=1` opens the profiler, `BENCH_DEMOS=1`
//! runs every demo, `BENCH_PATH=list` moves the pointer over the demo list
//! only, `BENCH_SIZE=500x400` gives the headless window another size and
//! `BENCH_CLICK=x,y` clicks there first.

use rf_app::{App as _, Flow};
use rf_platform as pf;
use std::time::Duration;
use renderfi::time::Instant;

const DISPLAY: Duration = Duration::from_micros(4167); // 240 Hz
const MOUSE: Duration = Duration::from_millis(1); // 1000 Hz

/// The app with a stopwatch around its parts of a turn.
struct Timed {
    app: showcase::app::App,
    events: u64,
    in_events: Duration,
    in_frame: Duration,
    worst_event: Duration,
    worst_frame: Duration,
}

impl rf_app::App for Timed {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        self.app.init(platform)
    }
    fn begin(&mut self, platform: &mut pf::Platform, events: Vec<pf::Event>) -> Vec<pf::Event> {
        self.app.begin(platform, events)
    }
    fn event(&mut self, platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let t = Instant::now();
        let flow = self.app.event(platform, event);
        let took = t.elapsed();
        self.events += 1;
        self.in_events += took;
        self.worst_event = self.worst_event.max(took);
        flow
    }
    fn frame(&mut self, platform: &mut pf::Platform) -> Flow {
        let t = Instant::now();
        let flow = self.app.frame(platform);
        let took = t.elapsed();
        self.in_frame += took;
        self.worst_frame = self.worst_frame.max(took);
        flow
    }
    fn timeout(&self) -> Option<Duration> {
        self.app.timeout()
    }
}

/// Where the pointer is `t` seconds into the run: a path over the whole
/// window (about 600 pixels a second).
fn path(t: f64) -> (f32, f32) {
    let (w, h) = showcase::SIZE;
    let tri = |v: f64| if v < 0.5 { v * 2.0 } else { 2.0 - v * 2.0 };
    // `BENCH_PATH=list`: down and up the demo list at the left, row by row
    if std::env::var("BENCH_PATH").as_deref() == Ok("list") {
        return (100.0, (tri((t * 0.6).fract()) * (h as f64 - 180.0) + 140.0) as f32);
    }
    let x = tri((t * 0.47).fract()) * (w as f64 - 20.0) + 10.0;
    let y = tri((t * 0.31).fract()) * (h as f64 - 20.0) + 10.0;
    (x as f32, y as f32)
}

/// One run of `seconds`. `ticks`: the pretend display (headless).
fn run(app: &mut Timed, platform: &mut pf::Platform, moving: bool, seconds: f64, pretend_display: bool) {
    let window = app.app.window().id();
    let frames_before = app.app.window().clock.stats().frames;
    (app.events, app.in_events, app.in_frame, app.worst_event, app.worst_frame) = (0, Duration::ZERO, Duration::ZERO, Duration::ZERO, Duration::ZERO);
    let start = Instant::now();
    let (mut sent, mut ticks, mut turns) = (0u64, 0u64, 0u64);
    // turns after which the app asked for no wait at all (`App::timeout` of zero)
    let mut no_wait = 0u64;
    // the times between frames
    let (mut frames, mut last_frame, mut gaps) = (frames_before, start, Vec::new());
    // how often another node got the pointer
    let (mut hovers, mut hovered) = (0u32, None);
    // how often the window asked for another mouse cursor (after a frame, as `AppWindow::draw` does)
    let (mut cursors, mut cursor) = (0u32, rf_app::cursor_icon(&app.app.window().ui.ui));
    loop {
        let now = start.elapsed();
        if now.as_secs_f64() >= seconds {
            break;
        }
        // the mouse events and display frames that are due by now
        let due = (now.as_nanos() / MOUSE.as_nanos()) as u64;
        let mut woke = !pretend_display;
        if moving {
            for i in sent..due {
                let (x, y) = path((i + 1) as f64 * MOUSE.as_secs_f64());
                platform.inject(pf::Event::PointerMoved { window, x, y });
                woke = true;
            }
        }
        sent = due;
        let wait = if pretend_display {
            let tick = (now.as_nanos() / DISPLAY.as_nanos()) as u64;
            if tick > ticks {
                platform.advance_clock(DISPLAY * (tick - ticks) as u32);
                ticks = tick;
                woke = true;
            }
            Duration::ZERO
        } else {
            // sleep as the real loop does, at most until the next mouse event
            let next = MOUSE * (due + 1) as u32;
            let wait = app.timeout().unwrap_or(Duration::from_millis(50));
            if moving { wait.min(next.saturating_sub(start.elapsed())) } else { wait.min(Duration::from_millis(50)) }
        };
        if !woke {
            std::hint::spin_loop();
            continue; // a real loop sleeps here
        }
        if rf_app::turn(app, platform, Some(wait)) == Flow::Exit {
            break;
        }
        turns += 1;
        no_wait += app.timeout().is_some_and(|t| t.is_zero()) as u64;
        let over = app.app.window().ui.ui.hovered();
        if over != hovered {
            (hovers, hovered) = (hovers + 1, over);
        }
        let drawn = app.app.window().clock.stats().frames;
        if drawn != frames {
            let at = Instant::now();
            gaps.push(at - last_frame);
            let icon = rf_app::cursor_icon(&app.app.window().ui.ui);
            if icon != cursor {
                (cursors, cursor) = (cursors + 1, icon);
            }
            (frames, last_frame) = (drawn, at);
        }
    }
    gaps.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    let at = |part: f64| gaps.get(((gaps.len() as f64 * part) as usize).min(gaps.len().saturating_sub(1))).copied().map_or(0.0, ms);
    println!(
        "{:<6} {:>6.1} fps | frame gap ms: half {:>6.2}, 99% {:>6.2}, worst {:>6.2} | {:>5} turns ({:>4} ask for no wait), {:>5} events, {:>4} hovers, {:>4} cursors | events {:>4.0}% (avg {:>6.1} us, worst {:>5.2} ms), frame {:>4.0}% (worst {:>5.2} ms)",
        if moving { "moving" } else { "still" },
        (frames - frames_before) as f64 / seconds,
        at(0.5),
        at(0.99),
        at(1.0),
        turns,
        no_wait,
        app.events,
        hovers,
        cursors,
        app.in_events.as_secs_f64() / seconds * 100.0,
        app.in_events.as_secs_f64() * 1e6 / app.events.max(1) as f64,
        ms(app.worst_event),
        app.in_frame.as_secs_f64() / seconds * 100.0,
        ms(app.worst_frame),
    );
}

/// `BENCH_FILTER=1`: click into the "Filter demos" field, type a letter and
/// measure the time until the list has other rows. In a real window the
/// loop sleeps as the app's loop does (`App::timeout`).
fn filter(app: &mut Timed, platform: &mut pf::Platform, pretend_display: bool) {
    fn rows(app: &mut Timed) -> usize {
        app.app.window().ui.ui.select("#list demo-link").map_or(0, |v| v.len())
    }
    fn pump(app: &mut Timed, platform: &mut pf::Platform, pretend_display: bool, seconds: f64, done: &mut dyn FnMut(&mut Timed) -> bool) -> Duration {
        let start = Instant::now();
        let mut ticks = 0;
        while start.elapsed().as_secs_f64() < seconds && !done(app) {
            let wait = if pretend_display {
                let tick = (start.elapsed().as_nanos() / DISPLAY.as_nanos()) as u64;
                platform.advance_clock(DISPLAY * (tick - ticks) as u32);
                ticks = tick;
                Duration::ZERO
            } else {
                app.timeout().unwrap_or(Duration::from_millis(100)).min(Duration::from_millis(100))
            };
            rf_app::turn(app, platform, Some(wait));
        }
        start.elapsed()
    }
    let window = app.app.window().id();
    let field = app.app.window().ui.ui.find("filter").expect("the filter field");
    let r = app.app.window().ui.ui.screen_rect(field).expect("laid out");
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    for pressed in [true, false] {
        platform.inject(pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: pf::Modifiers::default() });
    }
    pump(app, platform, pretend_display, 0.3, &mut |_| false);
    for letter in ['s', 'p', 'i'] {
        let before = rows(app);
        platform.inject(pf::Event::Key { window, key: pf::Key::Char(letter), pressed: true, repeat: false, mods: pf::Modifiers::default() });
        platform.inject(pf::Event::Text { window, text: letter.to_string() });
        platform.inject(pf::Event::Key { window, key: pf::Key::Char(letter), pressed: false, repeat: false, mods: pf::Modifiers::default() });
        let took = pump(app, platform, pretend_display, 3.0, &mut |app| rows(app) != before);
        println!("typed '{letter}': {before} rows -> {} rows after {:.1} ms", rows(app), took.as_secs_f64() * 1e3);
        pump(app, platform, pretend_display, 0.7, &mut |_| false);
    }
}

fn main() {
    let seconds: f64 = std::env::var("BENCH_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(3.0);
    let real = std::env::var("BENCH_WINDOW").is_ok();
    let mut platform = if real { pf::Platform::new().expect("a window system") } else { pf::Platform::headless() };
    if !real {
        platform.set_virtual_clock(DISPLAY);
    }
    let mut app = Timed { app: showcase::app::App::new(), events: 0, in_events: Duration::ZERO, in_frame: Duration::ZERO, worst_event: Duration::ZERO, worst_frame: Duration::ZERO };
    app.init(&mut platform).expect("a window");
    if std::env::var("BENCH_PROFILER").is_ok() {
        let ui = &mut app.app.window().ui.ui;
        let _ = rf_app::tools::with_profiler(ui, |p, ui| p.tool.toggle(ui));
        app.app.window().force = true;
    }
    // the first frames (fonts, pictures, the window's first size)
    run(&mut app, &mut platform, false, 1.0, !real);
    // `BENCH_SIZE=500x400`: another window size (headless)
    if let Some((w, h)) = std::env::var("BENCH_SIZE").ok().and_then(|v| v.split_once('x').and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))) {
        let window = app.app.window().id();
        platform.inject(pf::Event::Resized { window, width: w, height: h, scale: 1.0 });
        run(&mut app, &mut platform, false, 0.5, !real);
    }
    // `BENCH_CLICK=x,y`: a click there first (into an editor: it gets the focus)
    if let Some((x, y)) = std::env::var("BENCH_CLICK").ok().and_then(|v| v.split_once(',').and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?)))) {
        let window = app.app.window().id();
        for pressed in [true, false] {
            platform.inject(pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: pf::Modifiers::default() });
        }
        run(&mut app, &mut platform, false, 0.2, !real);
        let ui = &app.app.window().ui.ui;
        println!("clicked at {x},{y}: focus {:?}, editing {:?}", ui.focused(), ui.editing());
    }
    if std::env::var("BENCH_FILTER").is_ok() {
        filter(&mut app, &mut platform, !real);
    } else if std::env::var("BENCH_DEMOS").is_err() {
        for moving in [false, true, false, true] {
            run(&mut app, &mut platform, moving, seconds, !real);
        }
    } else {
        // every demo, one after the other
        for (i, demo) in showcase::demos::DEMOS.iter().enumerate() {
            let stage = &mut app.app.window().ui;
            stage.show.open(&mut stage.ui, i);
            println!("{}", demo.id);
            for moving in [false, true] {
                run(&mut app, &mut platform, moving, seconds, !real);
            }
        }
    }
    app.exit(&mut platform);
}
