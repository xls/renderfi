//! The shared part of the Slint bench apps: the BENCH_* environment,
//! the three modes, first-frame timing, frame intervals, the RFBENCH
//! output and the data hash (see ../SCENARIOS.md).

use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use slint::{ComponentHandle, RenderingState, Timer};

/// The data hash from SCENARIOS.md.
pub fn hash(i: u32) -> u32 {
    i.wrapping_mul(2654435761)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Start,
    Idle,
    Script,
}

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub mode: Mode,
    pub frames: usize,
    pub idle_s: f64,
}

impl Config {
    /// Read the BENCH_* variables. `default_frames` is the scenario's default.
    pub fn from_env(default_frames: usize) -> Self {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        let mode = match var("BENCH_MODE").as_deref() {
            Some("start") => Mode::Start,
            Some("idle") => Mode::Idle,
            _ => Mode::Script,
        };
        let frames = var("BENCH_FRAMES").and_then(|v| v.parse().ok()).unwrap_or(default_frames);
        let idle_s = var("BENCH_IDLE_S").and_then(|v| v.parse().ok()).unwrap_or(15.0);
        Config { mode, frames: frames.max(1), idle_s }
    }
}

/// Pick the winit backend with the Skia renderer (its GPU path), unless the
/// user set SLINT_BACKEND. Call before any component is made.
pub fn init() {
    if std::env::var_os("SLINT_BACKEND").is_some() {
        return;
    }
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("skia-opengl".into())
        .select()
        .expect("cannot select the winit backend with the skia-opengl renderer");
}

fn epoch_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0)
}

fn emit(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "RFBENCH {line}");
    let _ = out.flush();
}

struct State {
    first_done: bool,
    running: bool,
    k: usize,
    times: Vec<Instant>,
}

/// Show `app` and run the event loop in the mode from the environment.
/// In script mode `step(k)` is called for k = 0..frames, one per rendered
/// frame; it must change the state the way the app's own code would.
pub fn run<C: ComponentHandle + 'static>(app: &C, default_frames: usize, step: impl FnMut(usize) + 'static) {
    let cfg = Config::from_env(default_frames);
    let step = Rc::new(RefCell::new(step));
    let state = Rc::new(RefCell::new(State {
        first_done: false,
        running: false,
        k: 0,
        times: Vec::with_capacity(cfg.frames),
    }));
    let weak = app.as_weak();
    let debug = std::env::var_os("BENCH_DEBUG").is_some();
    let result = app.window().set_rendering_notifier(move |rs, _api| {
        if debug {
            eprintln!("notifier {rs:?}");
        }
        if !matches!(rs, RenderingState::AfterRendering) {
            return;
        }
        let mut st = state.borrow_mut();
        if !st.first_done {
            st.first_done = true;
            emit(&format!("first_frame {:.3}", epoch_ms()));
            match cfg.mode {
                Mode::Start => {
                    let _ = slint::quit_event_loop();
                }
                Mode::Idle => {
                    Timer::single_shot(Duration::from_secs_f64(cfg.idle_s), || {
                        let _ = slint::quit_event_loop();
                    });
                }
                Mode::Script => {
                    let (state, step, weak) = (state.clone(), step.clone(), weak.clone());
                    Timer::single_shot(Duration::from_millis(500), move || {
                        state.borrow_mut().running = true;
                        (step.borrow_mut())(0);
                        if let Some(app) = weak.upgrade() {
                            app.window().request_redraw();
                        }
                    });
                }
            }
            return;
        }
        if !st.running {
            return;
        }
        st.times.push(Instant::now());
        st.k += 1;
        if st.k < cfg.frames {
            let k = st.k;
            drop(st);
            (step.borrow_mut())(k);
            if let Some(app) = weak.upgrade() {
                app.window().request_redraw();
            }
        } else {
            st.running = false;
            let ms: Vec<String> = st
                .times
                .windows(2)
                .map(|w| format!("{:.3}", (w[1] - w[0]).as_secs_f64() * 1000.0))
                .collect();
            emit(&format!("frames {} {}", ms.len(), ms.join(" ")));
            emit("done");
            let _ = slint::quit_event_loop();
        }
    });
    if let Err(e) = result {
        eprintln!("cannot set the rendering notifier: {e:?}");
        std::process::exit(1);
    }
    app.run().expect("event loop failed");
}
