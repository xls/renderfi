//! Drawing `border-image` and `mask-border` (`rf_core::border_image`):
//! each piece is the whole picture, scaled so that the cut lands on the
//! piece, under a clip to the piece. So a gradient and a picture are
//! drawn the same way, on every renderer.

use crate::vectors::{Pictures, VectorImage};
use rf_core::border_image::BorderImage;
use rf_core::deco::Image as CssImage;
use rf_render::{DisplayList, Image, Rect};
use std::sync::Arc;

/// The picture of a border image.
enum Picture<'a> {
    Pixels(&'a Arc<Image>),
    Vector(&'a Arc<VectorImage>),
    /// A gradient, as large as the area.
    Gradient,
}

/// The picture of `source`. `None` when it is not loaded (yet).
fn picture<'a>(source: &CssImage, images: Pictures<'a>) -> Option<Picture<'a>> {
    match source {
        CssImage::Url(name) => match images.get(name) {
            Some(i) => Some(Picture::Pixels(i)),
            None => images.vector(name).map(Picture::Vector),
        },
        _ => Some(Picture::Gradient),
    }
}

/// Draw `bi` over the border box `rect` with the border widths `border`
/// (top, right, bottom, left), its colours faded by `opacity`. False when
/// nothing was drawn because the picture is not loaded: then the border
/// is drawn as usual (as in CSS).
pub(crate) fn paint(dl: &mut DisplayList, bi: &BorderImage, rect: Rect, border: [f32; 4], images: Pictures, opacity: f32, scale: f32) -> bool {
    // `image-set()`: the picture for the screen's scale
    let (source, density) = bi.source.pick(scale);
    let Some(pixels) = picture(source, images) else { return false };
    let natural = match (&pixels, source) {
        (Picture::Pixels(_) | Picture::Vector(_), CssImage::Url(name)) => images.size(name, density, (rect.width, rect.height)),
        _ => None,
    };
    let plan = bi.plan(rect.width, rect.height, border, natural);
    let (iw, ih) = plan.image;
    if iw <= 0.0 || ih <= 0.0 {
        return true;
    }
    // a conic gradient is drawn as a picture of the area's size
    let conic = match (&pixels, source) {
        (Picture::Gradient, CssImage::Conic { .. }) => crate::deco::conic_picture(source, iw, ih),
        _ => None,
    };
    for part in &plan.parts {
        let (fw, fh) = (part.from[2] - part.from[0], part.from[3] - part.from[1]);
        for p in &part.pieces {
            // the piece, cut to its part (a repeated piece at the end is cut)
            let clip = [p[0].max(part.part[0]), p[1].max(part.part[1]), p[2].min(part.part[2]), p[3].min(part.part[3])];
            if clip[2] <= clip[0] || clip[3] <= clip[1] {
                continue;
            }
            let (kx, ky) = ((p[2] - p[0]) / fw, (p[3] - p[1]) / fh);
            let whole = Rect::new(rect.x + p[0] - part.from[0] * kx, rect.y + p[1] - part.from[1] * ky, iw * kx, ih * ky);
            dl.push_clip(Rect::new(rect.x + clip[0], rect.y + clip[1], clip[2] - clip[0], clip[3] - clip[1]), 0.0);
            match (&pixels, &conic) {
                (Picture::Pixels(image), _) => dl.image_with_opacity(whole, (*image).clone(), opacity),
                // an SVG: drawn whole at the picture's size, stretched as the piece is
                (Picture::Vector(v), _) => v.draw_css(dl, whole, (iw, ih), opacity),
                (Picture::Gradient, Some(picture)) => dl.image_with_opacity(whole, picture.clone(), opacity),
                (Picture::Gradient, None) => crate::deco::draw_image(dl, source, whole, opacity, images, scale),
            }
            dl.pop_clip();
        }
    }
    true
}
