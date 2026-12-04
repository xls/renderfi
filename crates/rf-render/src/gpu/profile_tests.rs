//! Device profiles: which one a device gets, what each sets, who goes
//! first (the app's options before the profile), and what the knobs of
//! `Low` do to a frame.

use super::*;
use crate::effect::{FilterOp, filter};
use crate::styled::Radii;
use std::sync::Arc;

const MB: usize = 1 << 20;
const GB: u64 = 1 << 30;

#[test]
fn a_device_gets_its_profile_from_its_memory() {
    use DeviceProfile::*;
    // nothing known: a builder without a device
    assert_eq!(DeviceProfile::detect(None, None), Normal);
    // phones: "2 GB", "3 GB", "4 GB", "8 GB" (what they report)
    assert_eq!(DeviceProfile::detect(None, Some(GB * 19 / 10)), Low);
    assert_eq!(DeviceProfile::detect(Some(GB * 2), Some(GB * 28 / 10)), Low);
    assert_eq!(DeviceProfile::detect(Some(GB * 2), Some(GB * 37 / 10)), Normal);
    assert_eq!(DeviceProfile::detect(Some(GB * 5), Some(GB * 75 / 10)), Normal);
    // a small GPU in a large machine
    assert_eq!(DeviceProfile::detect(Some(GB / 2), Some(16 * GB)), Low);
    // a desktop: 16 GB and a video card with 8 GB; the same with a GPU of unknown size
    assert_eq!(DeviceProfile::detect(Some(8 * GB), Some(16 * GB)), High);
    assert_eq!(DeviceProfile::detect(None, Some(16 * GB)), Normal);
    for (name, profile) in [("low", Low), ("Normal", Normal), (" high ", High)] {
        assert_eq!(DeviceProfile::parse(name), Some(profile));
        assert_eq!(DeviceProfile::parse(profile.name()), Some(profile));
    }
    assert_eq!(DeviceProfile::parse("fast"), None);
}

#[test]
fn each_profile_has_its_budgets() {
    let low = DeviceProfile::Low.settings(Some(2 * GB));
    let normal = DeviceProfile::Normal.settings(Some(2 * GB));
    let high = DeviceProfile::High.settings(Some(8 * GB));
    // pictures: a part of the GPU's memory, inside limits
    assert_eq!((low.picture_budget, normal.picture_budget, high.picture_budget), (64 * MB, 128 * MB, 1024 * MB));
    assert_eq!(DeviceProfile::Low.settings(Some(GB / 2)).picture_budget, 32 * MB);
    assert_eq!(DeviceProfile::Low.settings(Some(64 * GB)).picture_budget, 96 * MB);
    assert_eq!(DeviceProfile::Normal.settings(Some(64 * GB)).picture_budget, 512 * MB);
    assert_eq!(DeviceProfile::Normal.settings(None).picture_budget, PICTURE_BUDGET);
    assert_eq!((low.atlas_budget, normal.atlas_budget, high.atlas_budget), (40 * MB, 64 * MB, 128 * MB));
    assert_eq!((low.layer_budget, normal.layer_budget, high.layer_budget), (48 * MB, 256 * MB, 512 * MB));
    // `Low` has 3D scenes without multisampling and a cap on animations
    // (and a reduced glass: see `low_draws_the_glass_with_less_work`);
    // the two knobs that change other UI pixels are the same in every profile
    assert_eq!((low.scene_samples, low.picture_density, low.blur_sigma, low.max_frame_rate), (1, f32::INFINITY, 4.0, Some(60)));
    for s in [normal, high] {
        assert_eq!((s.scene_samples, s.picture_density, s.blur_sigma, s.max_frame_rate), (4, f32::INFINITY, 4.0, None));
    }
    assert!(low.describe().starts_with("profile low: pictures 64 MB"), "{}", low.describe());
}

/// (No test sets the environment: other tests run at the same time.)
#[test]
fn the_options_of_the_app_go_before_the_profile() {
    if DeviceProfile::from_env().is_some() {
        return; // the variable names the profile where the app does not
    }
    // the profile comes from the memory when the app names none
    let open = BuilderOptions::default();
    assert_eq!(ProfileSettings::resolve(&open, Some(8 * GB), Some(16 * GB)).profile, DeviceProfile::High);
    assert_eq!(ProfileSettings::resolve(&open, None, Some(2 * GB)).profile, DeviceProfile::Low);
    assert_eq!(ProfileSettings::resolve(&open, None, None).profile, DeviceProfile::Normal);
    // the app's profile, and its own numbers over the profile's
    let options = BuilderOptions { profile: Some(DeviceProfile::Low), picture_budget: Some(200 * MB), blur_sigma: Some(2.0), picture_density: Some(2.0), ..Default::default() };
    let s = ProfileSettings::resolve(&options, Some(8 * GB), Some(16 * GB));
    assert_eq!((s.profile, s.picture_budget, s.blur_sigma), (DeviceProfile::Low, 200 * MB, 2.0));
    assert_eq!((s.atlas_budget, s.layer_budget, s.picture_density, s.scene_samples), (40 * MB, 48 * MB, 2.0, 1));
    // a builder has what was resolved
    let b = Builder::new(options);
    assert_eq!(b.settings().profile, DeviceProfile::Low);
    assert_eq!(Builder::new(BuilderOptions::default()).settings().profile, DeviceProfile::Normal);
    // numbers out of range are brought in
    let odd = BuilderOptions { blur_sigma: Some(0.1), picture_density: Some(0.0), scene_samples: Some(0), ..Default::default() };
    let s = ProfileSettings::resolve(&odd, None, None);
    assert_eq!((s.blur_sigma, s.picture_density, s.scene_samples), (1.0, f32::INFINITY, 1));
}

fn blurred(sigma: f32) -> DisplayList {
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 400.0, 300.0), 0.0, Fill::Solid(0xFF10_2030));
    dl.backdrop(Rect::new(20.0, 20.0, 256.0, 128.0), Radii::ZERO, filter([FilterOp::Blur(sigma)]), None);
    dl
}

#[test]
fn a_smaller_blur_sigma_blurs_a_smaller_picture() {
    let none = rf_text::FontCollection::new();
    let build = |profile: DeviceProfile, blur_sigma: Option<f32>, sigma: f32| {
        let mut b = Builder::new(BuilderOptions { profile: Some(profile), blur_sigma, ..Default::default() });
        b.build(&blurred(sigma), &none, 400, 300, 1.0);
        (b.stats().effect_passes, b.stats().effect_texels)
    };
    // sigma 6: halved once (3 texels), then across and down: 3 passes, in every profile
    let normal = build(DeviceProfile::Normal, None, 6.0);
    assert_eq!(normal.0, 3);
    assert_eq!(build(DeviceProfile::High, None, 6.0), normal);
    assert_eq!(build(DeviceProfile::Low, None, 6.0), normal);
    // at most 2 texels: halved twice (1.5 texels): one more small pass, and fewer texels in all
    // (counted as the sizes of the pool textures, which are multiples of 64)
    let small = build(DeviceProfile::Normal, Some(2.0), 6.0);
    assert_eq!(small.0, 4);
    assert!(small.1 < normal.1, "{small:?} against {normal:?}");
    // a small blur is the same (2 texels or less needs no halving)
    assert_eq!(build(DeviceProfile::Normal, Some(2.0), 1.5), build(DeviceProfile::Normal, None, 1.5));
}

#[test]
fn a_picture_density_keeps_large_pictures_smaller() {
    let none = rf_text::FontCollection::new();
    let photo = Arc::new(crate::Image::new(600, 300, vec![0xFF40_80C0; 600 * 300]));
    let icon = Arc::new(crate::Image::new(48, 48, vec![0xFFC0_8040; 48 * 48]));
    let mut dl = DisplayList::new();
    dl.image(Rect::new(10.0, 10.0, 200.0, 100.0), photo);
    dl.image(Rect::new(10.0, 120.0, 16.0, 16.0), icon);
    // a display with three pixels per pixel
    let build = |picture_density: Option<f32>, scale: f32| {
        let mut b = Builder::new(BuilderOptions { profile: Some(DeviceProfile::Low), picture_density, ..Default::default() });
        b.build(&dl, &none, 660, 420, scale);
        let f = b.frame();
        let sprites: Vec<(u32, [f32; 4])> = f.instances.iter().filter(|i| i.kind & 0xFF == KIND_COLOR).map(|i| (i.kind, i.rect)).collect();
        let uploaded: u32 = b.atlas().pages().iter().filter_map(|p| p.dirty()).map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum();
        (sprites, uploaded, f.batches.iter().any(|b| b.transformed))
    };
    let (normal, normal_texels, turned) = build(None, 3.0);
    // every profile: the photo with the pixels of the screen (600 x 300), on the pixel grid
    // (four tiles: a large picture is cut at 510 pixels across and 254 down)
    let tiles = [[30.0, 30.0, 540.0, 284.0], [540.0, 30.0, 630.0, 284.0], [30.0, 284.0, 540.0, 330.0], [540.0, 284.0, 630.0, 330.0]].map(|r| (KIND_COLOR, r));
    assert_eq!((&normal[..4], normal[4]), (&tiles[..], (KIND_COLOR, [30.0, 360.0, 78.0, 408.0])));
    assert!(!turned);
    let (low, low_texels, turned) = build(Some(2.0), 3.0);
    // a density of 2: two thirds of it (400 x 200), stretched by a group of its own; the icon as it was
    assert_eq!(low, [(KIND_COLOR | KIND_LOCAL, [0.0, 0.0, 400.0, 200.0]), (KIND_COLOR, [30.0, 360.0, 78.0, 408.0])]);
    assert!(turned && low_texels < normal_texels * 6 / 10, "{low_texels} against {normal_texels} texels");
    // on a display with two pixels per pixel nothing changes
    assert_eq!(build(Some(2.0), 2.0).0, build(None, 2.0).0);
}

#[test]
fn low_draws_the_glass_with_less_work() {
    use crate::glass::{Glass, GlassShape};
    assert!(DeviceProfile::Low.settings(None).glass_reduced);
    assert!(!DeviceProfile::Normal.settings(None).glass_reduced && !DeviceProfile::High.settings(None).glass_reduced);
    assert!(DeviceProfile::Low.settings(None).describe().contains("glass reduced") && DeviceProfile::Normal.settings(None).describe().contains("glass full"));
    let none = rf_text::FontCollection::new();
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 400.0, 300.0), 0.0, crate::Fill::VerticalGradient(0xFFFF_0000, 0xFF00_00FF));
    dl.glass(Glass { shapes: vec![GlassShape { rect: Rect::new(20.0, 20.0, 256.0, 128.0), radii: [24.0; 4] }], filter: filter([FilterOp::Blur(6.0)]), dispersion: 0.3, ..Glass::default() });
    // the dispersion the shader gets, the passes of the blur and their texels, the glasses
    let build = |profile: DeviceProfile, glass_reduced: Option<bool>| {
        let mut b = Builder::new(BuilderOptions { profile: Some(profile), glass_reduced, ..Default::default() });
        b.build(&dl, &none, 400, 300, 1.0);
        let f = b.frame();
        let glass = f.instances.iter().find(|i| i.kind & 0xFF == KIND_GLASS).expect("the glass instance");
        let numbers = f.clips[glass.uv[0] as usize + 1];
        (numbers.bounds[2], b.stats().effect_passes, b.stats().effect_texels, b.stats().glass, b.settings().blur_sigma)
    };
    // the full glass: sigma 6 is halved once, then blurred across and down
    let normal = build(DeviceProfile::Normal, None);
    assert_eq!((normal.0, normal.1, normal.3), (0.3, 3, 1));
    assert_eq!(build(DeviceProfile::High, None), normal);
    // `Low`: no dispersion, and the blur from a picture halved once more:
    // one more small pass, fewer texels in all. Only for the glass: the
    // blur of other effects is as before.
    let low = build(DeviceProfile::Low, None);
    assert_eq!((low.0, low.1, low.3, low.4), (0.0, 4, 1, 4.0));
    assert!(low.2 < normal.2, "{low:?} against {normal:?}");
    // the app decides before the profile
    assert_eq!(build(DeviceProfile::Low, Some(false)), normal);
    assert_eq!(build(DeviceProfile::Normal, Some(true)), low);
}
