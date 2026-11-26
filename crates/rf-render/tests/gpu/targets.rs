//! Render targets: a texture filled by a display list or by the built-in 3D
//! pipeline and shown through an image must look like the CPU's picture.
//! Skipped (with a note) on machines without a GPU for the backend.
//!
//! Shared by the GPU backends: `crates/rf-vulkan/tests` and
//! `crates/rf-metal/tests` include this file. `crate::backend` names the
//! renderer under test.

mod common;

use common::{CLEAR, Limits, compare_surfaces, renderer};
use rf_render::scene3d::Scene3d;
use rf_render::soft3d::{IDENTITY4, Mesh, Soft3d, look_at, mat_mul, orthographic, perspective, rotate_yx};
use rf_render::{DisplayList, FatmapRenderer, Fill, Image, Rect, Surface};
use rf_text::FontCollection;
use std::sync::Arc;

/// The pixels of a surface as an image (what `Ui::set_image` takes).
fn image_of(surface: &Surface) -> Arc<Image> {
    let width = surface.width() as usize;
    let pixels = surface.rows().flat_map(|row| row[..width].iter().copied()).collect();
    Arc::new(Image::new(surface.width(), surface.height(), pixels))
}

/// A cube on a grid with two axis lines, like a modeler view.
fn scene(aspect: f32, turn: f32, ortho: bool) -> Scene3d {
    let view = look_at([4.5, 3.5, 6.0], [0.0, 0.6, 0.0], [0.0, 1.0, 0.0]);
    let projection = if ortho { orthographic(3.2, aspect, 0.1, 100.0) } else { perspective(0.75, aspect, 0.1, 100.0) };
    let mut s = Scene3d::new(0xFF2A_2D33, view, projection);
    s.light = [-0.4, -1.0, -0.7];
    s.unlit(&Arc::new(Mesh::grid(6.0, 1.0, 0.03)), IDENTITY4, 0xFF3A_3E46);
    s.unlit(&Arc::new(Mesh::line([-6.0, 0.001, 0.0], [6.0, 0.001, 0.0], [0.0, 0.0, 1.0], 0.06)), IDENTITY4, 0xFFB0_4048);
    let mut model = rotate_yx(turn, 0.15);
    model[13] = 1.01;
    let cube = Arc::new(Mesh::cube(1.0));
    s.lit(&cube, model, 0xFFB0_B6C0);
    // a slab: the cube made thin, long and turned. Its faces are lit right
    // only with the normal matrix (one axis is stretched more than another).
    let stretch = [0.25, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 1.6, 0.0, 0.0, 0.0, 0.0, 1.0];
    let mut slab = mat_mul(&rotate_yx(turn + 0.5, -0.5), &stretch);
    (slab[12], slab[13], slab[14]) = (-2.6, 1.2, 0.5);
    s.lit(&cube, slab, 0xFFE0_A040);
    s
}

/// The scene drawn by the CPU with 4x MSAA.
fn soft(scene: &Scene3d, width: u32, height: u32) -> Arc<Image> {
    let mut r = Soft3d::new(width, height);
    r.set_msaa(4);
    r.render(scene);
    Arc::new(Image::new(width, height, r.pixels()))
}

/// A list that shows `image` in a frame with a border around it.
fn framed(image: Arc<Image>, width: f32, height: f32) -> DisplayList {
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, width + 40.0, height + 40.0), 0.0, Fill::Solid(0xFF18_1A1E));
    dl.image(Rect::new(20.0, 20.0, width, height), image);
    dl.border(Rect::new(19.0, 19.0, width + 2.0, height + 2.0), 0.0, 1.0, 0xFF60_6670);
    dl
}

fn cpu(list: &DisplayList, width: u32, height: u32) -> Surface {
    let mut s = Surface::new(width, height);
    FatmapRenderer::new(0).render(list, &FontCollection::new(), &mut s, 1.0, CLEAR);
    s
}

/// A UI that draws one of its own nodes into a target and shows it.
fn ui_with_thumb() -> renderfi::Ui {
    let mut ui = renderfi::Ui::with_threads(1);
    let root = ui
        .load_markup(
            r##"<box style="flex-direction: column; align-items: flex-start; padding: 10; gap: 10; background-color: #181a1e">
              <box id="card" style="width: 120; height: 40; padding: 8; border-radius: 6; background-color: #3d7be0"><text style="color: #ffffff">A card</text></box>
              <image id="thumb" src="copy" style="width: 120; height: 40"/>
            </box>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.create_target("copy", 120, 40);
    ui.update(200.0, 120.0);
    let card = ui.find("card").unwrap();
    ui.render_node_to_target("copy", card, 1.0, 0xFF18_1A1E).unwrap();
    ui
}

#[test]
fn a_ui_subtree_in_a_target_matches_the_cpu() {
    use rf_render::gpu::RenderTargets;
    let Some(mut gpu) = renderer() else { return };
    // the CPU renderer draws the waiting list itself
    let want = ui_with_thumb().render(200, 120, 1.0);
    // a GPU app hands the waiting lists to its backend, then draws the frame
    let mut ui = ui_with_thumb();
    let jobs = ui.take_target_jobs();
    assert_eq!(jobs.len(), 1);
    for job in &jobs {
        gpu.run_target_job(job, ui.fonts()).unwrap();
    }
    let (list, fonts) = ui.prepare_frame(200.0, 120.0);
    let got = gpu.render_to_surface(list, fonts, 200, 120, 1.0, 0xFF00_0000).unwrap();
    // text and round corners differ a little, as in the other tests
    compare_surfaces("target-ui-subtree", &want, &got, Limits { exact: 2, edge_fraction: 0.03, worst: 40 });

    // The node's opacity fades the target's picture, on the CPU and on the GPU.
    let fade = |ui: &mut renderfi::Ui| {
        let thumb = ui.find("thumb").unwrap();
        ui.set_style(thumb, "width: 120; height: 40; opacity: 0.4").unwrap();
    };
    let mut cpu_ui = ui_with_thumb();
    fade(&mut cpu_ui);
    let want = cpu_ui.render(200, 120, 1.0);
    fade(&mut ui);
    let (list, fonts) = ui.prepare_frame(200.0, 120.0);
    let faded = gpu.render_to_surface(list, fonts, 200, 120, 1.0, 0xFF00_0000).unwrap();
    compare_surfaces("target-ui-opacity", &want, &faded, Limits { exact: 2, edge_fraction: 0.03, worst: 40 });
    // the card is #3d7be0 on #181a1e: at 0.4 its blue is 0x1e + 0.4 * (0xe0 - 0x1e)
    let blue = faded.pixel(100, 85) & 0xFF;
    assert!((0x69..=0x6F).contains(&blue), "{blue:#x}");
    assert_ne!(faded.pixel(100, 85), got.pixel(100, 85));

    // The UI destroys the target: the same jobs free the backend's texture.
    assert_eq!(gpu.target_size("copy"), Some((120, 40)));
    ui.destroy_target("copy");
    for job in &ui.take_target_jobs() {
        gpu.run_target_job(job, ui.fonts()).unwrap();
    }
    assert_eq!(gpu.target_size("copy"), None);
    // and the frame goes on without it
    let (list, fonts) = ui.prepare_frame(200.0, 120.0);
    gpu.render_to_surface(list, fonts, 200, 120, 1.0, 0xFF00_0000).unwrap();
    assert_eq!(gpu.target_size("copy"), None);
}

/// 3D edges: the GPU and fatmap place their 4 samples differently, so some
/// pixels on edges (and on the thin grid lines) differ. Flat areas match.
const EDGES_3D: Limits = Limits { exact: 3, edge_fraction: 0.015, worst: 90 };

#[test]
fn a_display_list_in_a_target_matches_fatmap() {
    let Some(mut gpu) = renderer() else { return };
    let fonts = FontCollection::new();
    // the content of the target: UI drawn to a texture
    let mut inner = DisplayList::new();
    inner.rect(Rect::new(0.0, 0.0, 120.0, 80.0), 0.0, Fill::VerticalGradient(0xFF30_4060, 0xFF10_1820));
    inner.rect(Rect::new(10.0, 10.0, 50.0, 30.0), 6.0, Fill::Solid(0xFFE0_8030));
    inner.rect(Rect::new(40.0, 30.0, 70.0, 40.0), 0.0, Fill::Solid(0x8020_C0A0));
    inner.border(Rect::new(4.0, 4.0, 112.0, 72.0), 8.0, 2.0, 0xFFF0_F0F0);
    gpu.create_target("thumb", 120, 80).unwrap();
    gpu.render_to_target("thumb", &inner, &fonts, 1.0, 0xFF00_0000).unwrap();
    assert_eq!(gpu.target_size("thumb"), Some((120, 80)));

    // shown twice: as it is, and cut by a rounded clip
    let show = |image: Arc<Image>| {
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, 300.0, 120.0), 0.0, Fill::Solid(0xFF20_2428));
        dl.image(Rect::new(20.0, 20.0, 120.0, 80.0), image.clone());
        dl.push_clip(Rect::new(160.0, 20.0, 120.0, 80.0), 16.0);
        dl.image(Rect::new(160.0, 20.0, 120.0, 80.0), image);
        dl.pop_clip();
        dl
    };
    let mut inner_cpu = Surface::new(120, 80);
    FatmapRenderer::new(0).render(&inner, &fonts, &mut inner_cpu, 1.0, 0xFF00_0000);
    let want = cpu(&show(image_of(&inner_cpu)), 300, 120);
    let got = gpu.render_to_surface(&show(Arc::new(Image::target("thumb", 120, 80))), &fonts, 300, 120, 1.0, CLEAR).unwrap();
    // round corners differ a little (as in the `rounded` test), the rest is equal
    compare_surfaces("target-list", &want, &got, Limits { exact: 2, edge_fraction: 0.01, worst: 32 });
    // a list in a target is not a scene: the frame that shows it fills nothing
    assert_eq!(gpu.stats().target_fills, 0);

    // the texture keeps its content for later frames
    let got = gpu.render_to_surface(&framed(Arc::new(Image::target("thumb", 120, 80)), 120.0, 80.0), &fonts, 160, 120, 1.0, CLEAR).unwrap();
    compare_surfaces("target-list-framed", &cpu(&framed(image_of(&inner_cpu), 120.0, 80.0), 160, 120), &got, Limits { exact: 2, edge_fraction: 0.01, worst: 32 });

    // a target nothing ever filled shows nothing, and does not fail
    gpu.destroy_target("thumb");
    assert_eq!(gpu.target_size("thumb"), None);
    let mut never = DisplayList::new();
    never.rect(Rect::new(0.0, 0.0, 160.0, 120.0), 0.0, Fill::Solid(0xFF18_1A1E));
    let want = cpu(&never, 160, 120);
    never.image(Rect::new(20.0, 20.0, 120.0, 80.0), Arc::new(Image::target("nobody-fills-me", 120, 80)));
    let got = gpu.render_to_surface(&never, &fonts, 160, 120, 1.0, CLEAR).unwrap();
    compare_surfaces("target-empty", &want, &got, Limits { exact: 0, edge_fraction: 0.0, worst: 0 });
}

#[test]
fn mesh3d_matches_soft3d() {
    let Some(mut gpu) = renderer() else { return };
    let fonts = FontCollection::new();
    for (name, ortho) in [("mesh3d-perspective", false), ("mesh3d-ortho", true)] {
        let s = scene(320.0 / 240.0, 0.6, ortho);
        gpu.set_target_scene("view", s.clone());
        let got = gpu.render_to_surface(&framed(Arc::new(Image::target("view", 320, 240)), 320.0, 240.0), &fonts, 360, 280, 1.0, CLEAR).unwrap();
        assert_eq!(gpu.stats().target_fills, 1);
        let want = cpu(&framed(soft(&s, 320, 240), 320.0, 240.0), 360, 280);
        compare_surfaces(name, &want, &got, EDGES_3D);
    }
}

/// Lines one pixel wide in `color` on black, 256 x 256 pixels.
fn thin_lines(color: u32) -> DisplayList {
    let mut dl = DisplayList::new();
    for i in 0..128 {
        dl.rect(Rect::new(i as f32 * 2.0, 0.0, 1.0, 256.0), 0.0, Fill::Solid(color));
    }
    dl
}

#[test]
fn a_target_shown_smaller_is_read_from_its_mipmaps() {
    let Some(mut gpu) = renderer() else { return };
    let fonts = FontCollection::new();
    gpu.create_target("lines", 256, 256).unwrap();
    gpu.render_to_target("lines", &thin_lines(0xFFFF_FFFF), &fonts, 1.0, 0xFF00_0000).unwrap();
    // at a fifth of its size, also half transparent and inside a turn that animates
    let show = |image: Arc<Image>| {
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, 220.0, 80.0), 0.0, Fill::Solid(0xFF18_1A1E));
        dl.image(Rect::new(10.0, 10.0, 51.0, 51.0), image.clone());
        dl.image_with_opacity(Rect::new(70.0, 10.0, 51.0, 51.0), image.clone(), 0.5);
        let (s, c) = (0.5f32 * 0.2, 0.866f32 * 0.2); // 30 degrees, a fifth of the size
        dl.push_transform([c, s, -s, c, 170.0, 10.0], true);
        dl.image(Rect::new(0.0, 0.0, 256.0, 256.0), image);
        dl.pop_transform();
        dl
    };
    let gray = |picture: &Surface, x: u32, y: u32| {
        let p = picture.pixel(x, y);
        ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF)
    };
    let mut lines = Surface::new(256, 256);
    FatmapRenderer::new(0).render(&thin_lines(0xFFFF_FFFF), &fonts, &mut lines, 1.0, 0xFF00_0000);
    let want = cpu(&show(image_of(&lines)), 220, 80);
    let got = gpu.render_to_surface(&show(Arc::new(Image::target("lines", 256, 256))), &fonts, 220, 80, 1.0, CLEAR).unwrap();
    compare_surfaces("target-mipmaps", &want, &got, Limits { exact: 6, edge_fraction: 0.05, worst: 140 });
    // an even gray: without mipmaps most lines are skipped and stripes show
    for (x, y) in [(15, 15), (30, 40), (55, 20), (42, 33), (165, 40), (175, 55), (170, 30)] {
        let (r, g, b) = gray(&got, x, y);
        assert!((0x78..=0x88).contains(&r) && (r, g) == (g, b), "an even gray at {x},{y}: {r:#x} {g:#x} {b:#x}");
    }
    // half transparent over the dark background
    let (r, _, _) = gray(&got, 95, 35);
    assert!((0x44..=0x54).contains(&r), "{r:#x}");

    // new content: the mipmaps are made again
    gpu.render_to_target("lines", &thin_lines(0xFFFF_0000), &fonts, 1.0, 0xFF00_0000).unwrap();
    let got = gpu.render_to_surface(&show(Arc::new(Image::target("lines", 256, 256))), &fonts, 220, 80, 1.0, CLEAR).unwrap();
    let (r, g, b) = gray(&got, 30, 40);
    assert!((0x78..=0x88).contains(&r) && g == 0 && b == 0, "red lines: {r:#x} {g:#x} {b:#x}");

    // shown at its size the target is read as it is, line for line
    let mut dl = DisplayList::new();
    dl.image(Rect::new(0.0, 0.0, 256.0, 256.0), Arc::new(Image::target("lines", 256, 256)));
    let got = gpu.render_to_surface(&dl, &fonts, 256, 256, 1.0, CLEAR).unwrap();
    assert_eq!((got.pixel(100, 100), got.pixel(101, 100)), (0xFFFF_0000, 0xFF00_0000));
}

#[test]
fn a_target_resizes_and_idle_frames_do_no_target_work() {
    let Some(mut gpu) = renderer() else { return };
    let fonts = FontCollection::new();
    let s = scene(200.0 / 150.0, 0.2, false);
    gpu.set_target_scene("view", s.clone());
    let small = framed(Arc::new(Image::target("view", 200, 150)), 200.0, 150.0);
    let first = gpu.render_to_surface(&small, &fonts, 240, 190, 1.0, CLEAR).unwrap();
    assert_eq!((gpu.stats().target_fills, gpu.target_size("view")), (1, Some((200, 150))));
    compare_surfaces("target-small", &cpu(&framed(soft(&s, 200, 150), 200.0, 150.0), 240, 190), &first, EDGES_3D);

    // idle: nothing is dirty, so the scene is not drawn again; the picture stays
    for _ in 0..3 {
        let again = gpu.render_to_surface(&small, &fonts, 240, 190, 1.0, CLEAR).unwrap();
        assert_eq!(gpu.stats().target_fills, 0, "an idle frame fills no target");
        compare_surfaces("target-idle", &first, &again, Limits { exact: 0, edge_fraction: 0.0, worst: 0 });
    }
    // dirty again: one fill
    gpu.mark_target_dirty("view");
    gpu.draw_offscreen(&small, &fonts, 240, 190, 1.0, CLEAR, false).unwrap();
    assert_eq!(gpu.stats().target_fills, 1);
    // a dirty target that no frame shows costs nothing
    gpu.mark_target_dirty("view");
    gpu.draw_offscreen(&DisplayList::new(), &fonts, 240, 190, 1.0, CLEAR, false).unwrap();
    assert_eq!(gpu.stats().target_fills, 0);

    // a new size: the frame makes the texture again and the scene fills it
    let s = scene(420.0 / 260.0, 0.2, false);
    gpu.set_target_scene("view", s.clone());
    let large = framed(Arc::new(Image::target("view", 420, 260)), 420.0, 260.0);
    let got = gpu.render_to_surface(&large, &fonts, 460, 300, 1.0, CLEAR).unwrap();
    assert_eq!((gpu.stats().target_fills, gpu.target_size("view")), (1, Some((420, 260))));
    compare_surfaces("target-large", &cpu(&framed(soft(&s, 420, 260), 420.0, 260.0), 460, 300), &got, EDGES_3D);
    // and smaller again, next to a second target with another size
    let (s1, s2) = (scene(100.0 / 90.0, 1.2, true), scene(300.0 / 200.0, 0.2, false));
    gpu.set_target_scene("view", s1.clone());
    gpu.set_target_scene("other", s2.clone());
    let both = |view: Arc<Image>, other: Arc<Image>| {
        let mut dl = DisplayList::new();
        dl.image(Rect::new(0.0, 0.0, 100.0, 90.0), view);
        dl.image(Rect::new(100.0, 0.0, 300.0, 200.0), other);
        dl
    };
    let list = both(Arc::new(Image::target("view", 100, 90)), Arc::new(Image::target("other", 300, 200)));
    let got = gpu.render_to_surface(&list, &fonts, 400, 200, 1.0, CLEAR).unwrap();
    assert_eq!(gpu.stats().target_fills, 2);
    assert_eq!((gpu.target_size("view"), gpu.target_size("other")), (Some((100, 90)), Some((300, 200))));
    compare_surfaces("target-two", &cpu(&both(soft(&s1, 100, 90), soft(&s2, 300, 200)), 400, 200), &got, EDGES_3D);
}
