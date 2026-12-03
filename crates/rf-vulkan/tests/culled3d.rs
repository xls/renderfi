//! What the display list leaves out below a 3D transform shows no pixel.
//!
//! Below `perspective()`, `preserve-3d` and a transform that moves, the
//! display list holds only the nodes whose box, seen through the matrix,
//! can show in the view (`clip_in_plane` and `steady_clip` in
//! crates/renderfi/src/frame.rs). Here each scene is drawn twice on
//! Vulkan: with that list, and with a list that holds every node
//! (`RF_PAINT_CULL=0`). The pictures must be the same, pixel for pixel: a
//! GPU works out each shape per pixel, so a shape that is not in the list
//! changes only the pixels it covers, and it covers none in the window.
//!
//! The scenes: a plane turned with perspective, the `perspective`
//! property of a parent, a `preserve-3d` space with children at their own
//! depth, a plane that passes the eye inside the window (nothing is left
//! out there), and 2D and 3D transforms that move. Each has rows in view,
//! rows moved far away, rows below the end of a clip, rows with a box
//! lifted by `z-index`, and a long list below the fold. Each is drawn at
//! three scroll offsets and three times of its animation.
//!
//! One test in this file: it sets `RF_PAINT_CULL` for the second `Ui`.

use renderfi::{Surface, Ui};
use rf_vulkan::{VulkanOptions, VulkanRenderer};

const W: f32 = 480.0;
const H: f32 = 640.0;
const PAGE: u32 = 0xFF0D_0F14;

const CSS: &str = "
.app { height: 100vh; overflow-y: auto; flex-direction: column; background-color: #0d0f14; color: #eeeeff; align-items: stretch }
.sec { position: relative; flex-direction: column; gap: 6; padding: 8; margin: 6 0; background-color: #1b1f2a; flex-shrink: 0; align-items: stretch }
.row { position: relative; flex-direction: row; align-items: center; gap: 8; height: 40; padding: 4; background-color: #252a36; flex-shrink: 0 }
.row.alt { background-color: #3a4256 }
.badge { position: absolute; right: 6; top: 4; z-index: 1; padding: 1 4; background-color: #cc3333 }
.dot { width: 30; height: 20; flex-shrink: 0; background-color: #33aa55; border-radius: 6 }
.far { height: 0; flex-direction: column; transform: translate(-9000px, -9000px); align-items: stretch }
.clip { height: 140; overflow: hidden; flex-direction: column; gap: 6; flex-shrink: 0; align-items: stretch }
.w { flex-direction: column; align-items: stretch; flex-shrink: 0 }
.persp { transform: perspective(800px) rotateX(6deg) }
.persp-y { transform: perspective(600px) rotateY(24deg) }
.eye { transform: perspective(120px) rotateX(75deg) }
.parent { perspective: 600px }
.parent > .sec { transform: rotateX(18deg) }
.space { transform-style: preserve-3d; transform: perspective(900px) rotateY(14deg) }
.space > .sec { transform: translateZ(40px) rotateX(8deg) }
.flat-space { transform-style: preserve-3d; transform: rotateY(12deg) }
.wob { animation: wob 2s linear infinite }
.tilt { animation: tilt 2s linear infinite }
@keyframes wob { from { transform: rotate(-3deg) } to { transform: rotate(4deg) } }
@keyframes tilt { from { transform: perspective(700px) rotateX(0deg) } to { transform: perspective(700px) rotateX(25deg) } }
";

/// The wrappers. (`eye`: the plane passes the eye inside the window while
/// the page is at its top. Nothing is left out there, and little of it
/// shows.)
const SCENES: [&str; 8] = ["persp", "persp-y", "parent", "space", "flat-space", "eye", "wob", "tilt"];

fn rows(n: usize, from: usize) -> String {
    (0..n)
        .map(|k| {
            let i = from + k;
            format!(r#"<box class="row{}"><box class="dot"/><text>Row {i}: the islanders woke up to a text</text><box class="badge"><text>{}</text></box></box>"#, if i.is_multiple_of(2) { "" } else { " alt" }, i % 9 + 1)
        })
        .collect()
}

fn page(wrap: &str) -> String {
    format!(
        r#"<box class="app" id="app"><style>{CSS}</style><box class="sec">{}</box><box class="w {wrap}"><box class="sec">{}<box class="far">{}</box><box class="clip">{}</box>{}</box></box><box class="sec">{}</box></box>"#,
        rows(2, 0),
        rows(4, 10),
        rows(60, 100),
        rows(40, 200),
        rows(30, 300),
        rows(60, 400)
    )
}

fn ui_of(wrap: &str) -> (Ui, renderfi::NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let root = ui.load_markup(&page(wrap)).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    (ui, root)
}

/// The pixels of two pictures that differ, and the most a channel differs.
fn differ(a: &Surface, b: &Surface) -> (usize, u32) {
    let (a, b) = (a.pixels().0, b.pixels().0);
    let mut worst = 0;
    let n = a
        .iter()
        .zip(b)
        .filter(|(a, b)| a != b)
        .inspect(|(a, b)| {
            for k in 0..4 {
                worst = worst.max(((*a >> (8 * k)) & 255).abs_diff((*b >> (8 * k)) & 255));
            }
        })
        .count();
    (n, worst)
}

#[test]
fn nodes_left_out_below_a_3d_transform_show_no_pixel() {
    let mut gpu = match VulkanRenderer::new(&VulkanOptions::default()) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("SKIPPED Vulkan: no device ({e})");
            None
        }
    };
    let mut failed = Vec::new();
    for wrap in SCENES {
        let (mut culled, culled_root) = ui_of(wrap);
        // SAFETY: this is the only test of the file, and it starts no
        // thread that reads the environment.
        unsafe { std::env::set_var("RF_PAINT_CULL", "0") };
        let (mut all, all_root) = ui_of(wrap);
        unsafe { std::env::remove_var("RF_PAINT_CULL") };
        let mut left_out = false;
        for scale in [1.0f32, 2.0] {
            let (w, h) = ((W * scale) as u32, (H * scale) as u32);
            for (frame, (y, t)) in [(0.0f32, 0.0f64), (0.0, 0.4), (260.0, 0.9), (260.0, 1.3), (1500.0, 1.7), (40.0, 2.6)].into_iter().enumerate() {
                let mut pictures: Vec<(Option<Surface>, Surface, usize)> = Vec::new();
                for (ui, root) in [(&mut culled, culled_root), (&mut all, all_root)] {
                    ui.set_time(t);
                    ui.set_scroll_offset(root, 0.0, y);
                    let (list, fonts) = ui.prepare_frame(W, H);
                    let vulkan = gpu.as_mut().map(|g| g.render_to_surface(list, fonts, w, h, scale, PAGE).expect("Vulkan renders"));
                    let mut cpu = Surface::new(w, h);
                    rf_render::FatmapRenderer::new(0).render(list, fonts, &mut cpu, scale, PAGE);
                    pictures.push((vulkan, cpu, ui.stats().painted));
                }
                let [(vulkan, cpu, painted), (vulkan_all, cpu_all, painted_all)] = &pictures[..] else { unreachable!() };
                left_out |= painted < painted_all;
                if painted > painted_all {
                    failed.push(format!("{wrap}, scale {scale}, frame {frame}: {painted} nodes painted, {painted_all} with every node in the list"));
                }
                if let (Some(a), Some(b)) = (vulkan, vulkan_all) {
                    let (n, worst) = differ(a, b);
                    if n > 0 {
                        failed.push(format!("{wrap}, scale {scale}, frame {frame} (scroll {y}, time {t}): Vulkan: {n} pixels differ, by up to {worst} of 255 ({painted} nodes painted, {painted_all} with every node)"));
                    }
                    // (the scene shows something)
                    if wrap != "eye" && a.pixels().0.iter().filter(|p| **p != PAGE).count() < 2000 {
                        failed.push(format!("{wrap}, scale {scale}, frame {frame}: the picture is nearly empty"));
                    }
                }
                // The CPU renderer draws a plane with perspective as a flat
                // picture of the commands in it, and warps that: with less
                // in the list the picture is smaller and is read at other
                // places. So its pictures are compared only for the scenes
                // without perspective, and edges may differ a little.
                if matches!(wrap, "flat-space" | "wob") {
                    let (n, worst) = differ(cpu, cpu_all);
                    if worst > 2 {
                        failed.push(format!("{wrap}, scale {scale}, frame {frame} (scroll {y}, time {t}): CPU: {n} pixels differ, by up to {worst} of 255"));
                    }
                }
            }
        }
        // (else the test compares a list with itself)
        if !left_out {
            failed.push(format!("{wrap}: no node was left out of the list in any frame"));
        }
    }
    assert!(failed.is_empty(), "{} failures:\n{}", failed.len(), failed.join("\n"));
}
