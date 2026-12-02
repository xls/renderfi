//! Pictures of the product viewer, drawn with rf-vulkan and no window:
//! to look at, at several display scales, and the cost of a frame.
//!
//!   cargo run --release -p web-3d --example shots -- DIR
//!
//! Writes DIR/<name>.png (PNG files are not kept in git) and prints the
//! time of each frame while the shape turns: the UI's work (update,
//! layout, the display list) and the GPU's (the 3D picture with 4x MSAA,
//! the glass panel's blur, the read back of the pixels).

// (rf-vulkan draws the pictures: Linux only, see Cargo.toml; elsewhere the
// tool says so)
#[cfg(target_os = "linux")]
use renderfi::time::Instant;
#[cfg(target_os = "linux")]
use rf_platform as pf;
#[cfg(target_os = "linux")]
use web_3d::Viewer;

/// A picture: a name, the window in logical pixels, the scale, and the
/// material, shape and environment picked.
#[cfg(target_os = "linux")]
type Shot = (&'static str, (u32, u32), f32, [usize; 3]);

#[cfg(target_os = "linux")]
const SHOTS: [Shot; 7] = [
    ("gold-knot-studio", (1280, 800), 1.0, [0, 0, 0]),
    ("gold-knot-studio-2x", (1280, 800), 2.0, [0, 0, 0]),
    ("gold-knot-studio-125", (1280, 800), 1.25, [0, 0, 0]),
    ("chrome-ring-sunset", (1280, 800), 1.0, [1, 1, 1]),
    ("ruby-knot-night", (1280, 800), 1.0, [5, 0, 2]),
    ("hammered-orb-day", (1280, 800), 1.0, [3, 2, 3]),
    ("copper-knot-phone", (390, 844), 3.0, [2, 0, 0]),
];

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "out/web-3d".into()));
    std::fs::create_dir_all(&dir).expect("make the folder");
    #[cfg(target_os = "linux")]
    {
        let mut vulkan = match rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("shots: no Vulkan ({e})");
                return;
            }
        };
        for (name, (w, h), scale, [material, shape, env]) in SHOTS {
            let mut v = Viewer::new();
            v.ui.set_pixel_scale(scale);
            v.ui.set_subpixel_order(rf_app::subpixel_order(pf::Subpixel::Unknown));
            for a in [format!("material.{material}"), format!("shape.{shape}"), format!("env.{env}")] {
                v.action(&renderfi::Action { name: a.into(), event: "click", ..Default::default() });
            }
            let (pw, ph) = ((w as f32 * scale).round() as u32, (h as f32 * scale).round() as u32);
            // the first frame lays the canvas out; then the 3D picture
            v.ui.update(w as f32, h as f32);
            let turn = |v: &mut Viewer, vulkan: &mut rf_vulkan::VulkanRenderer| {
                if let Some((_, _, scene)) = v.take_scene(scale) {
                    vulkan.set_target_scene(web_3d::TARGET, scene);
                }
                let start = Instant::now();
                let (list, fonts) = v.ui.prepare_frame(w as f32, h as f32);
                let ui_ms = start.elapsed().as_secs_f64() * 1000.0;
                let start = Instant::now();
                let surface = vulkan.render_to_surface(list, fonts, pw, ph, scale, 0xFF00_0000).expect("a picture");
                (surface, ui_ms, start.elapsed().as_secs_f64() * 1000.0)
            };
            let _ = turn(&mut v, &mut vulkan);
            // the cost of a frame: the shape turns a little each time (the
            // readout of the picture shows these numbers)
            let (mut ui_total, mut gpu_total, n) = (0.0, 0.0, 40);
            let mut last = None;
            for _ in 0..n {
                let now = v.ui.now();
                v.ui.set_time(now + 1.0 / 60.0);
                let (surface, ui_ms, gpu_ms) = turn(&mut v, &mut vulkan);
                v.note_frame(std::time::Duration::from_secs_f64(ui_ms / 1000.0));
                (ui_total, gpu_total, last) = (ui_total + ui_ms, gpu_total + gpu_ms, Some(surface));
            }
            let surface = last.expect("a picture");
            let pixels: Vec<u32> = surface.rows().flat_map(|row| row[..pw as usize].iter().copied()).collect();
            let png = rf_app::encode_image(&pixels, pw, ph, renderfi::rf_image::ImageFormat::Png).expect("png");
            std::fs::write(dir.join(format!("{name}.png")), png).expect("write");
            println!("{name}: {pw} x {ph}: UI {:.2} ms, GPU and read back {:.2} ms per frame", ui_total / n as f64, gpu_total / n as f64);
        }
    }
    #[cfg(not(target_os = "linux"))]
    eprintln!("shots: pictures are only made on Linux (Vulkan)");
}
