//! The app runner: one loop for native windows and for the web.
//!
//! A native app can own its loop: wait for events, handle them, draw, and
//! again. A browser never lets a program wait, so an app for the web cannot
//! have such a loop: the page calls the program when something happens.
//! [`run`] hides the difference. The app gives the parts of one turn of the
//! loop ([`App`]); `run` puts them together:
//!
//! ```text
//! init
//! each turn:  wait for events -> begin -> event (for each) -> frame
//! exit
//! ```
//!
//! - Native: `run` is the loop and returns when the app ends.
//! - Web: `run` starts the app, gives the turn to the web backend as its
//!   driver (`rf_platform::web::set_driver`) and **returns at once**. The
//!   page then runs a turn after every DOM event, on every animation frame
//!   the frame clock asked for, and when a waker or [`App::timeout`] fires.
//!   So code after `run` in `main` runs before the first frame: what must
//!   happen at the end belongs in [`App::exit`].
//!
//! The C API has the same shape: `rfRun` takes the frame function and
//! calls it once per turn.

use rf_platform as pf;
use std::time::Duration;

/// What the loop does after a call into the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    /// Go on.
    Continue,
    /// End the app: [`App::exit`] is called and the loop stops.
    Exit,
}

/// An app as the parts of one turn of its loop. See the module text.
pub trait App {
    /// Once, before the first turn: open the windows.
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error>;

    /// First in every turn, with the events the window system gave (often
    /// none). Returns the events the app handles in this turn: the app may
    /// take events away or add its own. (The add-ins of the app's UIs,
    /// such as the developer tools, need nothing here: the loop and
    /// [`crate::AppWindow`] give them their events.)
    fn begin(&mut self, _platform: &mut pf::Platform, events: Vec<pf::Event>) -> Vec<pf::Event> {
        events
    }

    /// One event of the turn.
    fn event(&mut self, platform: &mut pf::Platform, event: pf::Event) -> Flow;

    /// Last in every turn, after its events: update and draw. A turn can
    /// come with no event and no reason to draw; an app with an
    /// [`crate::AppWindow`] calls its `draw`, which only draws when the
    /// frame clock and the UI say so.
    fn frame(&mut self, platform: &mut pf::Platform) -> Flow;

    /// How long the loop may sleep before the next turn when no event
    /// comes (`AppWindow::timeout`). `None`: until an event.
    fn timeout(&self) -> Option<Duration> {
        None
    }

    /// Once, when the app ends.
    fn exit(&mut self, _platform: &mut pf::Platform) {}
}

/// One turn of the loop. `wait`: how long to wait for events at most.
/// [`run`] calls it. A test or a bench with a loop of its own (a headless
/// platform with injected events) calls it too, so it runs what the real
/// loop runs.
pub fn turn(app: &mut impl App, platform: &mut pf::Platform, wait: Option<Duration>) -> Flow {
    let events = platform.wait_events(wait);
    for event in app.begin(platform, events) {
        // events of the add-ins' own windows are theirs (`crate::add_in`)
        if crate::add_in::claim(None, &event) {
            continue;
        }
        // (a zone per event: the profiler counts it as input time)
        rf_trace::zone!("loop.event");
        if app.event(platform, event) == Flow::Exit {
            return Flow::Exit;
        }
    }
    app.frame(platform)
}

/// Run `app` on the window system of this machine (`Platform::new`). See
/// the module text: native, this returns when the app ends; on the web it
/// returns at once and the page drives the app.
///
/// On iOS `run` starts UIKit first (`rf_platform::launch`) and never
/// returns: the process ends with the app.
pub fn run(app: impl App + 'static) -> Result<(), pf::Error> {
    pf::launch(move || run_on(pf::Platform::new()?, app))
}

/// [`run`] on a platform the caller made (a headless one in tests).
#[cfg(not(target_arch = "wasm32"))]
pub fn run_on(mut platform: pf::Platform, mut app: impl App + 'static) -> Result<(), pf::Error> {
    app.init(&mut platform)?;
    loop {
        let wait = app.timeout();
        if turn(&mut app, &mut platform, wait) == Flow::Exit {
            break;
        }
    }
    app.exit(&mut platform);
    Ok(())
}

/// [`run`] on a platform the caller made.
#[cfg(target_arch = "wasm32")]
pub fn run_on(mut platform: pf::Platform, mut app: impl App + 'static) -> Result<(), pf::Error> {
    app.init(&mut platform)?;
    // the app and the platform live in the driver from here on
    let mut running = Some((platform, app));
    pf::web::set_driver(Some(Box::new(move || {
        let Some((platform, app)) = &mut running else { return };
        match turn(app, platform, Some(Duration::ZERO)) {
            Flow::Continue => pf::web::set_timeout(app.timeout()),
            Flow::Exit => {
                app.exit(platform);
                pf::web::set_timeout(None);
                running = None;
            }
        }
    })));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Counts the calls and ends after three frames.
    #[derive(Default)]
    struct Probe {
        log: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
        window: Option<pf::Window>,
        frames: u32,
    }

    impl App for Probe {
        fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
            self.window = Some(platform.create_window(&pf::WindowDesc::default())?);
            self.log.borrow_mut().push("init".into());
            Ok(())
        }
        fn begin(&mut self, _platform: &mut pf::Platform, mut events: Vec<pf::Event>) -> Vec<pf::Event> {
            // a tool takes the redraw request away
            events.retain(|e| !matches!(e, pf::Event::RedrawRequested { .. }));
            events
        }
        fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
            self.log.borrow_mut().push(match event {
                pf::Event::Resized { .. } => "resized".into(),
                other => format!("{other:?}"),
            });
            Flow::Continue
        }
        fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
            self.frames += 1;
            self.log.borrow_mut().push(format!("frame {}", self.frames));
            if self.frames == 3 { Flow::Exit } else { Flow::Continue }
        }
        fn timeout(&self) -> Option<Duration> {
            Some(Duration::ZERO)
        }
        fn exit(&mut self, _platform: &mut pf::Platform) {
            self.log.borrow_mut().push("exit".into());
        }
    }

    #[test]
    fn the_loop_calls_the_parts_in_order() {
        let app = Probe::default();
        let log = app.log.clone();
        run_on(pf::Platform::headless(), app).unwrap();
        assert_eq!(*log.borrow(), ["init", "resized", "frame 1", "frame 2", "frame 3", "exit"]);
    }

    #[test]
    fn an_event_can_end_the_app() {
        struct Quit(Option<pf::Window>, bool);
        impl App for Quit {
            fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
                self.0 = Some(platform.create_window(&pf::WindowDesc::default())?);
                Ok(())
            }
            fn event(&mut self, _platform: &mut pf::Platform, _event: pf::Event) -> Flow {
                Flow::Exit
            }
            fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
                self.1 = true;
                Flow::Continue
            }
        }
        // the first event ends the loop before a frame
        run_on(pf::Platform::headless(), Quit(None, false)).unwrap();
    }
}
