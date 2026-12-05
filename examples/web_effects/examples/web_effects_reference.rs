//! The native side of the WebGPU effects test (`web/tests/effects.mjs`,
//! run by `scripts/test_web.sh`).
//!
//! It drives the effects gallery through the steps of the test and draws
//! each one with rf-vulkan into `DIR/<step>.bgra`: `width * height * 4`
//! bytes, rows top to bottom, B G R A. It prints one line per click of the
//! test, so the test clicks the same places, and the boxes of the vector
//! paths of each step:
//!
//!   click <step> <x> <y>
//!   loose <step> <x0> <y0> <x1> <y1>
//!
//! The web build draws paths into the atlas with its own rasterizer
//! (rf-render/src/raster.rs), native builds with fatmap: in such a box
//! (the masks of the gallery are paths with a gradient, the carousel's
//! arrows are icons) the pixels may differ a little. Everything else comes
//! from the GPU alone and must be the same.
//!
//!   cargo run --release -p web-effects --example web_effects_reference -- --pixels DIR
//!
//! The steps: the gallery at rest ("start"), after a click on "Go" (the
//! control morphs into a pill that blurs what is behind it: "morph"), and
//! after a click on the card (it turns over in 3D: "flip"), then two demos
//! of the showcase in place of the gallery (the key D: a cube in 3D and
//! dashed, dotted and per-side borders: "demos"). Between the
//! steps every animation runs to its end, so the pictures do not depend on
//! the frame times.

use rf_platform as pf;
use rf_render::{Cmd, DisplayList, bounds_of};
use std::sync::Arc;
use web_effects::{GalleryUi, demo};

/// The steps after the start: the name and the id of the node clicked.
const CLICKS: [(&str, &str); 2] = [("morph", "morph"), ("flip", "card")];

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = match &args[1..] {
        [flag, dir] if flag == "--pixels" => std::path::PathBuf::from(dir),
        _ => {
            eprintln!("usage: reference --pixels DIR");
            std::process::exit(2);
        }
    };
    std::fs::create_dir_all(&dir).expect("make the folder");
    let mut g = GalleryUi::new();
    // as the web window sets it up: scale 1, no LCD text (a browser does
    // not tell the layout of the screen's stripes)
    g.ui.set_pixel_scale(1.0);
    g.ui.set_subpixel_order(rf_app::subpixel_order(pf::Subpixel::Unknown));
    g.gallery.settle(&mut g.ui, 2.0);
    let mut draw = picture_maker();
    draw(&mut g, &dir, "start");
    for (step, id) in CLICKS {
        let node = demo::node(&g.ui, id);
        let r = g.ui.screen_rect(node).expect("the node is on the screen");
        println!("click {step} {} {}", r.x + r.width / 2.0, r.y + r.height / 2.0);
        g.gallery.click(&mut g.ui, node);
        g.gallery.settle(&mut g.ui, 2.0);
        draw(&mut g, &dir, step);
    }
    // two demos of the showcase: a cube in 3D, dashed and dotted borders
    g.show_demos();
    g.gallery.settle(&mut g.ui, 2.0);
    draw(&mut g, &dir, "demos");
}

/// The boxes (device pixels) of the vector paths in `cmds`, the paths of
/// layer masks too. `wrap` puts a path into the lists and transforms
/// around it, for `bounds_of`.
fn path_boxes(cmds: &[Cmd], wrap: &dyn Fn(Vec<Cmd>) -> Vec<Cmd>, out: &mut Vec<[f32; 4]>) {
    // the transforms open at this level
    let mut open: Vec<Cmd> = Vec::new();
    let inner = |list: &[Cmd], offset: (f32, f32), open: &[Cmd], out: &mut Vec<[f32; 4]>| {
        let open = open.to_vec();
        path_boxes(list, &|cmds| wrap(open.iter().cloned().chain([Cmd::List { list: Arc::new(DisplayList { cmds }), offset }]).collect()), out);
    };
    for c in cmds {
        match c {
            Cmd::PushTransform { .. } | Cmd::PushTransform3d { .. } => open.push(c.clone()),
            Cmd::PopTransform => {
                open.pop();
            }
            Cmd::Path { .. } => out.extend(bounds_of(&wrap(open.iter().cloned().chain([c.clone()]).collect()))),
            Cmd::List { list, offset } => inner(&list.cmds, *offset, &open, out),
            // a mask is in the coordinates of the layer's content
            Cmd::PushLayer(layer) => {
                if let Some(mask) = &layer.mask {
                    inner(&mask.cmds, (0.0, 0.0), &open, out);
                }
            }
            _ => {}
        }
    }
}

/// What draws a picture of the gallery into `DIR/<step>.bgra` and prints
/// the boxes of its paths: rf-vulkan, or nothing (with a note) where there
/// is no Vulkan.
fn picture_maker() -> impl FnMut(&mut GalleryUi, &std::path::Path, &str) {
    #[cfg(target_os = "linux")]
    let mut vulkan = match rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()) {
        Ok(v) => Some(v),
        Err(e) => {
            eprintln!("reference: no Vulkan ({e}): no pictures");
            None
        }
    };
    move |g: &mut GalleryUi, dir: &std::path::Path, step: &str| {
        let (w, h) = (demo::SIZE.0 as u32, demo::SIZE.1 as u32);
        g.ui.needs_render(w as f32, h as f32);
        let (list, fonts) = g.ui.prepare_frame(w as f32, h as f32);
        let mut boxes = Vec::new();
        path_boxes(&list.cmds, &|cmds| cmds, &mut boxes);
        for b in boxes {
            // (two pixels more for the edges)
            println!("loose {step} {} {} {} {}", (b[0] - 2.0).floor(), (b[1] - 2.0).floor(), (b[2] + 2.0).ceil(), (b[3] + 2.0).ceil());
        }
        let path = dir.join(format!("{step}.bgra"));
        let path = path.as_path();
        #[cfg(target_os = "linux")]
        if let Some(vulkan) = &mut vulkan {
            match vulkan.render_to_surface(list, fonts, w, h, 1.0, 0xFF00_0000) {
                Ok(surface) => {
                    let bytes: Vec<u8> = surface.rows().flat_map(|row| row[..w as usize].iter().flat_map(|p| p.to_le_bytes())).collect();
                    std::fs::write(path, bytes).expect("write the pixels");
                }
                Err(e) => eprintln!("reference: no picture for {}: {e}", path.display()),
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (list, fonts, path);
            eprintln!("reference: pictures are only made on Linux (Vulkan)");
        }
    }
}
