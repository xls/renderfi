//! Device profiles: how much memory and work the GPU renderer may use on
//! this device.
//!
//! A renderer picks one of three profiles when it is made
//! ([`DeviceProfile::detect`]), from the memory of the machine and of the
//! GPU. The profile sets the knobs of [`ProfileSettings`]: the budgets of
//! the atlas, of pictures and of kept layers, the samples of 3D scenes
//! and the cap on the frame rate. docs/device-profiles.md has the table.
//!
//! Who decides, the strongest first:
//! 1. the app: [`BuilderOptions::profile`] and the option of each knob;
//! 2. the environment: `RF_DEVICE_PROFILE=low|normal|high`, and a variable
//!    for each knob (`RF_PICTURE_BUDGET_MB`, ...);
//! 3. the device (`detect`).
//!
//! The three draw the same UI pixels: they differ in budgets. `Low` also
//! draws 3D scenes without multisampling, caps animations at 60 frames a
//! second and draws the glass material with less work
//! ([`ProfileSettings::glass_reduced`]: no dispersion, a smaller blur). Two more knobs change pixels, and no profile turns
//! them: `picture_density` and `blur_sigma`. They were measured (see
//! docs/perf-log.md): the first saves memory and costs GPU time, the
//! second saved no time on the GPU it was measured on. An app that needs
//! what they give sets them.
//!
//! [`BuilderOptions::profile`]: super::BuilderOptions::profile

use super::BuilderOptions;

const MB: usize = 1 << 20;
const GB: u64 = 1 << 30;

/// One of three sets of defaults: see the module text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DeviceProfile {
    /// A phone or a tablet with 3 GB of memory or less, or a GPU with
    /// less than 1 GB: small budgets, 3D scenes with one sample,
    /// animations at 60 frames a second at most.
    Low,
    /// Everything else, and what a builder without a device has.
    #[default]
    Normal,
    /// 12 GB of memory or more and a GPU with 4 GB or more: larger
    /// budgets, the same pixels.
    High,
}

impl DeviceProfile {
    /// From a name: `low`, `normal` or `high` (the values of
    /// `RF_DEVICE_PROFILE`).
    pub fn parse(name: &str) -> Option<DeviceProfile> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "low" => DeviceProfile::Low,
            "normal" | "default" => DeviceProfile::Normal,
            "high" => DeviceProfile::High,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            DeviceProfile::Low => "low",
            DeviceProfile::Normal => "normal",
            DeviceProfile::High => "high",
        }
    }

    /// `RF_DEVICE_PROFILE`, if it is set to a profile's name.
    pub fn from_env() -> Option<DeviceProfile> {
        rf_util::env::parsed("RF_DEVICE_PROFILE", DeviceProfile::parse)
    }

    /// The profile for a device with `gpu_memory` bytes for the GPU
    /// (`Device::memory`: the working set Metal recommends, the heaps of
    /// a Vulkan device, the budget of a Direct3D adapter) and
    /// `system_memory` bytes in the machine (`rf_util::mem::physical_memory`).
    /// `None`: not known. With neither known the profile is `Normal`.
    ///
    /// A device sold with "3 GB" reports about 2.8 GB and one with "4 GB"
    /// about 3.7 GB: the line for `Low` is 3.5 GB.
    pub fn detect(gpu_memory: Option<u64>, system_memory: Option<u64>) -> DeviceProfile {
        let low = system_memory.is_some_and(|m| m < 7 * GB / 2) || gpu_memory.is_some_and(|m| m < GB);
        let high = system_memory.is_some_and(|m| m >= 12 * GB) && gpu_memory.is_some_and(|m| m >= 4 * GB);
        match (low, high) {
            (true, _) => DeviceProfile::Low,
            (false, true) => DeviceProfile::High,
            _ => DeviceProfile::Normal,
        }
    }

    /// The defaults of this profile on a GPU with `gpu_memory` bytes
    /// (`None`: not known).
    pub fn settings(self, gpu_memory: Option<u64>) -> ProfileSettings {
        // (the atlas keeps the pixels a second time on the CPU: a budget
        // of pictures costs twice its bytes)
        let share = |part: u64, low: usize, high: usize, unknown: usize| gpu_memory.map_or(unknown, |m| ((m / part) as usize).clamp(low, high));
        match self {
            DeviceProfile::Low => ProfileSettings {
                profile: self,
                picture_budget: share(32, 32 * MB, 96 * MB, 48 * MB),
                // (a page of coverage that grew to twice its side, 16 MB,
                // a page of color, 16 MB, and a page of sprites that live
                // for one frame. With less the page of coverage cannot
                // grow, and the glyphs of a screen are in two pages: a
                // draw call for each change of page.)
                atlas_budget: 40 * MB,
                layer_budget: 48 * MB,
                scene_samples: 1,
                // (as the other profiles: see the two fields for what was measured)
                picture_density: f32::INFINITY,
                blur_sigma: 4.0,
                glass_reduced: true,
                max_frame_rate: Some(60),
            },
            DeviceProfile::Normal => ProfileSettings {
                profile: self,
                picture_budget: gpu_memory.map_or(super::PICTURE_BUDGET, super::picture_budget_for),
                atlas_budget: 64 * MB,
                layer_budget: 256 * MB,
                scene_samples: 4,
                picture_density: f32::INFINITY,
                blur_sigma: 4.0,
                glass_reduced: false,
                max_frame_rate: None,
            },
            DeviceProfile::High => ProfileSettings {
                profile: self,
                picture_budget: share(8, 128 * MB, 1024 * MB, 256 * MB),
                atlas_budget: 128 * MB,
                layer_budget: 512 * MB,
                scene_samples: 4,
                picture_density: f32::INFINITY,
                blur_sigma: 4.0,
                glass_reduced: false,
                max_frame_rate: None,
            },
        }
    }
}

/// The knobs a profile sets. A renderer says what it uses
/// (`GpuRenderer::profile_settings`).
///
/// The first three and `scene_samples`, `picture_density` and `blur_sigma`
/// are used by the renderer itself. `max_frame_rate` is for the frame
/// clock above it, which the renderer does not know (rf-app sets its cap
/// from it).
///
/// The image cache of the UI (decoded pictures) is not here: the UI
/// picks that budget itself from the memory of the device
/// (`Ui::set_image_budget` changes it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProfileSettings {
    /// The profile these settings started from.
    pub profile: DeviceProfile,
    /// Bytes of atlas pages that pictures may take
    /// ([`BuilderOptions::picture_budget`]). `RF_PICTURE_BUDGET_MB`.
    pub picture_budget: usize,
    /// Bytes of atlas pages of glyphs and paths before they are dropped
    /// and drawn again ([`BuilderOptions::atlas_budget`]).
    /// `RF_ATLAS_BUDGET_MB`.
    pub atlas_budget: usize,
    /// Bytes of the textures kept layers may hold
    /// ([`BuilderOptions::layer_budget`]). `RF_LAYER_BUDGET_MB`.
    pub layer_budget: usize,
    /// The most samples per pixel of a 3D scene (`Scene3d::samples`): 4,
    /// or 1 for no multisampling. `RF_SCENE_SAMPLES`.
    pub scene_samples: u8,
    /// The most device pixels per logical pixel a large picture is kept
    /// at. On a display with three pixels per pixel and a density of 2, a
    /// photo is scaled to two thirds of its size on screen and the GPU
    /// stretches it: less than half the memory, a little softer.
    /// Infinite (every profile): every picture has the pixels of the
    /// screen. Pictures of less than 256 x 256 device pixels (icons)
    /// always have. It saves memory and costs GPU time: a stretched
    /// picture is drawn by the shader for transforms (a feed of photos
    /// took 141 and then 241 microseconds of GPU time a frame), so it is
    /// for an app that is short of memory. `RF_PICTURE_DENSITY`.
    pub picture_density: f32,
    /// The largest standard deviation, in texels, of one pass of a blur
    /// (`filter: blur()`, `backdrop-filter`, a drop shadow). A blur is
    /// done on a picture halved until its deviation is at most this. 4:
    /// the picture the CPU renderer makes. 2: halved once more, a quarter
    /// of the texels in the blur's passes and half the reads per texel,
    /// one more small pass, and a blur that is a little less smooth.
    /// Every profile has 4: with 2 the GPU time that was measured stayed
    /// the same (the passes of a blur are small already).
    /// `RF_BLUR_SIGMA`.
    pub blur_sigma: f32,
    /// The glass material (`Cmd::Glass`, CSS `material: liquid-glass`)
    /// is drawn with less work: no dispersion (one read of the backdrop
    /// for a pixel of the rim, not three), and its blur from a picture
    /// halved once more (a `blur_sigma` of 2 at most, for the glass
    /// only). The shape, the refraction, the tint and the highlight stay.
    /// True for `Low`. `RF_GLASS_REDUCED` (0 or 1).
    pub glass_reduced: bool,
    /// The most frames per second for frames that only an animation asks
    /// for (rf-app's frame clock; input is never held back). `None`: every
    /// frame of the display. `RF_MAX_FPS` (read by rf-app).
    pub max_frame_rate: Option<u32>,
}

impl super::Builder {
    /// The budgets and the quality this builder works with.
    pub fn settings(&self) -> ProfileSettings {
        self.settings
    }
}

impl ProfileSettings {
    /// The settings of a renderer: what the app set in `options`, else
    /// the environment, else the profile's defaults. (As everywhere in
    /// renderfi, the API goes before the variable.)
    ///
    /// The profile is `options.profile`, else `RF_DEVICE_PROFILE`, else
    /// the one detected from the two memory sizes (`Normal` when both are
    /// not known: a builder without a device).
    pub fn resolve(options: &BuilderOptions, gpu_memory: Option<u64>, system_memory: Option<u64>) -> ProfileSettings {
        let profile = options.profile.or_else(DeviceProfile::from_env).unwrap_or_else(|| DeviceProfile::detect(gpu_memory, system_memory));
        let mut s = profile.settings(gpu_memory);
        let megabytes = |mb: Option<usize>| mb.map(|mb| mb.saturating_mul(MB));
        s.picture_budget = options.picture_budget.or_else(|| megabytes(rf_util::env::number("RF_PICTURE_BUDGET_MB"))).unwrap_or(s.picture_budget);
        s.atlas_budget = options.atlas_budget.or_else(|| megabytes(rf_util::env::number("RF_ATLAS_BUDGET_MB"))).unwrap_or(s.atlas_budget);
        s.layer_budget = options.layer_budget.or_else(|| megabytes(rf_util::env::number("RF_LAYER_BUDGET_MB"))).unwrap_or(s.layer_budget);
        s.scene_samples = options.scene_samples.or_else(|| rf_util::env::number("RF_SCENE_SAMPLES")).unwrap_or(s.scene_samples).max(1);
        let density = options.picture_density.or_else(|| rf_util::env::number("RF_PICTURE_DENSITY")).unwrap_or(s.picture_density);
        // (0 or less: no limit)
        s.picture_density = if density > 0.0 { density.max(0.25) } else { f32::INFINITY };
        let sigma = options.blur_sigma.or_else(|| rf_util::env::number("RF_BLUR_SIGMA")).unwrap_or(s.blur_sigma);
        s.blur_sigma = if sigma.is_finite() { sigma.clamp(1.0, 4.0) } else { 4.0 };
        s.glass_reduced = options.glass_reduced.or_else(|| rf_util::env::flag("RF_GLASS_REDUCED")).unwrap_or(s.glass_reduced);
        s
    }

    /// One line for a log: the profile and its numbers.
    pub fn describe(&self) -> String {
        let mb = |bytes: usize| bytes / MB;
        format!(
            "profile {}: pictures {} MB, glyphs and paths {} MB, kept layers {} MB, scene samples {}, picture density {}, blur sigma {}, glass {}, frame rate {}",
            self.profile.name(),
            mb(self.picture_budget),
            mb(self.atlas_budget),
            mb(self.layer_budget),
            self.scene_samples,
            if self.picture_density.is_finite() { format!("{}", self.picture_density) } else { "of the screen".to_string() },
            self.blur_sigma,
            if self.glass_reduced { "reduced" } else { "full" },
            self.max_frame_rate.map_or("of the display".to_string(), |f| format!("{f} at most")),
        )
    }
}
