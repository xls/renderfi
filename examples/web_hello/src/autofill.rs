//! A probe for autofill on the web: a sign-in form. The web backend gives
//! the page a hidden `<form>` with an `<input>` per field while a field of
//! the form is edited (crates/rf-platform/src/backend/web/mod.rs). The
//! browser test `web/tests/autofill.mjs` types into those inputs, fills
//! them in as a browser does and reads what the app's fields have from the
//! lines this probe writes (the browser's console on the web, stdout
//! natively):
//!
//! - `rect <id> <x> <y> <width> <height>`: where a field is drawn (CSS
//!   pixels in the canvas), once after the first frame;
//! - `state user=<text> pass=<text> note=<text> autofilled=<ids> editing=<id>`:
//!   after every change;
//! - `cancelled`: Escape; the form ends without "save"
//!   (`Ui::finish_autofill(false)`), until a field is edited again;
//! - `submitted`: the form was sent (Enter in a field). The probe then
//!   takes the form away, so the form ends with "save".
//!
//!   RF_WEB_NAME=web-autofill scripts/build_web.sh web-hello web-autofill
//!   cargo run -p web-hello --bin web-autofill      # the same in a native window

use renderfi::{NodeId, Ui, Value};
use rf_app::{AppWindow, Flow};
use rf_platform as pf;

const MARKUP: &str = r##"
<box style="flex-direction: column; gap: 8; padding: 20; width: 100%; height: 100%; background-color: #1d1f23; color: #d8dbe0">
  <style>
    input { width: 260; height: 28; padding: 4 8; border-width: 1; border-color: #4a4d55; border-radius: 4; background-color: #24262b }
    input:autofill { background-color: #2f3d55 }
  </style>
  <text>Sign in</text>
  <box id="login" autofill-group="true" style="flex-direction: column; gap: 8">
    <input id="org" autocomplete="organization" readonly="true" text="Example Inc" />
    <input id="user" autocomplete="username" on-submit="sign-in" />
    <input id="pass" password="true" autocomplete="current-password" on-submit="sign-in" />
  </box>
  <text>A note (no autocomplete)</text>
  <input id="note" />
</box>"##;

const FIELDS: [&str; 5] = ["org", "user", "pass", "note", "login"];

fn line(text: &str) {
    #[cfg(target_arch = "wasm32")]
    pf::web::log(0, text);
    #[cfg(not(target_arch = "wasm32"))]
    println!("{text}");
}

struct Probe {
    window: Option<AppWindow>,
    told_rects: bool,
    last: String,
}

fn node(ui: &Ui, id: &str) -> Option<NodeId> {
    ui.find(id)
}

fn text(ui: &Ui, id: &str) -> String {
    node(ui, id).and_then(|n| ui.get(n, "text").ok()).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn state(ui: &Ui) -> String {
    let filled: Vec<&str> = FIELDS.iter().copied().filter(|id| node(ui, id).and_then(|n| ui.get(n, "autofilled").ok()) == Some(Value::Bool(true))).collect();
    let editing = ui.editing().and_then(|e| FIELDS.iter().copied().find(|id| node(ui, id) == Some(e))).unwrap_or("-");
    format!("state user={} pass={} note={} autofilled={} editing={editing}", text(ui, "user"), text(ui, "pass"), text(ui, "note"), filled.join(","))
}

impl rf_app::App for Probe {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let desc = pf::WindowDesc { title: "autofill".into(), width: 640, height: 400, fullscreen: cfg!(target_os = "android"), ..Default::default() };
        let mut ui = Ui::new();
        let root = ui.load_markup(MARKUP).expect("markup");
        ui.set_root(root).expect("root");
        self.window = Some(AppWindow::open(platform, &desc, ui, None)?);
        Ok(())
    }

    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Some(window) = &mut self.window else { return Flow::Exit };
        if matches!(event, pf::Event::CloseRequested { .. }) {
            return Flow::Exit;
        }
        // Escape: the user gives up, nothing is offered for saving
        if let pf::Event::Key { key: pf::Key::Escape, pressed: true, .. } = event {
            window.ui.finish_autofill(false);
            line("cancelled");
        }
        for a in window.event(&event) {
            if &*a.name == "sign-in" && a.event == "submit" {
                line("submitted");
                // the sign-in went through: the form goes, and the browser
                // may offer to save the password
                if let Some(login) = node(&window.ui, "login") {
                    let _ = window.ui.destroy(login);
                }
            }
        }
        Flow::Continue
    }

    fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
        let Some(window) = &mut self.window else { return Flow::Continue };
        window.draw();
        if !self.told_rects {
            self.told_rects = true;
            for id in FIELDS {
                if let Some(r) = node(&window.ui, id).and_then(|n| window.ui.screen_rect(n)) {
                    line(&format!("rect {id} {} {} {} {}", r.x, r.y, r.width, r.height));
                }
            }
        }
        let now = state(&window.ui);
        if now != self.last {
            line(&now);
            self.last = now;
        }
        Flow::Continue
    }

    fn timeout(&self) -> Option<std::time::Duration> {
        self.window.as_ref()?.timeout()
    }
}

fn main() {
    if let Err(e) = rf_app::run(Probe { window: None, told_rects: false, last: String::new() }) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}
