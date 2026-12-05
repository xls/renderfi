//! The native side of the web tests (`scripts/test_web.sh`).
//!
//! The web tests run the app as WebAssembly, send it the same input, and
//! compare what it gives the GPU with what this program prints: the
//! frames of the GPU builder (`rf_render::gpu::Builder`) for the same UI
//! and the same input, built natively. One line per step:
//!
//!   step <name> instances=<count> <hash> clips=<count> <hash> draws=<first>:<count>,...
//!
//! The hashes are FNV-1a (64 bits) of the bytes that go into the GPU's
//! buffers. The same bytes on both sides mean that markup, CSS, layout,
//! text shaping, input and batching give the same result in WebAssembly as
//! natively.
//!
//!   cargo run --release -p web-hello --example web_hello_reference
//!   cargo run --release -p web-hello --example web_hello_reference -- --pixels DIR
//!
//! With `--pixels DIR` (Linux) each step is also drawn by rf-vulkan and
//! saved as `DIR/<name>.bgra`: `width * height * 4` bytes, rows top to
//! bottom, B G R A. The WebGPU test compares its canvas with them.

use renderfi::Ui;
use rf_platform as pf;
use rf_render::gpu::{Builder, BuilderOptions, as_bytes, draws};
use web_hello::{Hello, TEST_CLICK, TEST_SIZE};

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ *b as u64).wrapping_mul(0x0000_0100_0000_01B3))
}

/// The UI as the app's window sets it up, and the builder of the web renderer.
struct Reference {
    ui: Ui,
    hello: Hello,
    builder: Builder,
    // (the pictures are drawn with rf-vulkan: Linux only)
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pixels: Option<std::path::PathBuf>,
    #[cfg(target_os = "linux")]
    vulkan: Option<rf_vulkan::VulkanRenderer>,
}

impl Reference {
    /// The events of one step, as the window gives them to the app.
    fn events(&mut self, events: &[pf::Event]) {
        for event in events {
            if let Some(input) = rf_app::map_event(event) {
                let actions = self.ui.input(input);
                self.hello.take(&mut self.ui, actions);
            }
        }
    }

    /// Build the frame of a step and print its line.
    fn frame(&mut self, name: &str) {
        let (w, h) = TEST_SIZE;
        self.ui.set_pixel_scale(1.0);
        // a browser does not tell the layout of the screen's stripes
        self.ui.set_subpixel_order(rf_app::subpixel_order(pf::Subpixel::Unknown));
        self.ui.needs_render(w as f32, h as f32);
        let (list, fonts) = self.ui.prepare_frame(w as f32, h as f32);
        self.builder.set_lcd(false);
        let frame = self.builder.build(list, fonts, w, h, 1.0);
        let calls: Vec<String> = draws(frame.batches).map(|d| format!("{}:{}", d.first, d.count)).collect();
        println!(
            "step {name} instances={} {:016x} clips={} {:016x} draws={}",
            frame.instances.len(),
            fnv(as_bytes(frame.instances)),
            frame.clips.len(),
            fnv(as_bytes(frame.clips)),
            calls.join(",")
        );
        self.builder.uploads_done();
        #[cfg(target_os = "linux")]
        if let (Some(dir), Some(vulkan)) = (&self.pixels, &mut self.vulkan) {
            match vulkan.render_to_surface(list, fonts, w, h, 1.0, 0xFF00_0000) {
                Ok(surface) => {
                    let bytes: Vec<u8> = surface.rows().flat_map(|row| row[..w as usize].iter().flat_map(|p| p.to_le_bytes())).collect();
                    std::fs::write(dir.join(format!("{name}.bgra")), bytes).expect("write the pixels");
                }
                Err(e) => eprintln!("reference: no picture of {name}: {e}"),
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let pixels = match &args[1..] {
        [flag, dir] if flag == "--pixels" => Some(std::path::PathBuf::from(dir)),
        _ => None,
    };
    if let Some(dir) = &pixels {
        std::fs::create_dir_all(dir).expect("make the folder");
    }
    #[cfg(target_os = "linux")]
    let vulkan = pixels.as_ref().and_then(|_| match rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()) {
        Ok(v) => Some(v),
        Err(e) => {
            eprintln!("reference: no Vulkan ({e}): no pictures");
            None
        }
    });
    #[cfg_attr(feature = "bundled-fonts", allow(unused_mut))]
    let mut ui = Hello::ui();
    // without the fonts in the program the app uses one font file
    #[cfg(not(feature = "bundled-fonts"))]
    {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/", "fonts/NotoSans-Regular.ttf");
        Hello::use_font(&mut ui, &std::fs::read(path).expect("the font file")).expect("the font");
    }
    let mut r = Reference {
        ui,
        hello: Hello::default(),
        builder: Builder::new(BuilderOptions::default()),
        pixels,
        #[cfg(target_os = "linux")]
        vulkan,
    };
    let window = pf::WindowId(1);
    let (x, y) = TEST_CLICK;
    let button = |pressed| pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: pf::Modifiers::default() };
    r.frame("start");
    r.events(&[pf::Event::PointerMoved { window, x, y }]);
    r.frame("hover");
    // (the web backend sends the place of a press before the press)
    r.events(&[pf::Event::PointerMoved { window, x, y }, button(true), pf::Event::PointerMoved { window, x, y }, button(false)]);
    r.frame("click");
    r.events(&[pf::Event::PointerLeft { window }]);
    r.frame("leave");
}
