//! Measures the time from an input event to the frame that shows it, in a
//! real window, for the frame loop that is set in the environment.
//!
//! It opens a window for a few seconds (it closes by itself), sends itself
//! pointer moves at uneven times, and lets each move change the picture.
//! For every move it takes the time from the event to the display's own
//! report of the frame that showed it (`Event::Presented`: Wayland with
//! presentation-time) and, on every window system, to the predicted time
//! of that frame.
//!
//! Run (one line per run; add the variables to compare):
//!
//! ```sh
//! cargo run --release -p rf-app --example latency_bench            # the frame clock
//! RF_FRAME_CLOCK=off RF_PRESENT_MODE=vsync cargo run ...           # the loop before it
//! RF_RENDER_THREAD=1 cargo run ...                                 # with the render thread
//! RF_RENDERER=cpu cargo run ...                                    # the CPU renderer
//! RF_LATENCY_SCENE=idle cargo run ...                              # no animation between the moves
//! RF_LATENCY_SCENE=heavy cargo run ...                             # a frame that costs some milliseconds
//! ```
//!
//! `RF_LATENCY_MS` sets how long it runs (3000).

use renderfi::Ui;
use rf_app::{AppOptions, AppWindow};
use rf_platform as pf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const SHEET: &str = "
@keyframes pulse { from { opacity: 0.3 } to { opacity: 1 } }
.pulse { animation: pulse 1s infinite }
";

fn main() {
    let scene = std::env::var("RF_LATENCY_SCENE").unwrap_or_else(|_| "anim".into());
    let run_for = Duration::from_millis(std::env::var("RF_LATENCY_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(3000));
    let mut platform = pf::Platform::new().expect("a window system");
    let desc = pf::WindowDesc { title: "renderfi latency".into(), width: 640, height: 400, ..Default::default() };

    let mut ui = Ui::new();
    ui.set_stylesheet("bench", SHEET).unwrap();
    // "heavy": many boxes with text, so a frame has real work
    let cells = if scene == "heavy" { 1500 } else { 0 };
    let mut markup = String::from(r##"<box style="width: 100%; height: 100%; background-color: #202020; flex-direction: row; flex-wrap: wrap">"##);
    markup.push_str(r##"<box id="dot" style="width: 40; height: 40; background-color: #ff8800"/>"##);
    let class = if scene == "idle" { "" } else { "pulse" };
    markup.push_str(&format!(r##"<box class="{class}" style="width: 40; height: 40; background-color: #00a0ff"/>"##));
    for i in 0..cells {
        markup.push_str(&format!(r##"<box id="c{i}" style="width: 30; height: 14; background-color: #303840"><text style="font-size: 9; color: #c0c0c0">{i}</text></box>"##));
    }
    markup.push_str("</box>");
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    let dot = ui.find("dot").unwrap();
    let cell_ids: Vec<_> = (0..cells).filter_map(|i| ui.find(&format!("c{i}"))).collect();

    let options = AppOptions::default();
    let mut app = AppWindow::open_with(&mut platform, &desc, ui, None, &options).expect("a window");
    let renderer = app.renderer.name();
    let id = app.id();

    // a thread wakes the loop at uneven times: each wake is one "input"
    let stop = Arc::new(AtomicBool::new(false));
    let waker = platform.waker();
    // (the time of the "input" is taken where it happens, not where the
    // loop gets to it: time spent blocked in a present counts)
    let wants = Arc::new(std::sync::Mutex::new(None::<Instant>));
    let pacer = {
        let (stop, wants) = (stop.clone(), wants.clone());
        std::thread::spawn(move || {
            let mut seed = 0x2545_F491_4F6C_DD1Du64;
            while !stop.load(Ordering::Relaxed) {
                // 23 to 60 ms: no fixed phase to a 60, 120 or 144 Hz display
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                std::thread::sleep(Duration::from_micros(23_000 + seed % 37_000));
                wants.lock().unwrap().get_or_insert_with(Instant::now);
                waker.wake();
            }
        })
    };

    let started = Instant::now();
    let (mut shown, mut predicted, mut errors) = (Vec::new(), Vec::new(), Vec::new());
    let mut seen = app.clock.stats();
    let mut step = 0u32;
    let mut frames = 0u64;
    'run: loop {
        for event in platform.wait_events(app.timeout().or(Some(Duration::from_millis(100)))) {
            if matches!(event, pf::Event::CloseRequested { .. }) {
                break 'run;
            }
            app.event(&event);
        }
        let input = wants.lock().unwrap().take();
        if let Some(at) = input.filter(|_| started.elapsed() > Duration::from_millis(500)) {
            // the input: it goes through the window like a real pointer move
            step += 1;
            app.clock.note_input(at);
            app.event(&pf::Event::PointerMoved { window: id, x: 10.0 + (step % 300) as f32, y: 100.0 });
            let ui = &mut app.ui;
            ui.set(dot, "background-color", format!("#{:06x}", 0xff8800u32 ^ (step.wrapping_mul(2654435761) & 0xffff)).as_str()).unwrap();
            for (i, c) in cell_ids.iter().enumerate().filter(|(i, _)| (*i as u32 + step).is_multiple_of(3)) {
                ui.set(*c, "background-color", format!("#{:06x}", 0x303840u32 + ((i as u32 * 7 + step) & 0x3f)).as_str()).unwrap();
            }
        }
        if app.draw() {
            frames += 1;
        }
        let stats = app.clock.stats();
        // each new number is one measured input
        if stats.latency != seen.latency
            && let Some(l) = stats.latency
        {
            predicted.push(l);
        }
        if stats.latency_shown != seen.latency_shown
            && let Some(l) = stats.latency_shown
        {
            shown.push(l);
        }
        if stats.present_error != seen.present_error
            && let Some(e) = stats.present_error
        {
            errors.push(e * 1e3);
        }
        seen = stats;
        if started.elapsed() > run_for {
            break;
        }
    }
    stop.store(true, Ordering::Relaxed);
    let _ = pacer.join();

    let stats = app.clock.stats();
    let clock = match std::env::var("RF_FRAME_CLOCK").ok().as_deref() {
        Some("off") => "off (8 ms timer)".to_string(),
        _ => format!("{:?}", stats.source.unwrap_or(pf::FrameSource::Unpaced)),
    };
    println!(
        "latency: {:?}, {renderer}, clock {clock}, present {:?}, scene {scene}: {frames} frames in {:.1} s at {:.1} Hz, missed {}",
        platform.backend(),
        options.present_mode(),
        started.elapsed().as_secs_f64(),
        1.0 / stats.interval.as_secs_f64().max(1e-9),
        stats.missed
    );
    report("  input to screen (the display's report)", shown);
    report("  input to predicted frame time", predicted);
    if !errors.is_empty() {
        // how well the frame clock knows when a frame will be on the screen
        errors.sort_by(|a, b| a.abs().total_cmp(&b.abs()));
        let late = errors.iter().filter(|e| e.abs() > 1.0).count();
        println!(
            "  shown minus predicted: n {}  median {:.2} ms  p95 {:.2} ms  off by more than 1 ms: {late}",
            errors.len(),
            errors[errors.len() / 2].abs(),
            errors[(errors.len() - 1) * 95 / 100].abs()
        );
    }
}

fn report(what: &str, mut all: Vec<Duration>) {
    if all.is_empty() {
        println!("{what}: no numbers (the window system does not report)");
        return;
    }
    all.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    let at = |q: f64| ms(all[((all.len() - 1) as f64 * q).round() as usize]);
    let mean = all.iter().map(|d| ms(*d)).sum::<f64>() / all.len() as f64;
    println!("{what}: n {}  median {:.1} ms  mean {mean:.1} ms  p95 {:.1} ms  max {:.1} ms", all.len(), at(0.5), at(0.95), at(1.0));
}
