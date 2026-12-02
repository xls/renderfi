//! 3D transforms in the builder (`Cmd::PushTransform3d`, CSS `perspective`,
//! `rotateX`, `transform-style`, `backface-visibility`).
//!
//! What is drawn lies in a plane. A 4 x 4 matrix puts the plane into space
//! and the eye sees it with perspective. For the plane z = 0 that is a
//! 3 x 3 matrix (a homography, see [`crate::effect::Homography`]):
//!
//! ```text
//! x' = a x + c y + e      y' = b x + d y + f      w = g x + h y + i
//! the point on screen is (x'/w, y'/w)
//! ```
//!
//! A group's [`Clip`] entry holds it: `transform` (a b c d), `offset` (e f),
//! `perspective` (g h) and `transformed` (i). With g = h = 0 and i = 1 it is
//! a 2D transform and nothing here is used.
//!
//! - The builder keeps the 4 x 4 matrices of the open `PushTransform3d`s
//!   ([`Plane`]). A push with `flatten: false` that sits directly inside
//!   another one (no clip, layer or 2D transform between them) multiplies
//!   the parent's whole matrix: the two share one 3D space (CSS
//!   `preserve-3d`). Every other push starts from the flat plane of what is
//!   around it. This is the rule of the CPU renderer (`fatmap.rs`).
//! - A result without perspective takes the 2D path: the same instances as
//!   `PushTransform`.
//! - With perspective, shapes are instances in local pixels (`KIND_LOCAL`)
//!   and the shaders do the rest. The vertex shader gives each corner its
//!   `w`, so the GPU cuts what is behind the eye. The fragment shader maps
//!   each pixel back to local pixels through the inverse matrix, so edges
//!   stay sharp and textures are read with correct perspective.
//! - Glyphs and paths are the untransformed sprites read through the
//!   matrix, gray (`Space::Projective`, or `Space::Animating` while the
//!   transform animates).
//! - The matrix is scaled so that i is 1 or -1. i is negative when the
//!   point (0, 0) of the local pixels is behind the eye. That is common: a
//!   card far from the window's corner that turns around its own middle.
//!
//! # Limits
//!
//! - The device box of a shape with a corner behind the eye is not known:
//!   such a shape is never culled, and a clip pushed there cuts by its
//!   local rectangle only (exact for what is in the same group).
//! - A rounded clip pushed inside a group with perspective keeps its round
//!   corners for what is in that group and in 2D transforms inside it. A
//!   further `PushTransform3d` with perspective inside it sees the clip as
//!   its bounding box.
//! - The renderer does not sort by depth: list order is paint order.
//!
//! # Cuts
//!
//! A `PushTransform3d` with a `cut` shows only a part of its plane (planes
//! of one 3D space that cross, see `crate::bsp`). The lines of the cut are
//! turned into lines of device pixels when the group opens. They sit in a
//! clip table entry of their own (four lines: `bounds`, `round`, `local`,
//! `transform`), and the group's entry has the index of that entry in
//! `cut`. Every group opened inside takes the lines over. The fragment
//! shader tests the middle of the pixel against each line: in or out, no
//! soft edge, so the two parts of a plane meet with no gap. A group with a
//! cut always has a transform for the shaders (the identity when it has
//! none), because only the shader for transforms reads the clip table.

use super::{Builder, Clip, EVERYTHING, Space, bounding_box};
use super::boxes::ZERO;
use crate::effect::{self, Cut, Homography, MAX_CUT, Matrix3d, NO_CUT};
use crate::{IDENTITY, Transform, invert, is_axis_aligned, mul};

/// An open `PushTransform3d`.
pub(super) struct Plane {
    /// Local pixels inside the push to device pixels, not made flat.
    matrix: Matrix3d,
    /// `Builder::open_transforms.len()` and `Builder::clip_stack.len()`
    /// right after the push: a child is directly inside while both are the same.
    transforms: usize,
    clips: usize,
}

impl Clip {
    /// The transform has perspective.
    #[inline(always)]
    pub(super) fn is_projective(&self) -> bool {
        self.perspective != [0.0; 2]
    }

    /// Local to device pixels.
    pub(super) fn homography(&self) -> Homography {
        let (t, o, p) = (self.transform, self.offset, self.perspective);
        [t[0], t[1], p[0], t[2], t[3], p[1], o[0], o[1], if self.transformed == 0.0 { 1.0 } else { self.transformed }]
    }

    /// How long one local pixel across and one down are on screen, at the
    /// local point (x, y). The same everywhere without perspective.
    pub(super) fn scale_at(&self, x: f32, y: f32) -> (f32, f32) {
        let t = self.transform;
        if !self.is_projective() {
            return (t[0].hypot(t[1]), t[2].hypot(t[3]));
        }
        let h = self.homography();
        let (px, py, w) = effect::homography_point(&h, x, y);
        if w <= 1e-6 {
            return (1.0, 1.0); // behind the eye: no size makes sense
        }
        // how the point on screen (u, v) moves with x and with y
        let (u, v) = (px / w, py / w);
        ((h[0] - u * h[2]).hypot(h[1] - v * h[2]) / w, (h[3] - u * h[5]).hypot(h[4] - v * h[5]) / w)
    }
}

/// The smallest upright rectangle around `r` after `h`. `EVERYTHING` when a
/// corner is behind the eye: the picture can reach anywhere then.
#[cold]
pub(super) fn projected_box(r: &[f32; 4], h: &Homography) -> [f32; 4] {
    let mut b = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    for (x, y) in [(r[0], r[1]), (r[2], r[1]), (r[0], r[3]), (r[2], r[3])] {
        let Some((x, y)) = effect::map_point3d(h, x, y) else { return EVERYTHING };
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    b
}

impl Builder {
    /// `Cmd::PushTransform3d`. `off` moves the commands (logical pixels),
    /// as in `walk`. Kept out of `walk`, so that loop stays small.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_3d(&mut self, matrix: &Matrix3d, flatten: bool, backface_hidden: bool, animating: bool, cut: Option<&Cut>, off: (f32, f32), scale: f32) {
        self.keep.space();
        match effect::to_2d(matrix) {
            // a 2D matrix that no 3D parent can tilt: the 2D way
            Some(t) if cut.is_none() && !backface_hidden && (flatten || self.planes.is_empty()) => self.open_2d(&t, animating, off, scale),
            _ => {
                self.push_3d(matrix, flatten, backface_hidden, animating, off, scale);
                if let Some(cut) = cut {
                    self.cut_group(cut, scale);
                }
            }
        }
    }

    /// Cut the group that was just opened (`Cmd::PushTransform3d::cut`):
    /// the lines of `cut` are in the logical pixels inside the push.
    #[cold]
    fn cut_group(&mut self, cut: &Cut, scale: f32) {
        let (group, space) = self.top();
        if space == Space::Hidden {
            return;
        }
        let mut clip = self.clips[group];
        // the lines of the cuts around it come first
        let (mut lines, mut count) = ([NO_CUT; MAX_CUT], 0);
        if clip.cut[0] != 0.0 {
            let above = &self.clips[clip.cut[0] as usize];
            for l in [above.bounds, above.round, above.local, above.transform] {
                if [l[0], l[1], l[2]] != NO_CUT {
                    lines[count] = [l[0], l[1], l[2]];
                    count += 1;
                }
            }
        }
        // (the group's local pixels are the logical ones times the scale)
        let own = cut.map(|l| if l == NO_CUT { l } else { [l[0], l[1], l[2] * scale] });
        effect::device_cut(&clip.homography(), &own, &mut lines, &mut count);
        if count == 0 {
            return;
        }
        let at = self.clips.len();
        let top = self.clip_stack.last_mut().expect("the group was just opened");
        // the shaders pack the index of an entry with a transform into 16 bits
        if at >= 1 << 16 {
            top.1 = Space::Hidden;
            return;
        }
        // An entry of its own for the group, with a transform: the shader
        // for transforms is the one that reads the lines.
        *top = (at as u32, if space == Space::Device { Space::Fixed } else { space });
        // (the last two numbers of `cut` stay: see `Clip::cut`)
        clip.cut[0] = (at + 1) as f32;
        if clip.transformed == 0.0 {
            clip.transformed = 1.0;
        }
        self.clips.push(clip);
        let line = |i: usize| [lines[i][0], lines[i][1], lines[i][2], 0.0];
        self.clips.push(Clip { bounds: line(0), round: line(1), local: line(2), transform: line(3), ..ZERO });
    }

    /// A `PushTransform3d` that is not plain 2D.
    fn push_3d(&mut self, matrix: &Matrix3d, flatten: bool, backface_hidden: bool, animating: bool, off: (f32, f32), scale: f32) {
        self.open_transforms.push(None);
        let (group, space) = self.top();
        let parent = self.clips[group];
        // the matrix between local pixels (logical pixels times the scale)
        let to_pixels = effect::scale3d(scale, scale, scale);
        let from_pixels = effect::scale3d(1.0 / scale, 1.0 / scale, 1.0 / scale);
        let own = effect::mul3d(&to_pixels, &effect::mul3d(&effect::translate3d(off.0, off.1, 0.0), &effect::mul3d(matrix, &from_pixels)));
        // directly inside a 3D parent, and not made flat: one space with it
        let shared = self.planes.last().filter(|p| !flatten && p.transforms + 1 == self.open_transforms.len() && p.clips == self.clip_stack.len());
        let (total, relative) = match shared {
            Some(plane) => (effect::mul3d(&plane.matrix, &own), None),
            None => (effect::mul3d(&effect::homography_matrix(&parent.homography()), &own), Some(effect::homography(&own))),
        };
        let h = effect::homography(&total);
        let shows = space != Space::Hidden && h.iter().all(|v| v.is_finite()) && effect::invert_homography(&h).is_some() && !(backface_hidden && effect::faces_away(&h));
        if shows {
            self.push_homography(h, relative.as_ref().and_then(effect::homography_to_2d), animating);
        } else {
            self.push_hidden();
        }
        self.planes.push(Plane { matrix: total, transforms: self.open_transforms.len(), clips: self.clip_stack.len() });
    }

    /// A transform was closed (it is already taken off `open_transforms`):
    /// forget its plane, if it was a `PushTransform3d` with one.
    #[cold]
    pub(super) fn pop_plane(&mut self) {
        if self.planes.last().is_some_and(|p| p.transforms == self.open_transforms.len() + 1) {
            self.planes.pop();
        }
    }

    /// A 2D transform (device pixels) pushed inside a group with perspective.
    #[inline(never)]
    pub(super) fn push_inside_perspective(&mut self, t: &Transform, animating: bool) {
        let parent = self.clips[self.top().0];
        self.push_homography(effect::mul_homography(&parent.homography(), &effect::homography_from_2d(t)), Some(*t), animating);
    }

    /// For a rounded clip pushed inside the transform group `parent`: the
    /// transform from device pixels to the clip's pixels (the group's local
    /// ones). With perspective there is none: the radius gets a minus sign
    /// and the shader starts from the local pixels (see `Clip::radius`).
    #[inline(never)]
    pub(super) fn round_back(&self, parent: &Clip, radius: &mut f32) -> Transform {
        if parent.is_projective() {
            *radius = -*radius;
            return IDENTITY;
        }
        invert(&parent.matrix()).unwrap_or(IDENTITY)
    }

    /// A group in which nothing shows.
    fn push_hidden(&mut self) {
        self.transform_depth += 1;
        self.clip_stack.push((self.top().0 as u32, Space::Hidden));
    }

    /// Open the group whose local pixels reach the device pixels through
    /// `h`. `relative`: the 2D transform from the new local pixels to the
    /// parent group's, when there is one.
    fn push_homography(&mut self, mut h: Homography, relative: Option<Transform>, animating: bool) {
        let (group, space) = self.top();
        let parent = self.clips[group];
        if !parent.is_projective()
            && let Some(flat) = effect::homography_to_2d(&h)
        {
            if h[8] <= 0.0 {
                return self.push_hidden(); // all of the plane is behind the eye
            }
            // no perspective: the 2D way, with the transform from the parent's pixels
            let relative = if parent.transformed == 0.0 { Some(flat) } else { invert(&parent.matrix()).map(|back| mul(&back, &flat)) };
            return match relative {
                Some(t) => self.push_device_transform(&t, animating),
                None => self.push_hidden(),
            };
        }
        // the shaders pack the index of an entry with a transform into 16 bits
        if space == Space::Hidden || self.clips.len() >= 1 << 16 {
            return self.push_hidden();
        }
        // i is 1 or -1 (or tiny: never 0, which says "no transform")
        let i = h[8].abs();
        if i > 1e-6 {
            h = h.map(|v| v / i);
        } else {
            h[8] = 1e-6;
        }
        let mut clip = Clip { local: EVERYTHING, transform: [h[0], h[1], h[3], h[4]], offset: [h[6], h[7]], perspective: [h[2], h[5]], transformed: h[8], ..parent };
        match relative {
            Some(t) => {
                // rectangles of the parent's pixels stay rectangles here
                if parent.transformed != 0.0
                    && let Some(back) = invert(&t).filter(|_| is_axis_aligned(&t))
                {
                    clip.local = bounding_box(&parent.local, &back);
                }
                if parent.radius < 0.0 {
                    // the rounded clip is reached from the local pixels: one step more
                    let round = mul(&[parent.round_space[0], parent.round_space[1], parent.round_space[2], parent.round_space[3], parent.round_offset[0], parent.round_offset[1]], &t);
                    (clip.round_space, clip.round_offset) = ([round[0], round[1], round[2], round[3]], [round[4], round[5]]);
                }
            }
            // no 2D transform leads back to the rounded clip: it stays a plain box (`bounds`)
            None if parent.radius < 0.0 => {
                (clip.round, clip.radius) = (EVERYTHING, 0.0);
                (clip.round_space, clip.round_offset) = ([IDENTITY[0], IDENTITY[1], IDENTITY[2], IDENTITY[3]], [0.0; 2]);
            }
            None => {}
        }
        if clip.radius < 0.0 && !clip.is_projective() {
            // the perspective is gone again (two that undo each other): the
            // 2D code below this group does not follow such a clip
            (clip.round, clip.radius) = (EVERYTHING, 0.0);
        }
        self.transform_depth += 1;
        let space = if animating || space == Space::Animating { Space::Animating } else { Space::Projective };
        self.clip_stack.push((self.clips.len() as u32, space));
        self.clips.push(clip);
    }
}
