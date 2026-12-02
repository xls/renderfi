//! A node editor in a window: the graph of rf-nodegraph (nodes are real
//! UI, the graph draws the wires) inside normal markup
//! (examples/nodegraph/nodegraph.rfml).
//!
//!   cargo run --release -p nodegraph
//!
//! Drag nodes and ports, drag the background to pan (with Shift: select),
//! the wheel zooms. Close the window to quit. `RF_RENDERER=cpu` forces the
//! CPU renderer; `NODEGRAPH_NODES=5000` shows a large graph.

#[path = "../../../examples/nodegraph/demo.rs"]
mod demo;

// The files of examples/nodegraph, embedded by build.rs (rf-bundle).
include!(concat!(env!("OUT_DIR"), "/assets.rs"));

use renderfi::Ui;
use rf_app::{Renderer, cursor_icon, map_event};
use rf_platform as pf;
use std::time::Duration;
use renderfi::time::Instant;

/// On iOS UIKit starts first and then runs the app's code
/// (`rf_platform::launch`); elsewhere this just calls it.
fn main() {
    pf::launch(app_main);
}

fn app_main() {
    let mut platform = match pf::Platform::new() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cannot open a window: {e}");
            std::process::exit(1);
        }
    };
    let desc = pf::WindowDesc { title: "renderfi Node Graph".into(), width: 1100, height: 700, app_id: "renderfi.nodegraph".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
    let mut window = platform.create_window(&desc).expect("create window");
    // declared after the window, so it is dropped (and its surface freed) first
    let mut renderer = Renderer::new(&window);
    println!("window system: {:?}, renderer: {}", platform.backend(), renderer.name());
    // screen readers (Orca): off until one runs
    let mut access = rf_app::accessibility(&platform, &desc.title);

    let mut ui = Ui::new();
    // examples/nodegraph is in the binary (build.rs); RF_ASSETS_DIR reads it from disk
    rf_app::use_assets(&mut ui, &platform, renderfi::BundleAssets::new(ASSETS));
    let mut graph = demo::load(&mut ui);
    if let Some(n) = rf_util::env::number("NODEGRAPH_NODES") {
        graph = demo::load_sample(&mut ui, graph, n);
    }

    let mut force = true;
    let mut last_cursor = pf::CursorIcon::Default;
    let auto_close = rf_app::auto_close();
    let started = Instant::now();
    let mut frames = 0u32;
    // frames follow the display (no timer while something animates)
    let mut clock = rf_app::FrameClock::new();

    'run: loop {
        // sleep until an event; the display's frame events wake the loop
        // while something animates
        let timeout = [clock.timeout(), auto_close.map(|_| Duration::from_millis(50))].into_iter().flatten().min();
        for event in platform.wait_events(timeout) {
            if clock.event(window.id(), &event) {
                continue;
            }
            match &event {
                pf::Event::CloseRequested { .. } => break 'run,
                pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => force = true,
                pf::Event::Focused { focused, .. } => access.set_window(&desc.title, *focused),
                _ => {}
            }
            let Some(input) = map_event(&event) else { continue };
            let mut actions = ui.input(input);
            // handling an action can make more (a button that changes the view)
            while !actions.is_empty() {
                for a in &actions {
                    demo::handle(&mut ui, graph, a);
                }
                actions = ui.take_actions();
            }
        }
        // what a screen reader asked for (a graph's parts act through the widget)
        let mut actions = access.actions(&mut ui);
        while !actions.is_empty() {
            for a in &actions {
                demo::handle(&mut ui, graph, a);
            }
            actions = ui.take_actions();
        }
        if auto_close.is_some_and(|after| started.elapsed() >= after) {
            break;
        }
        // may the window draw now? (else the display's next frame event
        // wakes the loop)
        if !clock.begin(&mut window, &mut renderer, &mut ui) {
            continue;
        }
        // render only when the picture would change (idle = no work)
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        let drew = ui.needs_render(pw as f32 / scale, ph as f32 / scale) || force;
        rf_app::update_access(&mut access, &window, &ui, drew);
        if !drew {
            clock.end(&mut window, &mut renderer, &ui, false);
            continue;
        }
        force = false;
        let t = Instant::now();
        if let Err(e) = renderer.draw(&mut ui, &mut window, pw, ph, scale) {
            eprintln!("render failed: {e}");
        }
        clock.end(&mut window, &mut renderer, &ui, true);
        force |= renderer.take_skipped();
        frames += 1;
        if rf_util::env::on("RF_VERBOSE") {
            let (st, n) = (ui.stats(), ui.native_stats(graph).unwrap_or_default());
            println!("frame {pw}x{ph} @{scale}: {} widget commands, {} paints, display list {} us, frame total {} us", n.commands, n.paints, st.display_list_micros, t.elapsed().as_micros());
        }
        // text goes to the widget that has the focus
        window.set_ime_allowed(ui.takes_text());
        let cursor = cursor_icon(&ui);
        if cursor != last_cursor {
            window.set_cursor(cursor);
            last_cursor = cursor;
        }
        for w in ui.take_warnings() {
            eprintln!("warning: {w}");
        }
    }
    println!("{frames} frames drawn");
}
