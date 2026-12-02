//! The window loop both small builds share: a window, the renderer of
//! rf-app (GPU, else CPU), events to the UI, a frame when the picture
//! changed. `RF_AUTOCLOSE_MS` ends it.

use renderfi::{Action, Input, Ui};
use rf_platform as pf;
use renderfi::time::Instant;

/// Run `ui` in a window. `input` gives one event to the UI (or to widgets
/// around it) and returns the app's actions; `after` runs after each
/// update (widgets place their popups there) and says if it changed
/// something. `action` handles the app's actions.
pub fn run(title: &str, mut ui: Ui, mut input: impl FnMut(&mut Ui, Input) -> Vec<Action>, mut after: impl FnMut(&mut Ui) -> bool, mut action: impl FnMut(&mut Ui, &Action)) {
    let mut platform = pf::Platform::new().expect("window system");
    let desc = pf::WindowDesc { title: title.into(), width: 520, height: 360, fullscreen: cfg!(target_os = "android"), ..Default::default() };
    let mut window = platform.create_window(&desc).expect("window");
    let mut renderer = rf_app::Renderer::new(&window);
    let close_at = rf_app::auto_close().map(|d| Instant::now() + d);
    let mut force = true;
    loop {
        let timeout = [rf_app::auto_close().map(|_| std::time::Duration::from_millis(50)), ui.next_frame_in().map(std::time::Duration::from_secs_f64)].into_iter().flatten().min();
        for event in platform.wait_events(timeout) {
            match &event {
                pf::Event::CloseRequested { .. } => return,
                pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => force = true,
                _ => {}
            }
            if let Some(i) = rf_app::map_event(&event) {
                for a in input(&mut ui, i) {
                    action(&mut ui, &a);
                }
            }
        }
        if close_at.is_some_and(|t| Instant::now() >= t) {
            return;
        }
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        let mut changed = ui.needs_render(pw as f32 / scale, ph as f32 / scale);
        changed |= after(&mut ui);
        if changed || force {
            force = false;
            if let Err(e) = renderer.draw(&mut ui, &mut window, pw, ph, scale) {
                eprintln!("{title}: render failed: {e}");
            }
        }
    }
}
