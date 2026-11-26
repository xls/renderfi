//! A 3D view inside a UI: a lit cube rendered on the CPU (fatmap fm3d)
//! every frame into an <image>, framed by normal UI.
//!   cargo run --release -p renderfi --example viewport3d
use renderfi::Ui;
use rf_render::soft3d::{Mesh, Soft3d, look_at, perspective, rotate_yx};

fn main() {
    let mut ui = Ui::new();
    let root = ui
        .load_markup(
            r##"<box style="flex-direction: column; padding: 12; gap: 8; background-color: #1d1f23; color: #d8dbe0">
                 <text style="font-size: 16; font-weight: bold">Perspective <span style="color: #9aa0aa">· CPU 3D in an image node</span></text>
                 <box style="flex-grow: 1; border-radius: 6; overflow: hidden; border-width: 1; border-color: #4a8cff; box-shadow: 0 4 16 rgba(0,0,0,0.5)">
                   <image id="view" src="view" fit="fill" style="flex-grow: 1"/>
                 </box>
               </box>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let (w, h) = (640u32, 420u32);
    ui.set_image("view", 1, 1, vec![0]);
    ui.update(w as f32, h as f32);
    let mut r3d = Soft3d::new(1, 1);
    let mesh = Mesh::cube(1.0);
    std::fs::create_dir_all("out").ok();
    let t = std::time::Instant::now();
    let frames = 60;
    for i in 0..frames {
        // render the cube at the view's size, then show it
        let view_rect = ui.layout(ui.find("view").unwrap()).unwrap().rect;
        let (vw, vh) = (view_rect.width.round() as u32, view_rect.height.round() as u32);
        r3d.resize(vw, vh);
        let cam = look_at([3.0, 2.2, 3.6], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        r3d.begin(0xFF2C_2F36, &cam, &perspective(0.8, vw as f32 / vh.max(1) as f32, 0.1, 50.0));
        r3d.draw(&mesh, &rotate_yx(i as f32 * 0.05, 0.3), 0xFFCC_8844, [-0.4, -1.0, -0.7]);
        ui.set_image("view", vw, vh, r3d.pixels());
        let s = ui.render(w, h, 1.0);
        if i == frames - 1 {
            s.write_png("out/viewport3d.png".as_ref()).unwrap();
        }
    }
    println!("{frames} frames (3D render + UI) in {:?}; wrote out/viewport3d.png", t.elapsed());
}
