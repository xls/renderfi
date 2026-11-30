//! A parent with `border-radius` and `overflow: hidden` cuts all that is
//! inside it at its round corners, as on the web: also a child that is
//! drawn as a picture of its own (a layer: opacity, a filter, a blend
//! mode, a backdrop filter, a clip-path or a mask), a child with a
//! transform and a child that is placed with `position: absolute`. On
//! Vulkan and on the CPU, at 1, 1.25 and 2 pixels per point, also in the
//! next frames (a kept layer is used again).

use renderfi::{Surface, Ui};
use rf_vulkan::{VulkanOptions, VulkanRenderer};

const PAGE: u32 = 0xFF20_2428;

/// The children: each one fills its parent and more.
const CHILDREN: [&str; 12] = [
    "",
    "opacity: 0.7",
    "filter: blur(2px)",
    "filter: invert(1)",
    "mix-blend-mode: screen",
    "backdrop-filter: invert(1); background-color: #f0c04080",
    "clip-path: inset(0px)",
    "clip-path: inset(0 0 0 0 round 4px)",
    "mask-image: linear-gradient(#000000, #000000)",
    "transform: rotate(0.5deg)",
    "will-change: transform; opacity: 0.9",
    "animation: spin 10s linear infinite",
];

fn page(child: &str, absolute: bool, parent: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let place = if absolute { "position: absolute; left: -10; top: -10; width: 140; height: 100" } else { "margin: -10; flex-shrink: 0; width: 140; height: 100" };
    let css = format!(
        "#p {{ position: absolute; left: 20; top: 20; width: 120; height: 80; border-radius: 24; overflow: hidden; background-color: #3060c0; {parent} }}
         #c {{ background-color: #f0c040; {place}; {child} }}
         @keyframes spin {{ to {{ transform: rotate(360deg) }} }}"
    );
    ui.set_stylesheet("t", &css).unwrap();
    let root = ui.load_markup(r#"<box style="width: 160; height: 120; background-color: #202428"><box id="p"><box id="c"/></box></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(160.0, 120.0);
    ui
}

#[test]
fn a_round_parent_cuts_every_child_at_its_corners() {
    let gpu = match VulkanRenderer::new(&VulkanOptions::default()) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("SKIPPED Vulkan: no device ({e})");
            None
        }
    };
    let mut gpu = gpu;
    let mut failed = Vec::new();
    for parent in ["", "transform: scale(1.0)", "opacity: 0.99"] {
        for absolute in [false, true] {
            for child in CHILDREN {
                for scale in [1.0f32, 1.25, 2.0] {
                    let mut ui = page(child, absolute, parent);
                    let (w, h) = ((160.0 * scale) as u32, (120.0 * scale) as u32);
                    for frame in 0..2 {
                        ui.set_time(frame as f64 * 0.016);
                        let (list, fonts) = ui.prepare_frame(160.0, 120.0);
                        let mut cpu = Surface::new(w, h);
                        rf_render::FatmapRenderer::new(0).render(list, fonts, &mut cpu, scale, PAGE);
                        let mut pictures = vec![("CPU", cpu)];
                        if let Some(gpu) = gpu.as_mut() {
                            pictures.push(("Vulkan", gpu.render_to_surface(list, fonts, w, h, scale, PAGE).expect("Vulkan renders")));
                        }
                        for (name, pic) in &pictures {
                            // in the parent's box, outside its round corners
                            for (x, y) in [(22.0f32, 22.0f32), (137.0, 22.0), (137.0, 97.0), (22.0, 97.0)] {
                                let p = pic.pixel((x * scale) as u32, (y * scale) as u32);
                                if p != PAGE {
                                    failed.push(format!("{name}: child '{child}'{} in parent '{parent}' at scale {scale}, frame {frame}: {p:08x} at {x}, {y}", if absolute { " (absolute)" } else { "" }));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(failed.is_empty(), "{} corners show the child:\n{}", failed.len(), failed.join("\n"));
}
