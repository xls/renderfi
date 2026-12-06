//! The glass material ([`Cmd::Glass`](crate::Cmd::Glass)): a sheet of thick
//! glass over what is drawn so far, computed from the shape itself.
//!
//! This file is the definition, in plain Rust. The CPU renderer calls
//! [`render`], and the GPU shader (`glass` in `shaders/ui.frag`) does the
//! same steps for each pixel, so the two pictures can be compared.
//!
//! # The shape
//!
//! A glass is one or more rounded boxes ([`GlassShape`]). Each has a signed
//! distance to its edge (negative inside) and the direction that leads away
//! from it ([`box_field`]). The shapes of one glass are joined by a smooth
//! union ([`smooth_union`]): closer than [`Glass::merge`] they flow into
//! each other like drops of liquid. With `merge` 0 the union is plain.
//! Where two shapes flow together the union's number grows slower than a
//! distance; it is divided by its slope ([`field`]), so the edge is as
//! sharp there as anywhere.
//!
//! # The surface
//!
//! The glass is a slab, `thickness` pixels high in the middle. Its rim (the
//! bezel, `edge` pixels wide) is curved: `x` goes from 0 on the edge to 1
//! at `edge` pixels inside, and the height there is `thickness * h(x)`
//! ([`profile`]). The squircle (`h = (1 - (1 - x)^4)^(1/4)`, the default)
//! rises fast at the edge and is flat early; the circle is a quarter
//! circle; the concave profile is a bowl (high on the edge); the lip is a
//! squircle on the outside that turns into the bowl. Every profile ends
//! flat (slope 0) at `x = 1`, and from there on the top is flat.
//!
//! The slope of the surface is `s = h'(x) * thickness / edge`. The 3D
//! normal of the surface is `(s * n, 1)` made a unit vector, `n` the
//! direction away from the shape: the rim leans outward. With a smooth
//! union `n` is the direction of the union, so shapes that flow together
//! have one surface.
//!
//! # The rim
//!
//! Without an `edge` the rim comes from the shape ([`edge`]). On a capsule
//! or a circle (a bar, a search field, a round button) it is the band of
//! [`BAND`] pixels, or [`CAPSULE_BAND`] of the radius on a large one:
//! what is behind bends in one smooth arc toward the edge and the ends,
//! like water, and the middle is clear and straight. On a box whose corners are small next to
//! its side (a dialog, a menu, a sidebar) it is a thin band of [`BAND`]
//! pixels (at most a quarter of the side). Shapes between the two move
//! from one to the other. Without a `thickness` the lens is
//! [`LENS_PER_EDGE`] times as high as the rim is wide. (The squircle
//! of such a lens bends most next to the edge; the circle, a rod of glass,
//! bends what is behind it across the whole capsule.)
//!
//! A larger glass is not a wider lens: it is a deeper one. [`thickness`]
//! (a quarter of the shorter side, from 4 to 24 pixels) sets how far its
//! blur and its shadow grow ([`depth`]: the style side uses it).
//!
//! # Creases
//!
//! Inside a rounded box the direction away from the edge jumps where two
//! sides are as near: on a line from the center of each corner's circle
//! inward. A rim wider than the corner's radius reaches that line, and a
//! bend or a light that follows the direction shows it as a sharp
//! diagonal (four of them make a diamond). Closer to the edge than the
//! radius the direction turns smoothly. So the rim, set or derived, is
//! never wider than the smallest corner of the shapes: a box with square
//! corners has no curved rim at all. A capsule's middle line is no crease
//! of this kind: the rim ends there, where the slope is 0.
//!
//! A rim much thinner than the glass is thick would fold: the read goes
//! back toward the edge, and the rim shows a mirrored band. `refraction`
//! is cut to the most that does not fold ([`fold_free`]), so no size and
//! no value folds.
//!
//! # What is behind the glass
//!
//! A glass with `stats` is measured when its backdrop is filtered anew:
//! [`stats`] reads the blurred backdrop at 8 x 8 points over the box of
//! its shapes and gives the mean luminance and its deviation (text and
//! pictures behind the glass vary, a plain page does not). The CPU
//! renderer measures its own pixels; a GPU draws one texel per glass into
//! a small texture in one pass after the others and copies that row back
//! a frame or two later, with no wait (`gpu/glass.rs`). The style side
//! makes the shadow and the light or dark tint from the numbers.
//!
//! A glass that spills also measures the colour around it
//! ([`spill_stats`]): reads of the blurred backdrop half the reach outside
//! the box of its shapes, the colourful ones counting the most. The style
//! side mixes the shadow of the glass toward that colour, so a red block
//! next to a sidebar tints the sidebar's shadow red. The GPU puts these
//! numbers in a second texel of the glass.
//!
//! # A pixel
//!
//! `d` is the distance to the edge and `n` the direction away from the
//! shape.
//!
//! 1. **Refraction**: a ray from the eye goes straight down into the glass
//!    and bends at the surface by Snell's law (index [`ETA`] = 1.5). It
//!    leaves the bottom `tan(angle in - angle out) * h * thickness` pixels
//!    further inside ([`bent`]), times `refraction` (0 to 1) and times
//!    [`taper`] (the slope `s` is tapered too), so the bend ends with no
//!    kink at the end of the rim. The
//!    flat middle is clear; the rim shows what is further inside,
//!    pressed together toward the edge.
//! 2. **Dispersion**: blue bends more than red, as in real glass: red
//!    reads with the index `1.5 * (1 - SPREAD * dispersion)`, blue with
//!    `1.5 * (1 + SPREAD * dispersion)`.
//! 3. The backdrop that is read is the blurred one (the filter of the
//!    glass). A colour matrix at the end of the filter is applied now.
//! 4. **Tint**: the colour moves towards the tint by `tint alpha + adapt *
//!    |luminance - luminance of the tint|`. So a light tint is stronger
//!    over a dark backdrop: text on the glass keeps its contrast. The
//!    luminance is the one of the blurred backdrop at the pixel.
//! 5. **Shade**: the rim gets darker by `shade * tilt * (0.6 - 0.4 *
//!    facing)`, `tilt` being the sine of the angle of the surface and
//!    `facing` how much `n` points to the light. The side away from the
//!    light is the darkest: the glass looks thick.
//! 6. **Lights**: one key light, from `light` degrees around and `elevation`
//!    degrees above the surface. The specular is the Phong term
//!    `max(R.z, 0)^12` (R: the light reflected on the normal, z: toward
//!    the eye), less what the flat top reflects, so the middle stays
//!    clear; it fades as `(1 - x)^4` toward the end of the rim, so a rim
//!    as wide as the glass (a capsule) has no line of light across its
//!    middle. The rim is Schlick's Fresnel term `F0 + (1 - F0)(1 - N.z)^5`
//!    (F0 = 0.04) above the flat top's F0: the silhouette glows, most
//!    where it faces the light, less on the far side. Both are scaled by
//!    `highlight`. Their colour is white mixed with the blurred backdrop
//!    read along the normal ([`REFLECT`] times the thickness out), over
//!    white where it is transparent: the glass reflects what is around
//!    it. That is the same blurred picture,
//!    so a light that moves blurs nothing again. The bright rim blooms:
//!    a soft white [`bloom`] of [`BLOOM_LIGHT`] times `highlight` on the
//!    edge falls off as `(1 - t)^2` over a few pixels into the glass and
//!    half as far out of it ([`BLOOM_PER_EDGE`], [`BLOOM_WIDTH`]), as
//!    bright as the rim where it faces the light ([`rim_facing`]). Out of
//!    the shape the pixel moves toward white by it: the glass draws a few
//!    pixels around its shapes ([`Glass::bounds`]). It is in the same
//!    draw: no pass more.
//! 7. **Glow**: a touch lights the glass from inside ([`GlassGlow`]): the
//!    pixel gets [`GLOW_LIGHT`] times `strength * (1 - t^2)^2` of white,
//!    `t` being the distance to the glow's center over its radius
//!    ([`glow`]). It is strongest under the finger and ends at the
//!    radius. The style side makes the radius grow and the strength fade;
//!    the blurred backdrop stays as it is, so a glow blurs nothing again.
//! 8. **Spill**: the light of colourful content next to a large glass
//!    spills onto its rim (Apple: "light from colorful content nearby can
//!    subtly spill onto its surface"). The pixel reads the blurred
//!    backdrop [`SPILL_REACH`] thicknesses further out along `n` (outside
//!    the shape) and moves toward that colour by `spill * (1 - depth /
//!    reach)^2 * chroma` ([`spill_weight`]): `depth` is how far the pixel
//!    is inside the edge and `chroma` how colourful the colour is (the
//!    largest channel less the smallest). So a red block next to a sidebar
//!    tints its rim red, and a white or gray page tints nothing. Without a
//!    `spill` (auto) a glass spills [`SPILL_AUTO`] when its smallest shape
//!    is [`SPILL_SIZE`] or more on its shorter side, else nothing: a small
//!    button does not spill. The backdrop a glass reads is larger by the
//!    reach ([`Glass::reach`]), so the read stays in the filtered picture:
//!    no pass more, and the kept backdrop holds as before. The shadow gets
//!    the colour too, from [`spill_stats`] (see "What is behind the glass").
//! 9. **Presence**: `presence` (0 to 1) is how much of the glass there
//!    is, for a glass that comes and goes by bending the light instead of
//!    a fade (Apple: it "materializes"). It scales the refraction (and
//!    with it the dispersion), the tint, the shade, the lights and the
//!    glow, and the blur: the colour read is the plain backdrop mixed
//!    toward the filtered one by `presence`, at the same bent point. So at
//!    0 the pixel is the backdrop as it is. The blur is mixed, not made
//!    smaller: a blur radius that changes in every frame would filter the
//!    backdrop again in every frame, a mix reads the two copies the glass
//!    has anyway (the filtered one and the plain one for its edge), and
//!    the kept backdrop holds while the glass comes and goes. A blur
//!    mixed by half is not the half blur, but in motion the two look
//!    alike.
//! 10. The pixel is the result where the shape covers it, what was there
//!     elsewhere: the coverage is the part of the pixel inside the edge
//!     ([`half_plane_coverage`], in device pixels). On the rim and in its
//!     bloom, steps 1 to 6 are the mean of [`TAPS`] samples across the
//!     pixel (more where the lens presses much backdrop into it), so a
//!     curved rim has no stairs at 1x. Steps 1, 5 and 6 read
//!     the surface at the pixel's center, but never nearer the edge than
//!     [`FOOTPRINT`] (half a device pixel): so the steep last bit of the
//!     rim does not make stairs on the edge.

use crate::Rect;
use crate::effect::{ColorMatrix, Filter};
use crate::effect_cpu::{Edge, Pixels, bilinear, pack, unpack};

/// Most shapes in one glass. More are not drawn.
pub const MAX_SHAPES: usize = 16;
/// The index of refraction of the glass.
pub const ETA: f32 = 1.5;
/// How far the index of red and blue part at `dispersion` 1, as a part of
/// [`ETA`].
pub const SPREAD: f32 = 0.3;
/// The reflectance of glass seen straight on (Schlick's F0).
pub const F0: f32 = 0.04;
/// How far along the normal the reflection reads, in thicknesses.
pub const REFLECT: f32 = 2.0;
/// The strength of the specular next to the rim.
pub const SPECULAR: f32 = 0.8;
/// How much white a glow of `strength` 1 adds under its center.
pub const GLOW_LIGHT: f32 = 0.3;
/// The spill of a large glass without a `spill` (auto): see the module
/// text, step 8.
pub const SPILL_AUTO: f32 = 0.25;
/// The least shorter side (logical pixels) of the smallest shape of a
/// glass that spills without a `spill` (auto). Apple: large elements like
/// sidebars.
pub const SPILL_SIZE: f32 = 120.0;
/// How far outside its shape a glass reads the colour that spills onto
/// it, in thicknesses; also how far into the glass the spill reaches.
pub const SPILL_REACH: f32 = 2.0;
/// The reads of [`spill_stats`] along each side of the box.
pub const SPILL_READS: usize = 4;
/// The least `x` of the profile: the squircle's slope is endless on the
/// edge itself.
pub const MIN_X: f32 = 1e-3;
/// How many samples a pixel of the rim or of its bloom is the mean of,
/// spread across the pixel along the direction of the edge. The light of
/// the rim and the bend of the backdrop change within a pixel there: read
/// at its center alone, a pixel got the bright line of the rim or not,
/// and a hard edge of the backdrop pressed into the rim was read at one
/// point, so at 1x a curved edge showed stairs. The mean of the samples
/// is the box filter of the pixel, as the coverage of the edge is. The
/// flat middle has one sample. Where the lens presses more backdrop into
/// a pixel, the pixel has one sample for each device pixel of it, at most
/// [`MAX_TAPS`].
pub const TAPS: usize = 4;
/// The most samples a pixel of the rim has (see [`TAPS`]).
pub const MAX_TAPS: usize = 16;
/// How near the edge the light and the shade of the rim read the surface,
/// in device pixels. The rim is steepest in its outermost part, and the
/// Fresnel light there is a line thinner than a pixel: on a screen of
/// scale 1 a curved line of one pixel shows stairs even with
/// anti-aliasing. Read a device pixel inside, the line is softer and the
/// bloom ([`BLOOM_DEVICE`]) carries the bright rim. At 2x and 3x a device
/// pixel is a small part of the rim, and the look does not change much.
pub const LIGHT_FOOTPRINT: f32 = 1.0;
/// How near the edge the surface of a pixel is read, in device pixels.
/// The squircle is steep in the last part of a pixel next to the edge:
/// there the shade, the Fresnel rim and the bend change a lot. Read at
/// the pixel's center, a pixel on the edge got them or not by where its
/// center fell, and the edge had stairs. So each pixel nearer the edge
/// than this reads the surface here (the middle of a pixel that the
/// shape covers), and its coverage blends it: the edge is as smooth as
/// the one of a plain rounded box.
pub const FOOTPRINT: f32 = 0.5;
/// The least thickness of [`thickness`], in logical pixels.
pub const MIN_THICKNESS: f32 = 4.0;
/// The largest thickness of [`thickness`], in logical pixels.
pub const MAX_THICKNESS: f32 = 24.0;
/// The thickness of [`thickness`] is this part of the shorter side of the
/// smallest shape (then kept from [`MIN_THICKNESS`] to [`MAX_THICKNESS`]).
pub const THICKNESS_PER_SIDE: f32 = 0.25;
/// The derived rim of a large box with corners smaller than half its
/// side (a dialog, a menu, a sidebar), in logical pixels: a thin band.
pub const BAND: f32 = 12.0;
/// The derived rim of such a box is at most this part of its shorter side.
pub const BAND_PER_SIDE: f32 = 0.25;
/// How round a shape must be (its smallest radius over half its shorter
/// side) for its derived rim to grow toward the rim of a capsule
/// ([`CAPSULE_BAND`] of the radius): from the first number the rim moves
/// from [`BAND`] to it, at the second it is that rim. A capsule and a
/// circle are 1.
pub const ROUND: [f32; 2] = [0.6, 0.95];
/// The derived rim of a capsule or a circle is this part of its radius
/// when that is wider than [`BAND`]: a band that bends, with a clear
/// middle.
pub const CAPSULE_BAND: f32 = 0.35;
/// The derived height of the lens is this many times its rim (see
/// [`fold_free`]).
pub const LENS_PER_EDGE: f32 = 2.0;
/// How much white the bloom of the rim adds on the edge for `highlight` 1
/// (see the module text, step 6).
pub const BLOOM_LIGHT: f32 = 0.8;
/// How far the bloom reaches into the glass, in rims, kept in
/// [`BLOOM_WIDTH`] (logical pixels). Outside the edge it reaches half as
/// far.
pub const BLOOM_PER_EDGE: f32 = 0.2;
/// The least and the largest reach of the bloom into the glass, in
/// logical pixels.
pub const BLOOM_WIDTH: [f32; 2] = [1.5, 5.0];
/// The least reach of the bloom into the glass in device pixels (half of
/// it out of the glass). On a screen of scale 1 the bright line of the rim
/// is thinner than a pixel: a curved line of one pixel shows stairs even
/// with anti-aliasing. With a soft bloom of at least this many pixels the
/// rim reads as a smooth band; at 2x and 3x the bloom is wider anyway, so
/// the look of those screens does not change.
pub const BLOOM_DEVICE: f32 = 2.5;
/// The thickness the blur and the shadow of a glass are written for
/// (a bar some 48 pixels high): see [`depth`].
pub const REFERENCE_THICKNESS: f32 = 12.0;
/// The least and the largest [`depth`].
pub const DEPTH_RANGE: [f32; 2] = [0.8, 1.4];
/// The part of the largest bend that does not fold which a glass uses
/// (the rest is room for the samples of [`fold_free`]).
pub const FOLD_ROOM: f32 = 0.9;

/// The shape of the rim, seen in a cut through the glass. See the module
/// text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    /// `(1 - (1 - x)^4)^(1/4)`: fast up at the edge, flat early.
    #[default]
    Squircle,
    /// A quarter circle.
    Circle,
    /// A bowl: high on the edge, low inside.
    Concave,
    /// A squircle on the outside that turns into the bowl: a raised lip.
    Lip,
}

impl Profile {
    /// The number a GPU shader takes.
    pub fn code(self) -> f32 {
        match self {
            Profile::Squircle => 0.0,
            Profile::Circle => 1.0,
            Profile::Concave => 2.0,
            Profile::Lip => 3.0,
        }
    }
}

/// A glow inside a glass (a touch, see the module text, step 7), in the
/// logical pixels of the shapes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassGlow {
    /// The center: where the finger is.
    pub at: [f32; 2],
    /// How far it reaches: no light from this distance on.
    pub radius: f32,
    /// How strong it is at the center (0: none; 1: [`GLOW_LIGHT`] of
    /// white).
    pub strength: f32,
}

/// One rounded box of a glass, in logical pixels. The radii are the ones
/// of the top left, top right, bottom right and bottom left corner
/// (circles: an elliptic corner counts with its smaller radius).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassShape {
    pub rect: Rect,
    pub radii: [f32; 4],
}

/// A glass: see the module text. Lengths are logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Glass {
    /// The boxes. At most [`MAX_SHAPES`] are drawn.
    pub shapes: Vec<GlassShape>,
    /// Shapes closer than this flow together. 0: a plain union.
    pub merge: f32,
    /// The filter on the backdrop under the glass (a blur, a saturation).
    /// May be empty.
    pub filter: Filter,
    /// How much of the bend of real glass the rim has (0 to 1).
    pub refraction: f32,
    /// The width of the rim that bends (the bezel). `None`: derived from
    /// the shape (see the module text, "The rim").
    pub edge: Option<f32>,
    /// The shape of the rim.
    pub profile: Profile,
    /// How high the lens is. `None`: [`LENS_PER_EDGE`] times the rim.
    pub thickness: Option<f32>,
    /// How far red and blue part at the rim (0: not at all).
    pub dispersion: f32,
    /// The strength of the lights (0: none).
    pub highlight: f32,
    /// Where the light comes from, in degrees: 0 from the top, 90 from the
    /// right (the angles of a CSS gradient line).
    pub light: f32,
    /// How high the light is over the surface, in degrees (90: straight
    /// above).
    pub elevation: f32,
    /// The tint: straight alpha 0xAARRGGBB. The alpha is its strength.
    pub tint: u32,
    /// How much stronger the tint is where the backdrop's luminance is
    /// far from the tint's.
    pub adapt: f32,
    /// How dark the rim gets (thickness).
    pub shade: f32,
    /// As for [`Cmd::Backdrop`](crate::Cmd::Backdrop): a name under which
    /// a GPU keeps the filtered backdrop while nothing behind it changes.
    pub cache: Option<u64>,
    /// Measure the backdrop ([`stats`]) when it is filtered anew, and give
    /// the numbers back under the name `cache` (`take_glass_stats` of the
    /// renderers). Needs `cache`.
    pub stats: bool,
    /// A glow inside the glass (a touch). `None`: none.
    pub glow: Option<GlassGlow>,
    /// How much of the glass there is, 0 to 1 (see the module text, step
    /// 9): 0 draws the backdrop as it is.
    pub presence: f32,
    /// How much the colour next to the glass spills onto its rim and its
    /// shadow (0 to 1; see the module text, step 8). `None` (auto):
    /// [`SPILL_AUTO`] for a glass whose smallest shape is [`SPILL_SIZE`] or
    /// more on its shorter side, else 0.
    pub spill: Option<f32>,
}

impl Default for Glass {
    fn default() -> Glass {
        Glass {
            shapes: Vec::new(),
            merge: 0.0,
            filter: crate::effect::filter([]),
            refraction: 1.0,
            edge: None,
            profile: Profile::Squircle,
            thickness: None,
            dispersion: 0.15,
            highlight: 0.6,
            light: -45.0,
            elevation: 45.0,
            tint: 0,
            adapt: 0.0,
            shade: 0.25,
            cache: None,
            stats: false,
            glow: None,
            presence: 1.0,
            spill: None,
        }
    }
}

impl Glass {
    /// The box the glass can touch: the shapes, and the room a smooth
    /// union can add around them.
    pub fn bounds(&self) -> Rect {
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for s in self.shapes.iter().take(MAX_SHAPES) {
            b = [b[0].min(s.rect.x), b[1].min(s.rect.y), b[2].max(s.rect.x + s.rect.width), b[3].max(s.rect.y + s.rect.height)];
        }
        if b[0] >= b[2] || b[1] >= b[3] {
            return Rect::new(0.0, 0.0, 0.0, 0.0);
        }
        // (a smooth union reaches out, and so does the bloom of the rim)
        // (the bloom: at least `BLOOM_DEVICE` device pixels, which at a
        // scale under 1 is more logical pixels than the bloom has)
        let out = self.bloom()[1];
        let grow = if self.shapes.len() > 1 { self.merge.max(0.0) * 0.5 } else { 0.0 } + if out > 0.0 { out.max(BLOOM_DEVICE) } else { 0.0 };
        Rect::new(b[0] - grow, b[1] - grow, b[2] - b[0] + 2.0 * grow, b[3] - b[1] + 2.0 * grow)
    }

    /// The shorter side of the smallest shape (logical pixels), the
    /// height of the lens and the width of the rim.
    fn sizes(&self) -> (f32, f32, f32) {
        let (mut side, mut round, mut corner) = (f32::MAX, 1.0f32, f32::MAX);
        for s in self.shapes.iter().take(MAX_SHAPES) {
            let short = s.rect.width.min(s.rect.height).max(0.0);
            let radius = s.radii.iter().fold(f32::MAX, |a, r| a.min(r.clamp(0.0, short * 0.5)));
            side = side.min(short);
            corner = corner.min(radius);
            round = round.min(if short > 0.0 { radius / (short * 0.5) } else { 0.0 });
        }
        // the rim is never wider than the smallest corner: no crease (see
        // the module text, "Creases")
        let edge = self.edge.unwrap_or_else(|| edge(side, round)).max(0.0).min(corner);
        let thickness = self.thickness.unwrap_or(edge * LENS_PER_EDGE).max(0.0);
        (side, thickness, edge)
    }

    /// The bloom of the rim in logical pixels: how far it reaches into the
    /// glass and out of it (0 0 without light).
    fn bloom(&self) -> [f32; 2] {
        if self.highlight <= 0.0 || self.presence <= 0.0 || self.shapes.is_empty() {
            return [0.0; 2];
        }
        let edge = self.sizes().2;
        // (no rim, no bloom: a box with square corners)
        if edge <= 0.0 {
            return [0.0; 2];
        }
        let inside = (edge * BLOOM_PER_EDGE).clamp(BLOOM_WIDTH[0], BLOOM_WIDTH[1]);
        [inside, inside * 0.5]
    }

    /// How much colour spills onto the glass (0 to 1): [`Glass::spill`],
    /// or for auto [`SPILL_AUTO`] on a large glass and 0 on a small one.
    pub fn spill_amount(&self) -> f32 {
        let side = self.sizes().0;
        self.spill.unwrap_or(if (SPILL_SIZE..f32::MAX).contains(&side) { SPILL_AUTO } else { 0.0 }).clamp(0.0, 1.0)
    }

    /// How far outside its shapes the glass reads the backdrop (logical
    /// pixels): the reach of the spill, and the most a rim that bends
    /// outward (the bowl of `Concave` and `Lip`) reads out: at most the
    /// height of the lens. A renderer filters that much more of the
    /// backdrop, so every read is in the filtered picture and no read
    /// lands on its clamped border (the CPU and the GPU blur that border
    /// differently).
    pub fn reach(&self) -> f32 {
        if self.presence <= 0.0 || self.shapes.is_empty() {
            return 0.0;
        }
        let outward = match self.profile {
            Profile::Concave | Profile::Lip => self.sizes().1 * self.refraction.clamp(0.0, 1.0),
            Profile::Squircle | Profile::Circle => 0.0,
        };
        self.spill_reach().max(outward)
    }

    /// How far outside its shapes the glass reads the colour that spills
    /// onto it (logical pixels), 0 for a glass that does not spill.
    fn spill_reach(&self) -> f32 {
        if self.spill_amount() <= 0.0 || self.presence <= 0.0 {
            return 0.0;
        }
        SPILL_REACH * self.thickness.unwrap_or_else(|| thickness(self.sizes().0))
    }

    pub fn move_by(&mut self, dx: f32, dy: f32) {
        for s in &mut self.shapes {
            s.rect.x += dx;
            s.rect.y += dy;
        }
        if let Some(g) = &mut self.glow {
            g.at = [g.at[0] + dx, g.at[1] + dy];
        }
    }

    /// The numbers a renderer works with, for shapes moved by `off` and
    /// then `k` times as large (pixels per logical pixel), as
    /// [`Glass::boxes`]. `dispersion: false` leaves it out (a profile for
    /// small devices).
    pub fn numbers(&self, off: (f32, f32), k: f32, dispersion: bool) -> Numbers {
        let (_, thickness, edge) = self.sizes();
        let bloom = self.bloom();
        let dispersion = if dispersion { self.dispersion.clamp(0.0, 1.0) } else { 0.0 };
        // (blue bends the most: the rim must not fold for it)
        let most = fold_free(self.profile, if edge > 0.0 { thickness / edge } else { 0.0 }, ETA * (1.0 + SPREAD * dispersion));
        let (edge, thickness) = (edge * k, thickness * k);
        let (sin, cos) = self.light.to_radians().sin_cos();
        let (up, flat) = self.elevation.clamp(0.0, 90.0).to_radians().sin_cos();
        let presence = self.presence.clamp(0.0, 1.0);
        let ch = |shift: u32| ((self.tint >> shift) & 0xFF) as f32 / 255.0;
        Numbers {
            refraction: self.refraction.clamp(0.0, 1.0).min(most) * presence,
            edge,
            thickness,
            profile: self.profile,
            dispersion,
            tint: [ch(16), ch(8), ch(0), ch(24)],
            adapt: self.adapt.max(0.0),
            highlight: self.highlight.max(0.0) * presence,
            shade: self.shade.clamp(0.0, 1.0) * presence,
            merge: if self.shapes.len() > 1 { self.merge.max(0.0) * 2.0 * k } else { 0.0 },
            light: [sin, -cos],
            light3: [sin * flat, -cos * flat, up],
            flat: shine(up),
            glow: match self.glow {
                Some(g) if g.strength > 0.0 && g.radius > 0.0 && presence > 0.0 => [(g.at[0] + off.0) * k, (g.at[1] + off.1) * k, g.radius * k, g.strength * presence],
                _ => [0.0; 4],
            },
            presence,
            spill: [self.spill_amount() * presence, self.spill_reach() * k],
            reach: self.reach() * k,
            bloom: if bloom[0] > 0.0 {
                [BLOOM_LIGHT * self.highlight.max(0.0) * presence, (bloom[0] * k).max(BLOOM_DEVICE), (bloom[1] * k).max(BLOOM_DEVICE * 0.5)]
            } else {
                [0.0; 3]
            },
        }
    }

    /// The shapes as a renderer takes them, `k` times as large and moved
    /// by `off` (logical pixels): x0 y0 x1 y1 and the four radii, each
    /// radius at most half of the shorter side.
    pub fn boxes(&self, off: (f32, f32), k: f32) -> Vec<[f32; 8]> {
        self.shapes
            .iter()
            .take(MAX_SHAPES)
            .map(|s| {
                let (x, y) = ((s.rect.x + off.0) * k, (s.rect.y + off.1) * k);
                let (w, h) = (s.rect.width.max(0.0) * k, s.rect.height.max(0.0) * k);
                let most = w.min(h) * 0.5;
                let r = s.radii.map(|r| (r * k).clamp(0.0, most));
                [x, y, x + w, y + h, r[0], r[1], r[2], r[3]]
            })
            .collect()
    }
}

/// The reads of [`stats`] across and down: `STATS_GRID * STATS_GRID` reads.
pub const STATS_GRID: usize = 8;

/// What is behind a glass, in numbers (see [`stats`]): `key` is the
/// glass's [`Glass::cache`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassStats {
    pub key: u64,
    /// The mean luminance of the blurred backdrop (0 to 1).
    pub luminance: f32,
    /// How much it varies: the standard deviation of the luminance (0 to
    /// 0.5). Text and pictures behind the glass vary; a plain page does not.
    pub contrast: f32,
    /// The colour around the glass that spills onto its shadow (straight
    /// r g b, 0 to 1) and how colourful it is (0 to 1): see
    /// [`spill_stats`]. All 0 for a glass that does not spill.
    pub spill: [f32; 4],
}

/// The luminance of the blurred backdrop over the device box `rect` (x0
/// y0 x1 y1): its mean and its standard deviation, from a grid of
/// [`STATS_GRID`] x [`STATS_GRID`] reads at the centers of its cells.
/// `read` gives the filtered backdrop (premultiplied r g b a, 0 to 1) at a
/// device point, with the colour matrix applied. The GPU makes the same
/// numbers (`glass_stats` in `shaders/ui.frag`) and stores them in 8 bits:
/// the mean, and twice the deviation.
pub fn stats(rect: [f32; 4], read: impl Fn([f32; 2]) -> [f32; 4]) -> [f32; 2] {
    let (mut sum, mut sum2) = (0.0, 0.0);
    for j in 0..STATS_GRID {
        for i in 0..STATS_GRID {
            let t = [(i as f32 + 0.5) / STATS_GRID as f32, (j as f32 + 0.5) / STATS_GRID as f32];
            let c = read([rect[0] + (rect[2] - rect[0]) * t[0], rect[1] + (rect[3] - rect[1]) * t[1]]);
            let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            sum += l;
            sum2 += l * l;
        }
    }
    let n = (STATS_GRID * STATS_GRID) as f32;
    let mean = sum / n;
    [mean, (sum2 / n - mean * mean).max(0.0).sqrt()]
}

/// The shapes' box: the box that [`stats`] measures, in the pixels of the
/// shapes (without the room of a smooth union).
pub fn shapes_box(shapes: &[[f32; 8]]) -> Option<[f32; 4]> {
    shapes.iter().map(|s| [s[0], s[1], s[2], s[3]]).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

/// `c` (premultiplied r g b a, 0 to 1) through the colour matrix `m` at
/// the end of a glass's filter, if there is one.
pub fn through(c: [f32; 4], m: Option<&ColorMatrix>) -> [f32; 4] {
    match m {
        Some(m) => {
            let a = c[3];
            let s = if a > 0.0 { [(c[0] / a).min(1.0), (c[1] / a).min(1.0), (c[2] / a).min(1.0), a] } else { [0.0; 4] };
            let [r, g, b, a] = m.apply(s);
            [r * a, g * a, b * a, a]
        }
        None => c,
    }
}

/// How substantial a glass whose smallest shape has the shorter side
/// `side` (logical pixels) is, as a thickness for [`depth`]:
/// [`THICKNESS_PER_SIDE`] of the side, from [`MIN_THICKNESS`] to
/// [`MAX_THICKNESS`]. (The height of the lens is [`Glass::thickness`].)
pub fn thickness(side: f32) -> f32 {
    (side * THICKNESS_PER_SIDE).clamp(MIN_THICKNESS, MAX_THICKNESS)
}

/// The derived rim of a glass whose smallest shape has the shorter side
/// `side` and the roundness `round` (its smallest radius over half its
/// side, 0 to 1): a band of [`BAND`] pixels (at most [`BAND_PER_SIDE`] of
/// the side) on a box with small corners; on a capsule or a circle
/// [`CAPSULE_BAND`] of the radius where that is wider, reached between
/// [`ROUND`]`[0]` and `[1]`. (The glass then cuts it to its smallest
/// corner.)
pub fn edge(side: f32, round: f32) -> f32 {
    let band = BAND.min(side * BAND_PER_SIDE);
    let t = ((round - ROUND[0]) / (ROUND[1] - ROUND[0])).clamp(0.0, 1.0);
    let t = t * t * (3.0 - 2.0 * t);
    band + (round.clamp(0.0, 1.0) * side * 0.5 * CAPSULE_BAND - band).max(0.0) * t
}

/// How deep a glass of `thickness` (logical pixels) looks: the factor of
/// the blur of its backdrop and of its shadow. 1 at
/// [`REFERENCE_THICKNESS`], with the square root of the thickness, kept
/// in [`DEPTH_RANGE`]. A thick glass scatters the light more (a softer
/// blur) and stands higher over the page (a deeper shadow).
pub fn depth(thickness: f32) -> f32 {
    (thickness.max(0.0) / REFERENCE_THICKNESS).sqrt().clamp(DEPTH_RANGE[0], DEPTH_RANGE[1])
}

/// The largest `refraction` with which the rim of the profile `kind`
/// does not fold, for a glass `ratio` times as thick as its rim is wide
/// and the index `eta`, times [`FOLD_ROOM`]; at most 1.
///
/// A pixel `x` (in rims, 0 on the edge) reads the backdrop at `x + ratio *
/// refraction * g(x)`, with `g(x) = bent(ratio * h'(x)) * h(x)`. Where `g`
/// falls faster than `1 / (ratio * refraction)` the read goes back toward
/// the edge: the rim folds and shows a mirrored band. So the largest
/// refraction is `1 / (ratio * the steepest fall of g)`. The fall is
/// measured between samples that are dense near the edge, where it is
/// steep.
pub fn fold_free(kind: Profile, ratio: f32, eta: f32) -> f32 {
    const SAMPLES: usize = 96;
    if ratio <= 0.0 || kind == Profile::Concave {
        // (the bowl bends outward: it never folds)
        return 1.0;
    }
    let g = |x: f32| {
        let [h, dh] = profile(kind, x);
        bent(ratio * dh * taper(x), eta) * h * taper(x)
    };
    let (mut last_x, mut last) = (MIN_X, g(MIN_X));
    let mut steepest = 0.0f32;
    for i in 1..=SAMPLES {
        let t = i as f32 / SAMPLES as f32;
        let x = (t * t).max(MIN_X);
        // (the flat top bends nothing)
        let now = if i == SAMPLES { 0.0 } else { g(x) };
        if x > last_x {
            steepest = steepest.max((last - now) / (x - last_x));
        }
        (last_x, last) = (x, now);
    }
    (FOLD_ROOM / (steepest * ratio).max(1e-6)).min(1.0)
}

/// What a renderer needs of a [`Glass`], in the pixels of its shapes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Numbers {
    /// The part of the bend of real glass (0 to 1).
    pub refraction: f32,
    pub edge: f32,
    /// How high the glass is, in pixels.
    pub thickness: f32,
    pub profile: Profile,
    pub dispersion: f32,
    /// The tint: straight r g b and its strength.
    pub tint: [f32; 4],
    pub adapt: f32,
    pub highlight: f32,
    pub shade: f32,
    /// The reach of the smooth union (`k` of [`smooth_union`]): twice
    /// [`Glass::merge`], so two shapes join when the gap between them is
    /// less than `Glass::merge`.
    pub merge: f32,
    /// The unit vector that points to the light, in the plane (y goes
    /// down).
    pub light: [f32; 2],
    /// The unit vector that points to the light, in 3D (z toward the eye).
    pub light3: [f32; 3],
    /// The specular of the flat top ([`shine`] of the light's z).
    pub flat: f32,
    /// The glow: its center x y, its radius, its strength (all 0: none).
    pub glow: [f32; 4],
    /// How much of the glass there is (0 to 1). The refraction, the
    /// lights, the shade and the glow above are already scaled by it; the
    /// tint and the blur are scaled in [`pixel`].
    pub presence: f32,
    /// The spill: its strength (times the presence) and its reach in
    /// pixels (0 0: none). See the module text, step 8.
    pub spill: [f32; 2],
    /// How far outside the shapes the glass reads, in pixels
    /// ([`Glass::reach`]).
    pub reach: f32,
    /// The bloom of the rim: the white it adds on the edge (times the
    /// presence), how far it reaches into the glass and out of it, in
    /// pixels. See the module text, step 6.
    pub bloom: [f32; 3],
}

/// The bloom of the rim `depth` pixels inside the edge (negative:
/// outside), for the bloom `bloom` of [`Numbers::bloom`]: its white on
/// the edge times `(1 - t)^2`, `t` the distance over the reach on that
/// side.
pub fn bloom(bloom: [f32; 3], depth: f32) -> f32 {
    let reach = if depth >= 0.0 { bloom[1] } else { bloom[2] };
    if bloom[0] <= 0.0 || reach <= 0.0 {
        return 0.0;
    }
    let t = 1.0 - (depth.abs() / reach).min(1.0);
    bloom[0] * t * t
}

/// How much a pixel `depth` pixels inside the edge moves toward the
/// colour `c` (straight r g b, 0 to 1) that spills onto it, for the spill
/// `spill` (strength, reach): `strength * (1 - depth / reach)^2 * chroma`,
/// `chroma` the largest channel of `c` less the smallest.
pub fn spill_weight(spill: [f32; 2], depth: f32, c: [f32; 3]) -> f32 {
    if spill[0] <= 0.0 || spill[1] <= 0.0 {
        return 0.0;
    }
    let t = (1.0 - depth / spill[1]).clamp(0.0, 1.0);
    let chroma = c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
    spill[0] * t * t * chroma
}

/// The colour around the device box `rect` (x0 y0 x1 y1) that spills
/// onto a glass and its shadow: [`SPILL_READS`] reads of the blurred
/// backdrop along each side, `out` pixels outside it, each counted by how
/// colourful it is (its chroma, see [`spill_weight`]). Returns the colour
/// (straight r g b, 0 to 1) and the mean chroma of the reads (0: gray all
/// around). `read` is as for [`stats`]. The GPU makes the same numbers
/// (`glass_stats` in `shaders/ui.frag`).
pub fn spill_stats(rect: [f32; 4], out: f32, read: impl Fn([f32; 2]) -> [f32; 4]) -> [f32; 4] {
    let (mut sum, mut weights, mut chromas) = ([0.0f32; 3], 0.0f32, 0.0f32);
    for i in 0..SPILL_READS {
        let t = (i as f32 + 0.5) / SPILL_READS as f32;
        let (x, y) = (rect[0] + (rect[2] - rect[0]) * t, rect[1] + (rect[3] - rect[1]) * t);
        for p in [[x, rect[1] - out], [x, rect[3] + out], [rect[0] - out, y], [rect[2] + out, y]] {
            let c = read(p);
            let a = c[3].max(1e-4);
            let s = [(c[0] / a).min(1.0), (c[1] / a).min(1.0), (c[2] / a).min(1.0)];
            let chroma = s[0].max(s[1]).max(s[2]) - s[0].min(s[1]).min(s[2]);
            let w = chroma + 1e-3;
            for (a, b) in sum.iter_mut().zip(s) {
                *a += b * w;
            }
            weights += w;
            chromas += chroma;
        }
    }
    [sum[0] / weights, sum[1] / weights, sum[2] / weights, chromas / (4 * SPILL_READS) as f32]
}

/// The light of the glow `glow` (center x y, radius, strength: see
/// [`Numbers::glow`]) at `q`: `strength * (1 - t^2)^2`, `t` the distance
/// over the radius, and 0 from the radius on.
pub fn glow(glow: [f32; 4], q: [f32; 2]) -> f32 {
    if glow[3] <= 0.0 || glow[2] <= 0.0 {
        return 0.0;
    }
    let t = ((q[0] - glow[0]).hypot(q[1] - glow[1]) / glow[2]).min(1.0);
    let u = 1.0 - t * t;
    glow[3] * u * u
}

/// `r^12` for `r` at least 0, else 0: the specular of a reflected ray
/// whose part toward the eye is `r`.
pub fn shine(r: f32) -> f32 {
    let r2 = r.max(0.0) * r.max(0.0);
    let r4 = r2 * r2;
    r4 * r4 * r4
}

/// The height `h` of the profile at `x` (0 on the edge, 1 at the end of
/// the rim) and its slope `dh/dx`. `x` is kept from [`MIN_X`] to 1.
pub fn profile(kind: Profile, x: f32) -> [f32; 2] {
    let x = x.clamp(MIN_X, 1.0);
    let a = 1.0 - x;
    // the squircle (also the outside of the lip): q^(-3/4) is 1 / h^3
    let a3 = a * a * a;
    let h = (1.0 - a3 * a).sqrt().sqrt();
    let squircle = [h, a3 / (h * h * h)];
    // the quarter circle, and the bowl that is the circle upside down
    let c = (1.0 - a * a).sqrt();
    match kind {
        Profile::Squircle => squircle,
        Profile::Circle => [c, a / c],
        Profile::Concave => [1.0 - c, -a / c],
        Profile::Lip => {
            // smootherstep from the squircle to the bowl
            let t = x * x * x * (x * (x * 6.0 - 15.0) + 10.0);
            let dt = 30.0 * x * x * a * a;
            let bowl = [1.0 - c, -a / c];
            [squircle[0] + (bowl[0] - squircle[0]) * t, squircle[1] + (bowl[1] - squircle[1]) * t + (bowl[0] - squircle[0]) * dt]
        }
    }
}

/// How far a ray straight down moves sideways for each pixel it goes
/// through glass of the index `eta`, after it enters a surface of slope
/// `s`: `tan(angle in - angle out)`, Snell's law. Positive: toward where
/// the surface rises.
pub fn bent(s: f32, eta: f32) -> f32 {
    let sin_in = s / (1.0 + s * s).sqrt();
    let sin_out = sin_in / eta;
    let tan_out = sin_out / (1.0 - sin_out * sin_out).sqrt();
    (s - tan_out) / (1.0 + s * tan_out)
}

/// The surface `depth` pixels inside the edge: the slope `s` (see the
/// module text; positive where the glass rises inward), and how far the
/// backdrop is read further inside for the index `eta` (in pixels).
pub fn surface(n: &Numbers, depth: f32) -> (f32, f32, f32) {
    let x = if n.edge > 0.0 { (depth / n.edge).clamp(MIN_X, 1.0) } else { 1.0 };
    let [h, dh] = profile(n.profile, x);
    let s = if x < 1.0 { dh * n.thickness / n.edge * taper(x) } else { 0.0 };
    (x, s, h * n.thickness * n.refraction * taper(x))
}

/// How much of the slope and of the path of a ray count at `x` on the
/// rim: `1 - x^2`. The slope of the circle and the bowl ends at the end
/// of the rim with a corner, so the bend and the light stopped there with
/// a kink: lines behind a capsule broke where the rim ends, and a faint
/// ring showed. With the taper both come to 0 with no kink, so a line
/// bends in one smooth arc. Next to the edge, where the bend is
/// strongest, it changes little.
pub fn taper(x: f32) -> f32 {
    1.0 - x * x
}

/// The distance from `q` to the edge of the rounded box `b` (x0 y0 x1 y1,
/// then the radii top left, top right, bottom right, bottom left),
/// negative inside, and the direction in which it grows (a unit vector).
pub fn box_field(q: [f32; 2], b: &[f32; 8]) -> [f32; 3] {
    let d = [q[0] - (b[0] + b[2]) * 0.5, q[1] - (b[1] + b[3]) * 0.5];
    let half = [(b[2] - b[0]) * 0.5, (b[3] - b[1]) * 0.5];
    let radius = if d[0] > 0.0 {
        if d[1] > 0.0 { b[6] } else { b[5] }
    } else if d[1] > 0.0 {
        b[7]
    } else {
        b[4]
    };
    // seen from the center of the corner's circle
    let a = [d[0].abs() - half[0] + radius, d[1].abs() - half[1] + radius];
    let sign = [if d[0] < 0.0 { -1.0 } else { 1.0 }, if d[1] < 0.0 { -1.0 } else { 1.0 }];
    let out = [a[0].max(0.0), a[1].max(0.0)];
    let len = (out[0] * out[0] + out[1] * out[1]).sqrt();
    let dist = len + a[0].max(a[1]).min(0.0) - radius;
    let g = if a[0] > 0.0 && a[1] > 0.0 {
        [out[0] / len, out[1] / len]
    } else if a[0] > a[1] {
        [1.0, 0.0]
    } else {
        [0.0, 1.0]
    };
    [dist, g[0] * sign[0], g[1] * sign[1]]
}

/// The smooth union of two fields (distance, direction): where the two
/// distances differ by less than `k` the shapes flow together. The
/// surface is at most `k / 4` outside the nearer shape, and two shapes
/// join when the gap between them is less than `k / 2`. `k` 0: the
/// nearer shape.
pub fn smooth_union(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    if k <= 0.0 {
        return if b[0] < a[0] { b } else { a };
    }
    let h = (0.5 + 0.5 * (b[0] - a[0]) / k).clamp(0.0, 1.0);
    let mix = |x: f32, y: f32| x + (y - x) * h;
    [mix(b[0], a[0]) - k * h * (1.0 - h), mix(b[1], a[1]), mix(b[2], a[2])]
}

/// The least slope a smooth union's number counts with (see [`field`]).
pub const MIN_SLOPE: f32 = 0.05;

/// The field of all `shapes` at `q`: the distance and the unit direction.
/// The number of a smooth union is divided by its slope (the length of
/// the mixed direction, at least [`MIN_SLOPE`]), which makes it a
/// distance next to the edge.
pub fn field(shapes: &[[f32; 8]], k: f32, q: [f32; 2]) -> [f32; 3] {
    let Some(first) = shapes.first() else { return [f32::MAX, 0.0, -1.0] };
    let mut f = box_field(q, first);
    for s in &shapes[1..] {
        f = smooth_union(f, box_field(q, s), k);
    }
    let len = f[1].hypot(f[2]);
    let d = f[0] / len.max(MIN_SLOPE);
    if len > 1e-6 { [d, f[1] / len, f[2] / len] } else { [d, 0.0, -1.0] }
}

/// Part of a pixel inside a half plane: `n` its unit normal (both parts
/// at least 0), `inside` the distance from the pixel center to the edge,
/// positive inside. The shader's `half_plane_coverage`.
pub fn half_plane_coverage(n: [f32; 2], inside: f32) -> f32 {
    let (a, b) = (n[0].max(n[1]), n[0].min(n[1]));
    let d = inside.abs();
    if d <= 0.5 * (a - b) {
        return 0.5 + inside / a;
    }
    let t = (0.5 * (a + b) - d).max(0.0);
    let corner = t * t / (2.0 * a * b.max(1e-6));
    if inside > 0.0 { 1.0 - corner } else { corner }
}

/// The specular of the key light on a surface whose unit normal is
/// `normal` (z toward the eye): the light reflected toward the eye, less
/// what the flat top reflects (0 in the flat middle).
pub fn specular(n: &Numbers, normal: [f32; 3]) -> f32 {
    let l = n.light3;
    let nl = normal[0] * l[0] + normal[1] * l[1] + normal[2] * l[2];
    let reflected = 2.0 * nl * normal[2] - l[2];
    ((shine(reflected) - n.flat) / (1.0 - n.flat + 1e-4)).max(0.0)
}

/// The lights on a surface whose unit normal is `normal` (z toward the
/// eye), `seen` the direction away from the shape on screen, `x` the
/// place on the rim (0 on the edge, 1 at its end): how much light the
/// pixel gets (0 in the flat middle). See the module text, step 6.
pub fn lights(n: &Numbers, normal: [f32; 3], seen: [f32; 2], x: f32) -> f32 {
    // Schlick: F0 + (1 - F0)(1 - N.z)^5, above the flat top's F0
    let c = 1.0 - normal[2];
    let fresnel = F0 + (1.0 - F0) * c * c * c * c * c;
    let rim = (fresnel - F0) / (1.0 - F0);
    // (the specular stays next to the edge: a rim as wide as the glass
    // has no line of light across its middle)
    let near = (1.0 - x).clamp(0.0, 1.0);
    n.highlight * (SPECULAR * near * near * near * near * specular(n, normal) + rim * rim_facing(n, seen))
}

/// How bright the rim is where it faces `seen` (the direction away from
/// the shape on screen): brightest toward the light, less on the far
/// side, least across. The Fresnel rim and the bloom use it.
pub fn rim_facing(n: &Numbers, seen: [f32; 2]) -> f32 {
    let facing = seen[0] * n.light[0] + seen[1] * n.light[1];
    let (toward, away) = (facing.max(0.0), (-facing).max(0.0));
    0.4 + 0.6 * toward * toward + 0.45 * away * away
}

/// One pixel of the glass. `q`: the pixel center in the pixels of the
/// shapes. `inverse`: device pixels to those pixels (a b c d: the columns
/// of the 2 x 2 matrix; `[1, 0, 0, 1]` without a transform). `read`: the
/// filtered backdrop (r g b a, premultiplied, 0 to 1) at the pixel moved
/// by a device offset; `plain`: the same of the backdrop before the
/// filter (read only while `presence` is under 1). Returns the
/// premultiplied colour of the glass, how much of the pixel the shape
/// covers, and the bloom of the rim on what is outside the shape (the
/// white that part of the pixel moves toward).
#[allow(clippy::too_many_arguments)]
pub fn pixel(n: &Numbers, shapes: &[[f32; 8]], q: [f32; 2], inverse: [f32; 4], matrix: Option<&ColorMatrix>, read: impl Fn([f32; 2]) -> [f32; 4], plain: impl Fn([f32; 2]) -> [f32; 4]) -> ([f32; 4], f32, f32) {
    let f = field(shapes, n.merge, q);
    let normal = [f[1], f[2]];
    // the direction in device pixels
    let g = [inverse[0] * normal[0] + inverse[1] * normal[1], inverse[2] * normal[0] + inverse[3] * normal[1]];
    let len = g[0].hypot(g[1]).max(1e-6);
    let cover = half_plane_coverage([g[0].abs() / len, g[1].abs() / len], -f[0] / len).clamp(0.0, 1.0);
    let seen = [g[0] / len, g[1] / len];
    let facing_rim = rim_facing(n, seen);
    // The rim changes within a pixel (its light, and the backdrop it
    // presses together), so near the edge a pixel is the mean of `TAPS`
    // samples across it along the direction of the edge (see `TAPS`):
    // `taps(count)` gives their offsets inward, in the pixels of the shapes.
    let taps = |count: usize| (0..count).map(move |i| if count > 1 { ((i as f32 + 0.5) / count as f32 - 0.5) * len } else { 0.0 });
    // the bloom of the rim, out of the shape: on the samples out of it
    let halo = if f[0] > -0.5 * len && f[0] < n.bloom[2] + len {
        let (sum, count) = taps(TAPS).map(|o| f[0] - o).filter(|&d| d > 0.0).fold((0.0f32, 0u32), |(sum, count), d| (sum + bloom(n.bloom, -d), count + 1));
        if count == 0 { 0.0 } else { sum / count as f32 * facing_rim }
    } else {
        0.0
    };
    if cover <= 0.0 {
        return ([0.0; 4], 0.0, halo);
    }
    // the surface where the pixel is, but never nearer the edge than half
    // a device pixel (see `FOOTPRINT`)
    let depth = (-f[0]).max(FOOTPRINT * len);
    let (x, s, path) = surface(n, depth);
    // a read `inside` pixels further inside, as a device offset
    let det = inverse[0] * inverse[3] - inverse[2] * inverse[1];
    let shift = |inside: f32| {
        let local = [-normal[0] * inside, -normal[1] * inside];
        [(inverse[3] * local[0] - inverse[2] * local[1]) / det, (-inverse[1] * local[0] + inverse[0] * local[1]) / det]
    };
    let straight = |c: [f32; 4]| through(c, matrix);
    let at = shift(bent(s, ETA) * path);
    // the samples: on the rim and in the bloom, else the center alone; one
    // for each device pixel of backdrop that the lens presses into the
    // pixel, at most `MAX_TAPS`
    let inward = |o: f32| {
        let (_, s, path) = surface(n, (-f[0] + o).max(FOOTPRINT * len));
        o + bent(s, ETA) * path
    };
    let pressed = (inward(0.5 * len) - inward(-0.5 * len)).abs() / len;
    let count = if x < 1.0 || depth < n.bloom[1] + len { TAPS.max((pressed.ceil() as usize).min(MAX_TAPS)) } else { 1 };
    let (mut color, mut shade, mut lit) = ([0.0f32; 4], 0.0f32, 0.0f32);
    for o in taps(count) {
        let d = (-f[0] + o).max(FOOTPRINT * len);
        let (x, s, path) = surface(n, d);
        let mut c = read(shift(o + bent(s, ETA) * path));
        if n.dispersion > 0.0 && x < 1.0 {
            let red = read(shift(o + bent(s, ETA * (1.0 - SPREAD * n.dispersion)) * path));
            let blue = read(shift(o + bent(s, ETA * (1.0 + SPREAD * n.dispersion)) * path));
            c = [red[0], c[1], blue[2], c[3]];
        }
        // (the light and the shade read the surface at least a device
        // pixel inside, see `LIGHT_FOOTPRINT`)
        let (x, s, _) = surface(n, (-f[0] + o).max(LIGHT_FOOTPRINT * len));
        let nz = 1.0 / (1.0 + s * s).sqrt();
        let normal3 = [s * seen[0] * nz, s * seen[1] * nz, nz];
        let facing = seen[0] * n.light[0] + seen[1] * n.light[1];
        for (a, b) in color.iter_mut().zip(c) {
            *a += b / count as f32;
        }
        shade += (1.0 - n.shade * s.abs() * nz * (0.6 - 0.4 * facing)) / count as f32;
        lit += (if x < 1.0 { lights(n, normal3, seen, x) } else { 0.0 } + bloom(n.bloom, d) * facing_rim) / count as f32;
    }
    color = straight(color);
    // a glass that is partly there: toward the plain backdrop
    if n.presence < 1.0 {
        let raw = plain(at);
        color = std::array::from_fn(|i| raw[i] + (color[i] - raw[i]) * n.presence);
    }
    let alpha = color[3];
    let lum = |c: &[f32]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let amount = (n.tint[3] + n.adapt * (lum(&color) - lum(&n.tint) * alpha).abs()).clamp(0.0, 1.0) * n.presence;
    // (the normal of the surface at the center, for the colour of the light)
    let nz = 1.0 / (1.0 + s * s).sqrt();
    // the glow of a touch: white light from inside
    let inner = GLOW_LIGHT * glow(n.glow, q) * alpha;
    // the colour next to a large glass spills onto its rim
    let (mut spilled, mut spill) = ([0.0f32; 3], 0.0);
    if n.spill[0] > 0.0 && -f[0] < n.spill[1] {
        let out = straight(read(shift(-n.spill[1])));
        let a = out[3].max(1e-4);
        spilled = [(out[0] / a).min(1.0), (out[1] / a).min(1.0), (out[2] / a).min(1.0)];
        spill = spill_weight(n.spill, -f[0], spilled);
    }
    // the colour of the lights: white and what is around the glass
    let mut shine = [alpha; 3];
    if lit > 0.0 {
        // (over white: where the backdrop is transparent the light is
        // white, and a nearly transparent colour is not divided by its
        // alpha, which the CPU and the GPU round apart)
        let env = straight(read(shift(-REFLECT * n.thickness * s * nz)));
        let clear = 1.0 - env[3].clamp(0.0, 1.0);
        for (c, e) in shine.iter_mut().zip(env) {
            *c = alpha * (0.5 + 0.5 * (e + clear).min(1.0));
        }
    }
    for (((c, t), l), s) in color.iter_mut().zip(n.tint).zip(shine).zip(spilled) {
        let mixed = *c + (t * alpha - *c) * amount;
        let mixed = mixed + (s * alpha - mixed) * spill;
        *c = (mixed * shade + lit * l + inner).min(alpha);
    }
    (color, cover, halo)
}

/// The glass over a region of device pixels, on the CPU. `behind`: the
/// pixels under the region. `filtered`: the same after the filter of the
/// glass, but for a colour matrix at its end, which is `matrix`. `corner`:
/// the device pixel of the region's first pixel. `shapes` and `n` are in
/// the pixels of the shapes; `inverse` (a b c d e f) maps device pixels to
/// them. Returns the region's new pixels.
pub fn render(behind: &Pixels, filtered: &Pixels, matrix: Option<&ColorMatrix>, corner: [i32; 2], shapes: &[[f32; 8]], n: &Numbers, inverse: &crate::Transform) -> Pixels {
    let mut out = behind.clone();
    let inv = [inverse[0], inverse[1], inverse[2], inverse[3]];
    for y in 0..behind.height {
        for x in 0..behind.width {
            let p = [(corner[0] + x as i32) as f32 + 0.5, (corner[1] + y as i32) as f32 + 0.5];
            let q = [inverse[0] * p[0] + inverse[2] * p[1] + inverse[4], inverse[1] * p[0] + inverse[3] * p[1] + inverse[5]];
            let from = |pixels: &Pixels, shift: [f32; 2]| {
                let [b, g, r, a] = bilinear(pixels, x as f32 + shift[0], y as f32 + shift[1], Edge::Clamp);
                [r / 255.0, g / 255.0, b / 255.0, a / 255.0]
            };
            let (c, cover, halo) = pixel(n, shapes, q, inv, matrix, |s| from(filtered, s), |s| from(behind, s));
            if cover <= 0.0 && halo <= 0.0 {
                continue;
            }
            let i = (y * behind.width + x) as usize;
            let below = unpack(behind.data[i]).map(|c| c + (255.0 - c) * halo);
            let glass = [c[2] * 255.0, c[1] * 255.0, c[0] * 255.0, c[3] * 255.0];
            out.data[i] = pack(std::array::from_fn(|j| below[j] + (glass[j] - below[j]) * cover));
        }
    }
    out
}
