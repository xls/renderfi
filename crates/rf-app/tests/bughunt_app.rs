//! Bug hunt: the frame clock and the render thread, headless (no window on
//! the desktop: the headless platform and the CPU renderer).

use renderfi::Ui;
use rf_app::FrameClock;
use rf_app::render_thread::{Backend, FramePacket, RenderThread};
use rf_platform as pf;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

/// BUG: `FrameClock::ui_timeout` gives the UI's wait to
/// `Duration::from_secs_f64`, which panics for infinity (and for more than
/// about 1.8e19 seconds). The wait is `Ui::next_frame_in`, and that comes
/// from a native widget's timer among others: `WidgetCx::request_tick_at`
/// takes any `f64`, so a widget that asks for a tick "never"
/// (`f64::INFINITY`, or a far time like 1e30) ends the app's loop with a
/// panic in `AppWindow::timeout`.
#[test]
#[ignore = "bug: an infinite UI wait panics in FrameClock::ui_timeout"]
fn a_very_long_ui_wait_is_a_long_timeout_not_a_panic() {
    let clock = FrameClock::unpaced();
    for wait in [f64::INFINITY, 1.0e30, f64::MAX] {
        let r = catch_unwind(AssertUnwindSafe(|| clock.ui_timeout(Some(wait))));
        assert!(r.is_ok(), "ui_timeout(Some({wait})) panicked");
    }
}

/// The other odd waits are fine (the control).
#[test]
fn odd_ui_waits_do_not_panic() {
    let clock = FrameClock::unpaced();
    assert_eq!(clock.ui_timeout(None), None);
    assert_eq!(clock.ui_timeout(Some(f64::NAN)), Some(Duration::ZERO));
    assert_eq!(clock.ui_timeout(Some(-5.0)), Some(Duration::ZERO));
    assert_eq!(clock.ui_timeout(Some(f64::NEG_INFINITY)), Some(Duration::ZERO));
    assert!(clock.ui_timeout(Some(1.0e9)).is_some());
}

/// BUG: when the render thread ends with a panic (a bug in a renderer, or
/// in an app's target renderer or `call` closure that runs there), the UI
/// thread never hears of it. `submit` sends into the closed channel and
/// counts the frame as pending; `poll` reads "nothing yet" for ever. So
/// `busy()` stays true, `FrameClock::begin` gives false for ever, and the
/// window is frozen while the event loop keeps running: no picture, no
/// error, no exit.
#[test]
#[ignore = "bug: a render thread that panicked leaves the window frozen for ever"]
fn a_dead_render_thread_is_noticed() {
    let platform = pf::Platform::headless();
    let backend = Backend::Cpu(Box::new(rf_render::FatmapRenderer::new(1)));
    let mut thread = RenderThread::start(backend, "cpu".into(), platform.waker(), false);
    assert!(thread.is_threaded());
    // the render thread panics (here: in a call that runs on it)
    let answer: Option<()> = thread.call(|_| panic!("a bug on the render thread (this panic is wanted)"));
    assert!(answer.is_none());
    // the app goes on: the next frame
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box style="width: 100%; height: 100%; background-color: #204060"/>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.set_pixel_scale(1.0);
    let (list, fonts) = ui.prepare_frame(64.0, 64.0);
    let (list, fonts) = (list.clone(), thread.fonts(fonts));
    thread.submit(FramePacket { ops: Vec::new(), list, fonts, width: 64, height: 64, scale: 1.0, clear: 0xFF00_0000, transparent: false, surface: None });
    // give it time: nothing ever comes back
    let mut done = false;
    for _ in 0..50 {
        if thread.poll().is_some() {
            done = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(done || !thread.busy(), "the render thread is dead, but the renderer says busy for ever (pending {}): no frame can start any more", thread.pending());
}
