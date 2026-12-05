//! The native side of the WebGPU 3D test (`web/tests/scene3d.mjs`, run by
//! `scripts/test_web.sh`).
//!
//! It draws the window of the app `web-3d-views` (the six 3D views of
//! `web_3d::pipeline`) with rf-vulkan into `DIR/views.bgra`:
//! `width * height * 4` bytes, rows top to bottom, B G R A. It prints the box of each view:
//!
//!   view <name> <x0> <y0> <x1> <y1>
//!
//!   cargo run --release -p web-3d --example web_3d_reference -- --pixels DIR

use rf_platform as pf;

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
    let mut ui = web_3d::pipeline::ui();
    // as the web window sets it up: scale 1, no LCD text
    ui.set_pixel_scale(1.0);
    ui.set_subpixel_order(rf_app::subpixel_order(pf::Subpixel::Unknown));
    let (w, h) = web_3d::pipeline::SIZE;
    ui.needs_render(w as f32, h as f32);
    for (i, name) in web_3d::pipeline::VIEWS.iter().enumerate() {
        let (x, y) = ((i as u32 % 3) * web_3d::pipeline::VIEW.0, (i as u32 / 3) * web_3d::pipeline::VIEW.1);
        println!("view {name} {x} {y} {} {}", x + web_3d::pipeline::VIEW.0, y + web_3d::pipeline::VIEW.1);
    }
    let (list, fonts) = ui.prepare_frame(w as f32, h as f32);
    let path = dir.join("views.bgra");
    #[cfg(target_os = "linux")]
    {
        let mut vulkan = match rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("reference: no Vulkan ({e}): no picture");
                return;
            }
        };
        for (name, scene) in web_3d::pipeline::scenes() {
            vulkan.set_target_scene(name, scene);
        }
        match vulkan.render_to_surface(list, fonts, w, h, 1.0, 0xFF00_0000) {
            Ok(surface) => {
                let bytes: Vec<u8> = surface.rows().flat_map(|row| row[..w as usize].iter().flat_map(|p| p.to_le_bytes())).collect();
                std::fs::write(&path, bytes).expect("write the pixels");
            }
            Err(e) => eprintln!("reference: no picture: {e}"),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (list, fonts, path);
        eprintln!("reference: pictures are only made on Linux (Vulkan)");
    }
}
