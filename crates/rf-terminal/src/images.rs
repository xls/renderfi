//! Terminal images (kitty, iTerm2, sixel) as renderfi `image` nodes.
//!
//! rf-term keeps the images and their placements; this module decodes new
//! images (encoded ones on renderfi's worker threads with
//! `Ui::load_image_async`, so a 4K PNG does not stall the terminal) and
//! shows each visible placement as an absolute box over the grid, in one
//! of three layers by z-index: under the cell backgrounds, between the
//! backgrounds and the text, or over the text. The box clips an `image`
//! node to the placement's source rectangle and to the rows that are not
//! cut. A placement is shown only once its image is decoded, and
//! placements off the view have no nodes.
//!
//! Sizes: a placement's size is in device pixels and a node's in logical
//! pixels, so an image at its natural size shows 1:1 on the device.

use crate::view::Metrics;
use renderfi::{Length, NodeId, Ui, Value, atoms};
use rf_term::Screen;
use rf_term::graphics::{Event, Payload, Placement, Z_UNDER_BG};
use std::collections::HashMap;

/// Which layer a placement goes in.
fn layer_of(z: i32) -> usize {
    if z < Z_UNDER_BG {
        0
    } else if z < 0 {
        1
    } else {
        2
    }
}

/// Where a placement's nodes go, logical pixels: the clip box (left, top,
/// width, height) and the image inside it (left, top, width, height).
#[derive(Clone, Copy, PartialEq)]
struct Geometry {
    clip: [f32; 4],
    image: [f32; 4],
}

struct Shown {
    clip: NodeId,
    image: NodeId,
    uid: u64,
    geometry: Geometry,
}

/// Image layers and their nodes.
pub struct ImageView {
    /// Under the backgrounds, between backgrounds and text, over the text.
    layers: [NodeId; 3],
    shown: [Vec<Shown>; 3],
    /// Image names by uid, and their size once decoded.
    images: HashMap<u64, (String, Option<(u32, u32)>)>,
    /// Device pixels per logical pixel.
    pub scale: f32,
    /// Makes the image names of this view unique in the UI (several terminals).
    id: u64,
}

/// The name of an image in the UI.
fn image_name(view: u64, uid: u64) -> String {
    format!("rf-terminal-{view}-image-{uid}")
}

impl ImageView {
    pub fn new(layers: [NodeId; 3]) -> ImageView {
        ImageView { layers, shown: Default::default(), images: HashMap::new(), scale: 1.0, id: crate::view::next_id() }
    }

    /// Start decoding new images and free removed ones.
    pub fn apply_events(&mut self, ui: &mut Ui, events: Vec<Event>) {
        for e in events {
            match e {
                Event::New(uid, payload) => {
                    let name = image_name(self.id, uid);
                    match payload {
                        Payload::Encoded(bytes) => ui.load_image_async(&name, bytes),
                        Payload::Pixels(img) => {
                            let (w, h, px) = img.into_parts();
                            ui.set_image(&name, w, h, px);
                        }
                    }
                    self.images.insert(uid, (name, None));
                }
                Event::Removed(uid) => {
                    if let Some((name, _)) = self.images.remove(&uid) {
                        ui.remove_image(&name);
                    }
                }
            }
        }
    }

    /// The names of the images in the UI (to free them when the view goes).
    pub fn image_names(&self) -> Vec<String> {
        self.images.values().map(|(n, _)| n.clone()).collect()
    }

    /// Placements shown now (nodes in the tree).
    pub fn shown(&self) -> usize {
        self.shown.iter().map(Vec::len).sum()
    }

    /// Number of images not decoded yet.
    pub fn loading(&self) -> usize {
        self.images.values().filter(|(_, s)| s.is_none()).count()
    }

    /// Show the placements of `screen` that are in view, and the images of
    /// kitty unicode placeholder cells.
    pub fn sync(&mut self, ui: &mut Ui, screen: &Screen, m: Metrics) {
        let placements = screen.graphics().placements();
        // placeholder placements have view rows already
        let placeholders = screen.placeholder_placements();
        if placements.is_empty() && placeholders.is_empty() && self.shown.iter().all(Vec::is_empty) {
            return;
        }
        let offset = if screen.is_alt_screen() { 0 } else { screen.view_offset() as i64 };
        let rows = screen.rows() as i64;
        let mut want: [Vec<(u64, Geometry, i32)>; 3] = Default::default();
        for (p, offset) in placements.iter().map(|p| (p, offset)).chain(placeholders.iter().map(|p| (p, 0))) {
            let (r0, r1) = p.visible_rows();
            if r1 + offset <= 0 || r0 + offset >= rows {
                continue;
            }
            let Some(size) = self.ready(ui, p.uid) else { continue };
            want[layer_of(p.z)].push((p.uid, self.geometry(p, size, offset, m), p.z));
        }
        for (i, w) in want.iter_mut().enumerate() {
            // lower z first; equal z in placement order
            w.sort_by_key(|&(_, _, z)| z);
            self.sync_layer(ui, i, w);
        }
    }

    /// The image's size, once it is decoded.
    fn ready(&mut self, ui: &Ui, uid: u64) -> Option<(u32, u32)> {
        let (name, size) = self.images.get_mut(&uid)?;
        if size.is_none() {
            *size = ui.image_size(name);
        }
        *size
    }

    fn geometry(&self, p: &Placement, (iw, ih): (u32, u32), offset: i64, m: Metrics) -> Geometry {
        let s = self.scale;
        let row = (p.row + offset) as f32;
        let left = p.col as f32 * m.cell_w + p.offset.0 as f32 / s;
        let top = row * m.cell_h + p.offset.1 as f32 / s;
        let (w, h) = (p.size.0 / s, p.size.1 / s);
        // the rows that are not cut
        let first = (row + p.cut_top as f32) * m.cell_h;
        let end = (row + (p.rows - p.cut_bottom) as f32) * m.cell_h;
        let clip_top = top.max(first);
        let clip_bottom = (top + h).min(end);
        let clip = [left, clip_top, w, (clip_bottom - clip_top).max(0.0)];
        // the source rectangle fills the placement's box
        let [sx, sy, sw, sh] = p.src;
        let sw = if sw == 0 { iw.saturating_sub(sx) } else { sw }.max(1) as f32;
        let sh = if sh == 0 { ih.saturating_sub(sy) } else { sh }.max(1) as f32;
        let (kx, ky) = (w / sw, h / sh);
        let image = [-(sx as f32) * kx, top - clip_top - sy as f32 * ky, iw as f32 * kx, ih as f32 * ky];
        Geometry { clip, image }
    }

    fn sync_layer(&mut self, ui: &mut Ui, layer: usize, want: &[(u64, Geometry, i32)]) {
        let shown = &mut self.shown[layer];
        for (i, &(uid, g, _)) in want.iter().enumerate() {
            if i == shown.len() {
                let clip = ui.add(Some(self.layers[layer]), "box", "").expect("box");
                let _ = ui.set(clip, atoms::CLASS, "term-imgclip");
                let image = ui.add(Some(clip), "image", "").expect("image");
                let _ = ui.set(image, atoms::FIT, Value::from("fill"));
                shown.push(Shown { clip, image, uid: 0, geometry: Geometry { clip: [f32::NAN; 4], image: [f32::NAN; 4] } });
            }
            let s = &mut shown[i];
            if s.uid != uid {
                s.uid = uid;
                if let Some((name, _)) = self.images.get(&uid) {
                    let _ = ui.set(s.image, atoms::SRC, name.as_str());
                }
            }
            if s.geometry != g {
                s.geometry = g;
                let set = |ui: &mut Ui, n: NodeId, r: [f32; 4]| {
                    let _ = ui.set(n, atoms::LEFT, Length::px(r[0]));
                    let _ = ui.set(n, atoms::TOP, Length::px(r[1]));
                    let _ = ui.set(n, atoms::WIDTH, Length::px(r[2]));
                    let _ = ui.set(n, atoms::HEIGHT, Length::px(r[3]));
                };
                set(ui, s.clip, g.clip);
                set(ui, s.image, g.image);
            }
        }
        for s in shown.drain(want.len()..) {
            let _ = ui.destroy(s.clip);
        }
    }
}
