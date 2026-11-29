//! Drawing `border-image` and `mask-border` (`rf_core::border_image`):
//! each piece is the whole picture, scaled so that the cut lands on the
//! piece, under a clip to the piece. So a gradient and a picture are
//! drawn the same way, on every renderer.

use rf_core::border_image::BorderImage;
use rf_core::deco::Image as CssImage;
use rf_render::{BorderSide, DisplayList, Image, Radii, Rect, StyledBox};
use std::collections::HashMap;
use std::sync::Arc;

/// The picture of a border image: pixels, or a gradient (`None`) as
/// large as the area. `None` when a picture is not loaded (yet).
fn picture(source: &CssImage, images: &HashMap<String, Arc<Image>>) -> Option<Option<Arc<Image>>> {
    match source {
        CssImage::Url(name) => images.get(name).map(|i| Some(i.clone())),
        _ => Some(None),
    }
}

/// Draw `bi` over the border box `rect` with the border widths `border`
/// (top, right, bottom, left), its colours faded by `opacity`. False when
/// nothing was drawn because the picture is not loaded: then the border
/// is drawn as usual (as in CSS).
pub(crate) fn paint(dl: &mut DisplayList, bi: &BorderImage, rect: Rect, border: [f32; 4], images: &HashMap<String, Arc<Image>>, opacity: f32) -> bool {
    let Some(pixels) = picture(&bi.source, images) else { return false };
    let natural = pixels.as_ref().map(|p| {
        let (w, h) = p.natural_size();
        (w as f32, h as f32)
    });
    let plan = bi.plan(rect.width, rect.height, border, natural);
    let (iw, ih) = plan.image;
    if iw <= 0.0 || ih <= 0.0 {
        return true;
    }
    // a conic gradient is drawn as a picture of the area's size
    let conic = match (&pixels, &bi.source) {
        (None, CssImage::Conic { .. }) => crate::deco::conic_picture(&bi.source, iw, ih),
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
                (Some(image), _) => dl.image_with_opacity(whole, image.clone(), opacity),
                (None, Some(picture)) => dl.image_with_opacity(whole, picture.clone(), opacity),
                (None, None) => {
                    if let Some(fill) = crate::deco::gradient_fill(&bi.source, &whole, opacity) {
                        dl.styled_box(StyledBox { rect: whole, radii: Radii::ZERO, fill, border: [BorderSide::NONE; 4] });
                    }
                }
            }
            dl.pop_clip();
        }
    }
    true
}
