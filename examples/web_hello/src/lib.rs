//! Hello world for the web (see `main.rs`). The UI and what a click does
//! are here, so the test reference (`examples/web_hello_reference.rs`) builds the
//! same UI as the app.

use renderfi::{Action, AssetEvent, Ui};

/// The size the tests give the window (logical pixels).
pub const TEST_SIZE: (u32, u32) = (640, 400);
/// Where the tests click: inside the button.
pub const TEST_CLICK: (f32, f32) = (60.0, 110.0);

const HELLO: &str = r##"
<box style="flex-direction: column; gap: 10; padding: 20; width: 100%; height: 100%; background-color: #1d1f23; color: #d8dbe0">
  <style>
    .title { font-size: 22; font-weight: bold }
    .btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42; cursor: pointer }
    .btn:hover { background-color: #454953 }
    .card { padding: 12; border-radius: 8; border-width: 1; border-color: #3a3d44; background-color: #24262b; box-shadow: 0 4 12 #00000060 }
  </style>
  <text class="title">Hello renderfi</text>
  <text text={msg}>Click the button.</text>
  <box class="btn" on-click="hello"><text>Say hello</text></box>
  <box class="card"><text>This page is drawn with WebGPU.</text></box>
</box>"##;

/// The font file the app loads when the fonts are not in the program
/// (the `bundled-fonts` feature is off): a path in the asset source.
pub const FONT_FILE: &str = "fonts/NotoSans-Regular.ttf";

/// The app's state: how often the button was clicked.
#[derive(Default)]
pub struct Hello {
    clicks: u32,
}

impl Hello {
    /// The UI of the app.
    pub fn ui() -> Ui {
        let mut ui = Ui::new();
        let root = ui.load_markup(HELLO).expect("markup");
        ui.set_root(root).expect("root");
        ui
    }

    /// Use the bytes of a font file for all text: the app's one font when
    /// the fonts are not in the program.
    pub fn use_font(ui: &mut Ui, bytes: &[u8]) -> Result<(), String> {
        let font = renderfi::Font::from_bytes(bytes.to_vec()).map_err(|e| format!("{e:?}"))?;
        let id = ui.fonts_mut().add(font);
        ui.fonts_mut().set_fallbacks(vec![id]);
        ui.set_font_set(renderfi::FontSet::new(id, id, id));
        Ok(())
    }

    /// Ask for the font file (`FONT_FILE`) from the asset source. It
    /// arrives later: `take_files` then puts it to use.
    pub fn load_font(ui: &mut Ui) {
        if let Err(e) = ui.load_file(FONT_FILE) {
            eprintln!("web-hello: {e}");
        }
    }

    /// Put the files to use that arrived since the last call (the font).
    /// True when one did: the UI has to be drawn again.
    pub fn take_files(ui: &mut Ui) -> bool {
        let mut changed = false;
        for event in ui.asset_events() {
            if let AssetEvent::File { path, data } = event {
                match data.and_then(|bytes| Hello::use_font(ui, &bytes)) {
                    Ok(()) => changed = true,
                    Err(e) => eprintln!("web-hello: {path}: {e}"),
                }
            }
        }
        changed
    }

    /// Handle the actions of an input.
    pub fn take(&mut self, ui: &mut Ui, actions: Vec<Action>) {
        for action in actions {
            if &*action.name == "hello" {
                self.clicks += 1;
                ui.set_data("msg", format!("Hello! You clicked {} time(s).", self.clicks));
            }
        }
    }
}
