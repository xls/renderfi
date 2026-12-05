//! The glass material on the GPU (`Cmd::Glass`, see `crate::glass`).
//!
//! A glass is one effect instance ([`KIND_GLASS`]) in the open pass, drawn
//! by the shader variant of the effect instances. It adds no pass of its
//! own: like a backdrop it reads a copy of what the pass drew so far and
//! the filtered copy (`Builder::backdrop_source`, shared with
//! `Cmd::Backdrop`: the same cut of the pass, the same blur passes, the
//! same kept textures while nothing behind the glass changes).
//!
//! The instance's `rect` is the box of all shapes. `uv[0]` is the index
//! of its parameters in the clip table, `uv[1]` its flags (`FLAG_MATRIX`).
//! The parameters:
//! - the entry of a `KIND_LAYER` instance: where the filtered copy
//!   (`u_color`) and the plain copy (`u_mask`) are read;
//! - with `FLAG_MATRIX`, the colour matrix;
//! - one entry with the numbers of the glass: `bounds` = refraction (a
//!   part of real glass), edge, dispersion, thickness; `round` = the tint
//!   (r g b, strength); `local` = adapt, highlight, shade, merge;
//!   `transform` = the light in the plane (x, y), the number of shapes,
//!   the profile (`Profile::code`); `offset` (the shader's `rest.x`) = the
//!   specular of the flat top; `round_space` = the light in 3D (x y z);
//! - one entry per shape: `bounds` = x0 y0 x1 y1, `round` = the radii
//!   (top left, top right, bottom right, bottom left).
//!
//! A profile with [`ProfileSettings::glass_reduced`] (`Low`) draws no
//! dispersion (one read of the backdrop per pixel, not three) and blurs
//! from a picture halved once more.
//!
//! [`ProfileSettings::glass_reduced`]: super::ProfileSettings::glass_reduced

use super::layers::{FLAG_MATRIX, page};
use super::{Builder, Clip, Effect, Instance, KIND_LOCAL, Space, UNTINTED, device_box};
use crate::effect_cpu::backdrop_rect;
use crate::glass::Glass;
use rf_text::FontCollection;

/// A glass (see the module text): `u_color` is the filtered copy of what
/// is below, `u_mask` the plain copy.
pub const KIND_GLASS: u32 = 11;

/// The largest standard deviation of a blur pass for a reduced glass.
const REDUCED_SIGMA: f32 = 2.0;

impl Builder {
    /// `Cmd::Glass`. `off` moves it (logical pixels).
    #[inline(never)]
    pub(super) fn glass(&mut self, glass: &Glass, off: (f32, f32), fonts: &FontCollection, scale: f32) {
        self.keep.passing();
        let (group, space) = self.top();
        if space == Space::Hidden {
            return;
        }
        let clip = self.clips[group];
        let flat = space == Space::Device;
        let shapes = glass.boxes(off, scale);
        let Some(r) = shapes.iter().map(|s| [s[0], s[1], s[2], s[3]]).reduce(|a, b| super::grown(&a, &b)) else { return };
        let numbers = glass.numbers(scale, !self.settings.glass_reduced);
        // (a smooth union reaches a little out of the shapes, and an edge
        // inside a pixel covers a part of the pixel next to it)
        let room = numbers.merge * 0.25 + 1.0;
        let r = [r[0] - room, r[1] - room, r[2] + room, r[3] + room];
        // how long a logical pixel is on screen
        let s = if flat {
            scale
        } else {
            let (sx, sy) = clip.scale_at((r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5);
            scale * sx.max(sy)
        };
        let corner = device_box(&r, &clip);
        let Some(region) = backdrop_rect(corner, clip.bounds) else { return };
        // (a filter graph in the glass's filter starts at the corner of its box)
        let corner_at = [corner[0] - region[0] as f32, corner[1] - region[1] as f32];
        let sigma = self.settings.blur_sigma;
        if self.settings.glass_reduced {
            self.settings.blur_sigma = sigma.min(REDUCED_SIGMA);
        }
        let source = self.backdrop_source(region, s, &glass.filter, glass.cache, corner_at, fonts);
        self.settings.blur_sigma = sigma;
        let Some((behind, pic, pending)) = source else { return };
        let (x0, y0) = (region[0] as f32, region[1] as f32);
        let f = pic.factor();
        if self.clips.len() + 3 + shapes.len() > u16::MAX as usize {
            return;
        }
        let Some(param) = self.params([f, f, -x0 * f, -y0 * f], pic.texels(), [1.0, 1.0, -x0, -y0], behind.texels(), pending.as_ref()) else { return };
        self.placed(param, pic.at, behind.at);
        let zero = Clip { bounds: [0.0; 4], round: [0.0; 4], local: [0.0; 4], transform: [0.0; 4], offset: [0.0; 2], radius: 0.0, transformed: 0.0, round_space: [0.0; 4], round_offset: [0.0; 2], perspective: [0.0; 2], cut: [0.0; 4] };
        let n = &numbers;
        self.clips.push(Clip {
            bounds: [n.refraction, n.edge, n.dispersion, n.thickness],
            round: n.tint,
            local: [n.adapt, n.highlight, n.shade, n.merge],
            transform: [n.light[0], n.light[1], shapes.len() as f32, n.profile.code()],
            offset: [n.flat, 0.0],
            round_space: [n.light3[0], n.light3[1], n.light3[2], 0.0],
            ..zero
        });
        for b in &shapes {
            self.clips.push(Clip { bounds: [b[0], b[1], b[2], b[3]], round: [b[4], b[5], b[6], b[7]], ..zero });
        }
        self.fx.glass += 1;
        let flags = if pending.is_some() { FLAG_MATRIX } else { 0 };
        let local = if flat { 0 } else { KIND_LOCAL };
        let instance = Instance { rect: r, color0: UNTINTED, kind: KIND_GLASS | local, uv: [param, flags], ..Instance::default() };
        self.push_effect(instance, page(pic.slot), page(behind.slot), Effect::Replace);
    }
}
