//! The memory counters of the Vulkan backend: what a renderer allocates
//! shows in `gpu/vulkan/*`, and goes away with it. One test, so that no
//! other renderer in this binary changes the counters meanwhile.

use rf_render::{DisplayList, Fill, Image, Rect};
use rf_text::FontCollection;
use rf_util::mem::Usage;
use rf_vulkan::{VulkanOptions, VulkanRenderer};
use std::sync::Arc;

fn bytes(u: &Usage, category: &str) -> (u64, u64) {
    u.get(category).map_or((0, 0), |e| (e.bytes, e.count))
}

#[test]
fn gpu_memory_is_counted_and_given_back() {
    // (someone looks: the GPU builder reports its atlas too)
    let before = Usage::globals();
    let fonts = FontCollection::new();
    let image = Arc::new(Image::new(64, 64, vec![0xFF33_6699; 64 * 64]));
    for round in 0..3 {
        let Ok(mut gpu) = VulkanRenderer::new(&VulkanOptions::default()) else {
            eprintln!("SKIPPED: no Vulkan device");
            return;
        };
        let mut list = DisplayList::new();
        list.rect(Rect::new(0.0, 0.0, 256.0, 256.0), 4.0, Fill::Solid(0xFF18_1A1E));
        list.image(Rect::new(10.0, 10.0, 64.0, 64.0), image.clone());
        for _ in 0..3 {
            gpu.render_to_surface(&list, &fonts, 256, 256, 1.0, 0xFF00_0000).unwrap();
        }
        let during = Usage::globals();
        let (images, buffers) = (bytes(&during, "gpu/vulkan/images"), bytes(&during, "gpu/vulkan/buffers"));
        assert!(images.0 >= 256 * 256 * 4 && images.1 > 0, "round {round}: {}", during.summary());
        assert!(buffers.0 > 0 && buffers.1 > 0, "{}", during.summary());
        assert!(bytes(&during, "images/atlas pages (cpu copy)").0 > 0, "{}", during.summary());
        drop(gpu);
        let after = Usage::globals();
        for category in ["gpu/vulkan/images", "gpu/vulkan/buffers", "images/atlas pages (cpu copy)", "text/glyph sprites (gpu)", "gpu/sprite tables"] {
            assert_eq!(bytes(&after, category), bytes(&before, category), "round {round}: {category} left over");
        }
    }
}
