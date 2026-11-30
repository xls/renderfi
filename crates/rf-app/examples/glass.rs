//! A transparent window with a material of the OS behind it, and a glass
//! panel over the app's own content.
//!
//!   cargo run --release -p rf-app --example glass             # blur
//!   cargo run --release -p rf-app --example glass -- mica     # Windows 11
//!   cargo run --release -p rf-app --example glass -- acrylic  # Windows 11
//!   cargo run --release -p rf-app --example glass -- vibrancy # macOS
//!   cargo run --release -p rf-app --example glass -- clear    # no material: the desktop as it is
//!   cargo run --release -p rf-app --example glass -- opaque   # a window that is not transparent
//!
//! What to look for:
//! - with a material, the desktop behind the window shows through the
//!   window's background, blurred and tinted by the OS;
//! - with `clear`, the desktop shows through as it is;
//! - where the OS has no material (it prints "shows: none"), the window
//!   keeps its plain dark background;
//! - in every case the panel in the middle blurs the coloured boxes behind
//!   it: that is `backdrop-filter`, done by the app, over its own content.
//!
//! `RF_AUTOCLOSE_MS` closes the window after that time (for checks).

use renderfi::Ui;
use rf_app::AppWindow;
use rf_platform as pf;
use std::time::Duration;
use renderfi::time::Instant;

const CSS: &str = r#"
box { flex-direction: column }
:root { width: 100%; height: 100%; padding: 28; gap: 14; color: #ffffff; font-size: 14; background-color: #1b2230 }
/* the OS draws a material behind the window: let it through */
@media (window-material: any) { :root { background-color: #1b223055 } }
:root.clear { background-color: #1b223040 }
.title { font-size: 22; font-weight: bold }
.muted { color: #ffffffb0 }
.stage { flex-grow: 1; flex-direction: row; gap: 14; align-items: center; justify-content: center }
.dot { width: 120; height: 120; border-radius: 60 }
.glass { position: absolute; left: 90; top: 150; width: 380; height: 110; padding: 18; gap: 6; border-radius: 18;
         border-width: 1; border-color: #ffffff60; background-color: #ffffff24; backdrop-filter: blur(14px) saturate(1.6) }
"#;

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_else(|| "blur".into());
    let (transparent, material, class) = match arg.as_str() {
        "opaque" => (false, pf::Material::None, ""),
        "clear" => (true, pf::Material::None, "clear"),
        name => match pf::Material::parse(name) {
            Some(m) => (true, m, ""),
            None => {
                eprintln!("'{name}' is not blur, mica, acrylic, vibrancy, clear or opaque");
                std::process::exit(2);
            }
        },
    };
    let mut platform = match pf::Platform::new() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cannot open a window: {e}");
            std::process::exit(1);
        }
    };
    let mut ui = Ui::new();
    ui.set_stylesheet("app", CSS).expect("css");
    // the root asks for the material: the app's loop gives the wish to the window
    let markup = format!(
        r##"<box class="{class}" style="window-material: {wish}">
            <text class="title">Glass</text>
            <text id="state" class="muted">...</text>
            <box class="stage">
                <box class="dot" style="background-color: #ff5a5f"/>
                <box class="dot" style="background-color: #ffc145"/>
                <box class="dot" style="background-color: #3ddc97"/>
                <box class="dot" style="background-color: #4a8cff"/>
            </box>
            <box class="glass">
                <text class="title">backdrop-filter</text>
                <text class="muted">This panel blurs what the app drew behind it.</text>
            </box>
        </box>"##,
        wish = material.name()
    );
    let root = ui.load_markup(&markup).expect("markup");
    ui.set_root(root).expect("root");
    let desc = pf::WindowDesc { title: "renderfi glass".into(), width: 560, height: 380, transparent, material, ..Default::default() };
    let mut window = match AppWindow::open(&mut platform, &desc, ui, None) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("cannot open the window: {e}");
            std::process::exit(1);
        }
    };
    let auto_close = rf_app::auto_close();
    let started = Instant::now();
    let mut said = None;
    loop {
        let timeout = [window.timeout(), auto_close.map(|_| Duration::from_millis(50))].into_iter().flatten().min();
        for event in platform.wait_events(timeout) {
            if matches!(event, pf::Event::CloseRequested { .. }) {
                return;
            }
            window.event(&event);
        }
        if auto_close.is_some_and(|d| started.elapsed() >= d) {
            return;
        }
        window.draw();
        // say what the window system gave, once it is known
        let state = (window.window.is_transparent(), window.window.material());
        if said != Some(state) {
            said = Some(state);
            let line = format!("asked: {arg}; transparent: {}; shows: {}", state.0, state.1.name());
            println!("window system: {:?}, renderer: {}, {line}", platform.backend(), window.renderer.name());
            if let Some(node) = window.ui.find("state") {
                let _ = window.ui.set(node, "text", line.as_str());
            }
        }
    }
}
