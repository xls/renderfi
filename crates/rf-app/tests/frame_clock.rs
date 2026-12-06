//! The frame clock and the render thread, on the headless backend with its
//! virtual clock: the test says when each display frame happens, nothing
//! sleeps, and every run is the same.

use renderfi::{Surface, Ui};
use rf_app::render_thread::{Backend, FramePacket, RenderThread};
use rf_app::{AppOptions, AppWindow, PresentMode, Renderer};
use rf_platform as pf;
use rf_testkit::Golden;
use std::sync::Arc;
use std::time::Duration;

/// One display frame of the virtual display: 100 Hz.
const FRAME: Duration = Duration::from_millis(10);

const SHEET: &str = "
.bar { width: 100; height: 20; background-color: #ff8800; transition: width 1000ms linear }
.bar.wide { width: 300 }
.card { padding: 6; border-radius: 4; background-color: #26303a }
.card:hover { background-color: #3a5068 }
";

const MARKUP: &str = r##"<box style="width: 100%; height: 100%; flex-direction: column; align-items: flex-start; gap: 8; padding: 10; background-color: #14181c">
  <box id="bar" class="bar"/>
  <box id="card" class="card"><text style="color: #e0e6ec; font-size: 14">Frames follow the display</text></box>
  <box style="flex-direction: row; gap: 4">
    <box style="width: 30; height: 30; background-color: #c03030; border-radius: 15"/>
    <box style="width: 30; height: 30; background-color: #30c060; opacity: 0.6"/>
    <box style="width: 30; height: 30; border-width: 2; border-color: #4080ff"/>
  </box>
</box>"##;

fn ui() -> Ui {
    ui_from(MARKUP)
}

fn ui_from(markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("test", SHEET).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui
}

struct App {
    platform: pf::Platform,
    win: AppWindow,
}

impl App {
    fn open(options: AppOptions, virtual_clock: bool) -> App {
        App::open_ui(options, virtual_clock, ui())
    }

    fn open_ui(options: AppOptions, virtual_clock: bool, ui: Ui) -> App {
        let mut platform = pf::Platform::headless();
        if virtual_clock {
            platform.set_virtual_clock(FRAME);
        }
        let desc = pf::WindowDesc { width: 400, height: 200, ..Default::default() };
        let win = AppWindow::open_with(&mut platform, &desc, ui, None, &options).unwrap();
        let mut app = App { platform, win };
        app.turn();
        app
    }

    /// One turn of an app loop: the events, then a draw. Returns (frame
    /// events seen, drew).
    fn turn(&mut self) -> (usize, bool) {
        let events = self.platform.wait_events(Some(Duration::ZERO));
        let frames = events.iter().filter(|e| matches!(e, pf::Event::Frame { .. })).count();
        for e in &events {
            self.win.event(e);
        }
        (frames, self.win.draw())
    }

    /// The display's next frame, then a turn.
    fn frame(&mut self) -> (usize, bool) {
        self.platform.advance_clock(FRAME);
        self.turn()
    }

    fn bar_width(&self) -> f32 {
        let bar = self.win.ui.find("bar").unwrap();
        self.win.ui.layout(bar).unwrap().rect.width
    }

    fn set_wide(&mut self, on: bool) {
        let bar = self.win.ui.find("bar").unwrap();
        self.win.ui.set(bar, "class", if on { "bar wide" } else { "bar" }).unwrap();
    }

    fn pixels(&self) -> (Vec<u32>, u32, u32) {
        self.win.window.last_frame().expect("a frame was shown")
    }
}

fn options(render_thread: bool) -> AppOptions {
    AppOptions { render_thread, present_mode: Some(PresentMode::LowLatency), max_animation_fps: None }
}

#[test]
fn animations_show_the_time_of_their_display_frame() {
    let mut app = App::open(options(false), true);
    assert!(app.win.window.last_frame().is_some(), "the first frame does not wait");
    // a change while the first frame is on its way: nothing is drawn (or
    // updated) until the display takes the next frame
    app.set_wide(true);
    assert_eq!(app.turn(), (0, false));
    assert_eq!(app.win.timeout(), None, "no timer: the display's frame event wakes the loop");
    // the display's frame: the transition starts at that frame's time
    assert_eq!(app.frame(), (1, true));
    let start = app.win.ui.now();
    assert_eq!(app.bar_width(), 100.0);
    // every frame after it shows the state at its own time on the screen:
    // 10 ms of a 1000 ms transition over 200 px are 2 px, every time
    for k in 1..=20 {
        assert_eq!(app.frame(), (1, true), "frame {k}");
        let (now, width) = (app.win.ui.now(), app.bar_width());
        assert!((now - (start + 0.010 * k as f64)).abs() < 1e-9, "frame {k}: the UI clock is the frame's time ({now})");
        assert!((width - (100.0 + 2.0 * k as f32)).abs() < 1e-3, "frame {k}: {width}");
    }
    assert_eq!(app.win.clock.stats().missed, 0);
    let stats = app.win.clock.stats();
    assert_eq!((stats.interval, stats.frames), (FRAME, 22));
    assert!(matches!(stats.source, Some(pf::FrameSource::Virtual(_))));
}

#[test]
fn missed_frames_give_one_frame_at_the_right_time() {
    let mut app = App::open(options(false), true);
    app.set_wide(true);
    app.frame();
    app.frame();
    let before = app.bar_width();
    // the app (or the display) is stuck for five display frames
    app.platform.advance_clock(FRAME * 5);
    let (frames, drew) = app.turn();
    assert_eq!((frames, drew), (1, true), "one frame event, not five");
    // the animation is where the time is: five frames further, in one step
    assert!((app.bar_width() - before - 10.0).abs() < 1e-3, "{} -> {}", before, app.bar_width());
    assert_eq!(app.win.clock.stats().missed, 4);
    // and then it goes on evenly: no burst to catch up
    let at = app.bar_width();
    assert_eq!(app.frame(), (1, true));
    assert!((app.bar_width() - at - 2.0).abs() < 1e-3);
    assert_eq!(app.turn(), (0, false), "nothing more in the same display frame");
    assert_eq!(app.win.clock.stats().missed, 4);
}

#[test]
fn an_idle_window_gets_no_frame_events() {
    let mut app = App::open(options(false), true);
    app.set_wide(true);
    // run the transition to its end
    let mut frames = 0;
    while app.frame().1 {
        frames += 1;
        assert!(frames < 200, "the transition ends");
    }
    assert!((101..=103).contains(&frames), "one frame per display frame for one second: {frames}");
    assert_eq!(app.bar_width(), 300.0);
    assert!(!app.win.ui.is_animating());
    // nothing animates: no frame events, no timer, nothing drawn, however
    // long the display runs
    let drawn = app.win.clock.stats().frames;
    for _ in 0..500 {
        assert_eq!(app.frame(), (0, false));
        assert_eq!(app.win.timeout(), None);
    }
    assert_eq!(app.win.clock.stats().frames, drawn);
    // input after the pause is drawn at once: no frame is on its way
    app.platform.inject(pf::Event::PointerMoved { window: app.win.id(), x: 20.0, y: 50.0 });
    assert_eq!(app.turn(), (0, true), "the hover shows without waiting for the display");
    assert!(app.win.clock.stats().latency.is_some(), "the frame had an input to count from");
}

/// A window that the user makes larger, step by step, while a frame is on
/// its way to the screen (as during a drag of the window's edge): each new
/// size is drawn in the same turn of the loop, without waiting for the
/// display's next frame, and for every frame shown the picture's size, the
/// window's size and the size the UI was laid out for agree. A frame of
/// the old size shown in a window of the new size is what the window
/// system stretches (the "larger ghost").
fn resize_check(render_thread: bool) {
    // the root has an id here, to read its layout
    let mut app = App::open_ui(options(render_thread), true, ui_from(&MARKUP.replacen("<box ", "<box id=\"root\" ", 1)));
    // an animation runs, so a frame is always on its way
    app.set_wide(true);
    assert!(app.frame().1, "the animation's first frame");
    for (k, (w, h)) in [(420u32, 210u32), (460, 230), (461, 231), (520, 260), (380, 190), (700, 400)].into_iter().enumerate() {
        app.win.window.set_size(w, h);
        let (_, drew) = app.turn();
        assert!(drew, "size {k} ({w}x{h}): drawn in the same turn, not at the next display frame");
        let (pixels, pw, ph) = app.pixels();
        assert_eq!((pw, ph), app.win.window.physical_size(), "size {k}: the frame has the window's size");
        assert_eq!(pixels.len(), (pw * ph) as usize);
        let root = app.win.ui.find("root").expect("the root");
        let laid_out = app.win.ui.layout(root).expect("laid out").rect;
        assert_eq!((laid_out.width, laid_out.height), (w as f32, h as f32), "size {k}: the UI was laid out for the window's size");
        // and the animation goes on at the display's pace afterwards
        assert_eq!(app.frame(), (1, true), "size {k}");
    }
}

#[test]
fn a_resized_window_draws_the_new_size_at_once() {
    resize_check(false);
}

#[test]
fn a_resized_window_draws_the_new_size_at_once_with_a_render_thread() {
    resize_check(true);
}

/// The bug "animations at half the display rate" (seen on macOS): the
/// display ticks on its own, at a steady pace, while the loop sleeps with
/// no timer, and the app's work is a small part of a display frame. Every
/// display frame must give a frame (not every other one), and an idle
/// window must get none.
#[test]
fn a_display_that_ticks_by_itself_gets_a_frame_at_every_tick() {
    let mut app = App::open(options(false), true);
    let ticker = app.platform.display_ticker().expect("the headless display");
    let (tick, ticks) = std::sync::mpsc::channel::<()>();
    let display = std::thread::spawn(move || {
        while ticks.recv().is_ok() {
            std::thread::sleep(Duration::from_millis(1)); // (the loop sleeps by now)
            ticker.tick(FRAME);
        }
    });
    // one turn of a real loop: sleep until an event (no timer while frames run)
    let turn = |app: &mut App| {
        tick.send(()).unwrap();
        let limit = Duration::from_millis(200); // (a tick that serves nothing must not hang the test)
        let events = app.platform.wait_events(Some(app.win.timeout().unwrap_or(limit).min(limit)));
        let frames = events.iter().filter(|e| matches!(e, pf::Event::Frame { .. })).count();
        for e in &events {
            app.win.event(e);
        }
        (frames, app.win.draw())
    };
    app.set_wide(true);
    // the transition starts at once (nothing was on its way to the screen)
    assert_eq!(turn(&mut app), (0, true));
    for k in 0..60 {
        assert_eq!(turn(&mut app), (1, true), "display frame {k}: one frame event, one frame");
    }
    assert_eq!(app.win.clock.stats().missed, 0);
    // to the end of the transition, then idle: no frames, however long
    while turn(&mut app).1 {}
    assert_eq!(app.bar_width(), 300.0);
    for k in 0..5 {
        assert_eq!(turn(&mut app), (0, false), "idle display frame {k}");
    }
    drop(tick);
    display.join().unwrap();
}

/// The steps both ways of drawing go through.
fn steps(app: &mut App, shots: &mut Vec<(Vec<u32>, u32, u32)>) {
    shots.push(app.pixels());
    // hover
    app.platform.inject(pf::Event::PointerMoved { window: app.win.id(), x: 20.0, y: 50.0 });
    app.frame();
    shots.push(app.pixels());
    // a transition, three frames in
    app.set_wide(true);
    for _ in 0..3 {
        app.frame();
        shots.push(app.pixels());
    }
    // a new size
    app.platform.inject(pf::Event::Resized { window: app.win.id(), width: 300, height: 160, scale: 1.0 });
    app.frame();
    shots.push(app.pixels());
    // a scale
    app.platform.inject(pf::Event::Resized { window: app.win.id(), width: 300, height: 160, scale: 1.5 });
    app.frame();
    shots.push(app.pixels());
}

fn surface(frame: &(Vec<u32>, u32, u32)) -> Surface {
    let (pixels, width, height) = frame;
    let mut s = Surface::new(*width, *height);
    let (dst, stride) = s.pixels_mut();
    for (row, src) in pixels.chunks_exact(*width as usize).enumerate() {
        dst[row * stride as usize..][..*width as usize].copy_from_slice(src);
    }
    s
}

#[test]
fn the_render_thread_draws_the_same_pixels() {
    let (mut direct, mut threaded) = (App::open(options(false), true), App::open(options(true), true));
    assert!(matches!(threaded.win.renderer, Renderer::Threaded { .. }));
    assert!(matches!(direct.win.renderer, Renderer::Cpu(..)));
    // (on the headless backend the packets run on the calling thread)
    assert_eq!(threaded.win.renderer.name(), "CPU (fatmap)");
    let (mut a, mut b) = (Vec::new(), Vec::new());
    steps(&mut direct, &mut a);
    steps(&mut threaded, &mut b);
    assert_eq!(a.len(), b.len());
    for (i, (x, y)) in a.iter().zip(&b).enumerate() {
        assert_eq!((x.1, x.2), (y.1, y.2), "step {i}: the size");
        assert!(x.0 == y.0, "step {i}: the pixels differ");
    }
    // the two windows drew the same number of frames, at the same times
    assert_eq!(direct.win.clock.stats().frames, threaded.win.clock.stats().frames);
    assert_eq!(direct.win.ui.now(), threaded.win.ui.now());
    // only the changes were drawn, on both ways
    assert_eq!(direct.win.renderer.damage().map(<[_]>::len), threaded.win.renderer.damage().map(<[_]>::len));

    // the picture itself, as a golden (the tree and a pixel hash)
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let golden = Golden::new(here.join("tests/golden"), here.join("../../out/golden"));
    golden.check("render_thread").text("txt", &threaded.win.ui.dump_tree()).hash(&surface(b.last().unwrap())).finish();
}

#[test]
fn a_real_render_thread_draws_the_same_pixels() {
    let platform = pf::Platform::headless();
    let frame = |thread: &mut RenderThread, ui: &mut Ui, surface: Option<Surface>| {
        ui.set_pixel_scale(1.0);
        let (list, fonts) = ui.prepare_frame(400.0, 200.0);
        let (list, fonts) = (list.clone(), thread.fonts(fonts));
        thread.submit(FramePacket { ops: Vec::new(), list, fonts, width: 400, height: 200, scale: 1.0, clear: 0xFF00_0000, transparent: false, surface });
        assert_eq!(thread.pending(), 1);
        assert!(thread.busy(), "the CPU renderer has one frame at a time");
        let mut done = thread.wait();
        assert_eq!((done.len(), thread.pending()), (1, 0));
        let done = done.pop().unwrap();
        assert!(done.error.is_none());
        (done.surface.unwrap(), done.damage)
    };
    let cpu = || Backend::Cpu(Box::new(rf_render::FatmapRenderer::new(1)));
    let mut inline = RenderThread::start(cpu(), "cpu".into(), platform.waker(), true);
    let mut real = RenderThread::start(cpu(), "cpu".into(), platform.waker(), false);
    assert!(real.is_threaded() && !inline.is_threaded());
    let (mut ui_a, mut ui_b) = (ui(), ui());
    let (first_a, _) = frame(&mut inline, &mut ui_a, None);
    let (first_b, _) = frame(&mut real, &mut ui_b, None);
    assert_eq!(first_a.hash(), first_b.hash());
    // and the direct way gives that picture too
    assert_eq!(ui().render(400, 200, 1.0).hash(), first_a.hash());
    // a change: the surface travels with the packet, only the change is drawn
    for ui in [&mut ui_a, &mut ui_b] {
        let bar = ui.find("bar").unwrap();
        ui.set(bar, "background-color", "#00ff00").unwrap();
    }
    let (next_a, damage_a) = frame(&mut inline, &mut ui_a, Some(first_a));
    let (next_b, damage_b) = frame(&mut real, &mut ui_b, Some(first_b));
    assert_eq!(next_a.hash(), next_b.hash());
    assert_eq!(damage_a, damage_b);
    assert!(damage_a.iter().all(|r| r.height() <= 40), "only the bar was drawn again: {damage_a:?}");
    // the fonts are cloned once and shared while they do not change
    let fonts = ui_b.fonts().clone();
    assert!(Arc::ptr_eq(&real.fonts(&fonts), &real.fonts(&fonts)));
    drop(real); // joins the thread
}

#[test]
fn without_a_virtual_clock_headless_windows_are_not_paced() {
    // (tests that do not care about frames: every draw happens at once)
    let mut app = App::open(options(false), false);
    app.set_wide(true);
    assert_eq!(app.turn(), (0, true));
    assert!(app.win.ui.is_animating());
    // a timer stands in for the display
    assert!(app.win.timeout().is_some_and(|t| t <= Duration::from_millis(17)));
    assert_eq!(app.turn(), (0, true), "and a draw is never refused");
}

#[test]
fn the_profiler_gets_the_frames_and_their_numbers() {
    rf_trace::set_enabled(true);
    let mut collector = rf_trace::Collector::new(60.0);
    collector.skip();
    let mut app = App::open(options(false), true);
    app.set_wide(true);
    for _ in 0..10 {
        app.frame();
    }
    app.platform.advance_clock(FRAME * 3); // two display frames are missed
    app.turn();
    collector.collect();
    let c = collector.capture();
    // (other tests of this file record too: this test's lane is one of them)
    let lanes: Vec<_> = c.threads.iter().filter(|t| t.name == "frame clock").collect();
    assert!(!lanes.is_empty(), "the lane of the frame clock");
    assert!(lanes.iter().all(|l| l.kind == rf_trace::LaneKind::Tool), "not the app's work");
    let names: Vec<&str> = lanes.iter().flat_map(|l| l.rows[0].iter()).map(|z| c.name(z.name)).collect();
    assert!(names.iter().filter(|n| **n == "frame").count() >= 11, "{names:?}");
    assert!(names.contains(&"to screen"));
    for counter in ["frame interval ms", "frame work ms", "frame slack ms", "frames missed (total)"] {
        assert!(c.counters.iter().any(|t| c.name(t.name) == counter && !t.samples.is_empty()), "the counter {counter}");
    }
    assert!(c.events.iter().any(|e| c.name(e.name) == "frames missed" && e.value == 2.0), "the missed frames are an event");
}

/// A frame rate cap (`AppOptions::max_animation_fps`, `RF_MAX_FPS`): the
/// frames that only an animation asks for wait for the cap's time; a
/// frame after input does not.
#[test]
fn a_frame_rate_cap_holds_the_frames_of_an_animation_but_not_input() {
    // (no virtual clock: the cap is in the clock's time, which the test
    // holds and moves on. 5 frames a second.)
    let mut app = App::open(AppOptions { max_animation_fps: Some(5), ..options(false) }, false);
    let start = renderfi::time::Instant::now();
    app.win.clock.set_time(Some(start));
    assert_eq!(app.win.clock.max_fps(), Some(5));
    app.set_wide(true);
    assert_eq!(app.turn(), (0, true), "the first frame of the animation is drawn at once");
    assert!(app.win.ui.is_animating());
    // the next one waits: a timer wakes the loop when it may start
    assert_eq!(app.turn(), (0, false));
    let wait = app.win.timeout().expect("a timer for the next frame");
    assert!(wait <= Duration::from_millis(200), "{wait:?}");
    // input does not wait for the cap
    let window = app.win.id();
    app.win.event(&pf::Event::PointerMoved { window, x: 20.0, y: 20.0 });
    assert_eq!(app.turn(), (0, true), "a frame after input starts at once");
    assert_eq!(app.turn(), (0, false), "and the animation waits again");
    // not before its time, however long the turns take
    app.win.clock.set_time(Some(start + Duration::from_millis(150)));
    assert_eq!(app.turn(), (0, false));
    // when the time has come the animation goes on
    app.win.clock.set_time(Some(start + Duration::from_millis(210)));
    assert_eq!(app.turn(), (0, true));
    assert_eq!(app.win.clock.stats().missed, 0, "frames left out by the cap are not missed frames");
    // without a cap every turn draws again
    app.win.set_max_animation_fps(None);
    assert_eq!(app.turn(), (0, true));
    assert_eq!(app.turn(), (0, true));
}
