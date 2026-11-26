//! Shared by the integration tests: make a renderer (or skip), and compare
//! a GPU image with fatmap's image of the same display list.
#![allow(dead_code)]

use rf_render::{DisplayList, FatmapRenderer, Surface};
use rf_text::FontCollection;
use rf_vulkan::{VulkanOptions, VulkanRenderer};
use std::path::PathBuf;

/// A renderer, or `None` (with a note) on a machine without a usable Vulkan GPU.
pub fn renderer() -> Option<VulkanRenderer> {
    match VulkanRenderer::new(&VulkanOptions::default()) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("SKIPPED: no Vulkan device ({e})");
            None
        }
    }
}

pub fn out_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/gpu")
}

/// How much the GPU image may differ from fatmap's.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Largest channel difference allowed away from antialiased edges.
    pub exact: u32,
    /// Part of all pixels (0..1) that may differ by more than `exact`:
    /// pixels on antialiased edges.
    pub edge_fraction: f64,
    /// No pixel may differ by more than this.
    pub worst: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Difference {
    pub worst: u32,
    /// Pixels that differ by more than `Limits::exact`.
    pub edge_pixels: usize,
    pub pixels: usize,
}

/// Largest channel difference per pixel. Both images are premultiplied.
fn differences(a: &Surface, b: &Surface) -> Vec<u32> {
    assert_eq!((a.width(), a.height()), (b.width(), b.height()));
    let channel = |p: u32, q: u32, shift: u32| ((p >> shift) & 0xFF).abs_diff((q >> shift) & 0xFF);
    a.rows().zip(b.rows()).flat_map(|(ra, rb)| ra.iter().zip(rb).map(move |(&p, &q)| (0..4).map(|c| channel(p, q, c * 8)).max().unwrap())).collect()
}

/// Render `list` with fatmap and with Vulkan and check the images agree
/// within `limits`. On failure (or always, with `RF_GPU_KEEP=1`) both images
/// and a difference image (white = differs a lot) go to `out/gpu/`.
#[allow(clippy::too_many_arguments)]
pub fn compare(
    gpu: &mut VulkanRenderer,
    name: &str,
    list: &DisplayList,
    fonts: &FontCollection,
    width: u32,
    height: u32,
    scale: f32,
    limits: Limits,
) -> Difference {
    compare_on(gpu, name, list, fonts, width, height, scale, CLEAR, limits).0
}

/// [`compare`] on a target cleared to `clear` (straight 0xAARRGGBB). Also
/// returns the Vulkan image.
#[allow(clippy::too_many_arguments)]
pub fn compare_on(
    gpu: &mut VulkanRenderer,
    name: &str,
    list: &DisplayList,
    fonts: &FontCollection,
    width: u32,
    height: u32,
    scale: f32,
    clear: u32,
    limits: Limits,
) -> (Difference, Surface) {
    let mut want = Surface::new(width, height);
    FatmapRenderer::new(0).render(list, fonts, &mut want, scale, clear);
    let got = gpu.render_to_surface(list, fonts, width, height, scale, clear).expect("vulkan render");
    (compare_surfaces(name, &want, &got, limits), got)
}

/// The background of the pictures `compare` makes.
pub const CLEAR: u32 = 0xFF20_2428;

/// Check that `got` (the GPU's picture) agrees with `want` (the CPU's)
/// within `limits`. Images are written as described at `compare`.
pub fn compare_surfaces(name: &str, want: &Surface, got: &Surface, limits: Limits) -> Difference {
    let (width, height) = (want.width(), want.height());
    let diff = differences(want, got);
    let d = Difference {
        worst: diff.iter().copied().max().unwrap_or(0),
        edge_pixels: diff.iter().filter(|&&v| v > limits.exact).count(),
        pixels: diff.len(),
    };
    let allowed = (limits.edge_fraction * d.pixels as f64).ceil() as usize;
    eprintln!("{name}: worst {} | {} of {} pixels differ by more than {} (allowed {allowed})", d.worst, d.edge_pixels, d.pixels, limits.exact);
    let failed = d.worst > limits.worst || d.edge_pixels > allowed;
    if failed || std::env::var("RF_GPU_KEEP").is_ok() {
        let dir = out_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let mut image = Surface::new(width, height);
        let (pixels, stride) = image.pixels_mut();
        for (row, values) in pixels.chunks_mut(stride as usize).zip(diff.chunks(width as usize)) {
            for (p, v) in row.iter_mut().zip(values) {
                let g = (v * 8).min(255); // amplified so small differences show
                *p = 0xFF00_0000 | g << 16 | g << 8 | g;
            }
        }
        want.write_png(&dir.join(format!("{name}-fatmap.png"))).unwrap();
        got.write_png(&dir.join(format!("{name}-vulkan.png"))).unwrap();
        image.write_png(&dir.join(format!("{name}-diff.png"))).unwrap();
    }
    assert!(!failed, "{name}: Vulkan differs from fatmap: {d:?}, limits {limits:?}. Images are in out/gpu/.");
    d
}
